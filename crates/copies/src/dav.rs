//! The few words of WebDAV that are needed to put files somewhere and to remove them.

use std::io::{self, Read};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use config::{Copies, Secret};
use ureq::http::{Request, StatusCode};

const TIMEOUT: Duration = Duration::from_secs(20);
/// A server may take its time to store what it has got.
const ANSWER: Duration = Duration::from_secs(60);
/// A server that takes nothing for so long hangs.
const STALLED: Duration = Duration::from_secs(20);
/// Slower than this is as good as broken, in bytes per second.
const SLOWEST: u64 = 20_000;
/// Enough to see whether a directory is empty.
const LISTED: u64 = 64 << 10;

#[derive(Debug)]
pub enum Trouble {
    /// There is no space for more.
    Full,
    /// It is the file here that cannot be read, not the other place.
    Unread(io::Error),
    /// In words for the person.
    Place(String),
}

pub struct Place {
    agent: ureq::Agent,
    /// Without a slash at the end.
    base: String,
    login: Option<Secret>,
    bytes_per_s: f64,
}

/// Reads no faster than allowed and remembers whose fault an error is.
struct Paced<'a, R> {
    from: R,
    bytes_per_s: f64,
    since: Instant,
    read: u64,
    /// So many are promised to the server.
    bytes: u64,
    error: &'a mut Option<io::Error>,
}

impl<R: Read> Read for Paced<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let due = Duration::from_secs_f64(self.read as f64 / self.bytes_per_s);
        std::thread::sleep(due.saturating_sub(self.since.elapsed()));
        match self.from.read(buffer) {
            Ok(0) if self.read < self.bytes && !buffer.is_empty() => {
                *self.error = Some(io::ErrorKind::UnexpectedEof.into());
                Err(io::ErrorKind::UnexpectedEof.into())
            }
            Ok(n) => {
                self.read += n as u64;
                Ok(n)
            }
            Err(e) => {
                let kind = e.kind();
                *self.error = Some(e);
                Err(kind.into())
            }
        }
    }
}

impl Place {
    pub fn new(settings: &Copies) -> Self {
        Self::with_patience(settings, STALLED)
    }

    fn with_patience(settings: &Copies, stalled: Duration) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(TIMEOUT))
            .timeout_recv_response(Some(ANSWER))
            .timeout_recv_body(Some(TIMEOUT))
            .timeout_per_write(Some(stalled))
            .http_status_as_error(false)
            .allow_non_standard_methods(true)
            .proxy(None)
            // The password would go with it.
            .max_redirects(0)
            .build()
            .new_agent();
        let login = settings.username.as_ref().map(|name| {
            let password = settings.password.as_ref().map_or("", Secret::reveal);
            let both = BASE64_STANDARD.encode(format!("{name}:{password}"));
            Secret::new(format!("Basic {both}"))
        });
        Self {
            agent,
            base: settings.url.trim_end_matches('/').to_owned(),
            login,
            bytes_per_s: settings.max_mbit * 1e6 / 8.0,
        }
    }

    fn address(&self, path: &str) -> String {
        match path {
            "" => format!("{}/", self.base),
            path => format!("{}/{path}", self.base),
        }
    }

    /// A question without a body.
    fn ask(&self, method: &str, path: &str) -> Result<ureq::http::Response<ureq::Body>, Trouble> {
        self.ask_at(method, &self.address(path))
    }

    fn ask_at(
        &self,
        method: &str,
        address: &str,
    ) -> Result<ureq::http::Response<ureq::Body>, Trouble> {
        let mut request = Request::builder().method(method).uri(address);
        if let Some(login) = &self.login {
            request = request.header("Authorization", login.reveal());
        }
        if method == "PROPFIND" {
            request = request.header("Depth", "1");
        }
        let request = request.body(()).map_err(|_| wrong_address())?;
        self.agent.run(request).map_err(|e| unreachable(&e))
    }

    fn try_put(&self, path: &str, from: impl Read, bytes: u64) -> Result<StatusCode, Trouble> {
        let mut unread = None;
        let slowest = (self.bytes_per_s / 2.0).min(SLOWEST as f64);
        let longest = TIMEOUT + Duration::from_secs_f64(bytes as f64 / slowest);
        let mut body = Paced {
            from: from.take(bytes),
            bytes_per_s: self.bytes_per_s,
            since: Instant::now(),
            read: 0,
            bytes,
            error: &mut unread,
        };
        let mut request = self
            .agent
            .put(self.address(path))
            .config()
            .timeout_send_body(Some(longest))
            .build()
            .header("Content-Length", bytes.to_string());
        if let Some(login) = &self.login {
            request = request.header("Authorization", login.reveal());
        }
        let answer = request.send(ureq::SendBody::from_reader(&mut body));
        match (answer, unread) {
            (_, Some(e)) => Err(Trouble::Unread(e)),
            (Ok(answer), None) => Ok(answer.status()),
            (Err(e), None) => Err(unreachable(&e)),
        }
    }

    /// Stores a file, and makes the directories for it if they are not there. `open`
    /// may be asked twice.
    pub fn put<R: Read>(
        &self,
        path: &str,
        bytes: u64,
        open: impl Fn() -> io::Result<R>,
    ) -> Result<(), Trouble> {
        let from = || open().map_err(Trouble::Unread);
        let mut status = self.try_put(path, from()?, bytes)?;
        // Most say 409 if there is no such directory, some 404 or 403.
        if matches!(status.as_u16(), 403 | 404 | 409) {
            self.make_directories(path)?;
            status = self.try_put(path, from()?, bytes)?;
        }
        judged(status)
    }

    fn make_directories(&self, path: &str) -> Result<(), Trouble> {
        self.make_base(&self.base)?;
        for (end, _) in path.match_indices('/') {
            // Whether it worked shows when the file is stored.
            self.ask("MKCOL", &path[..=end])?;
        }
        Ok(())
    }

    /// The directory somebody has entered, with those above it that are missing.
    fn make_base(&self, address: &str) -> Result<(), Trouble> {
        let make = || self.ask_at("MKCOL", &format!("{address}/"));
        // 409 says that the one above is not there.
        if make()?.status() != StatusCode::CONFLICT {
            return Ok(());
        }
        match address.rsplit_once('/') {
            // Above the first one there is only the server.
            Some((above, _)) if !above.ends_with('/') && above.matches('/').count() > 2 => {
                self.make_base(above)?;
                make().map(drop)
            }
            _ => Ok(()),
        }
    }

    /// It is no trouble if it is not there any more.
    pub fn remove(&self, path: &str) -> Result<(), Trouble> {
        match self.ask("DELETE", path)?.status() {
            StatusCode::NOT_FOUND | StatusCode::GONE => Ok(()),
            status => judged(status),
        }
    }

    /// Removes a directory if nothing is in it. To remove one takes everything in it
    /// away, so it stays unless that is certain.
    pub fn remove_if_empty(&self, directory: &str) -> Result<(), Trouble> {
        let directory = format!("{directory}/");
        let mut answer = self.ask("PROPFIND", &directory)?;
        if answer.status().as_u16() != 207 {
            return Ok(());
        }
        let list = answer
            .body_mut()
            .with_config()
            .limit(LISTED)
            .read_to_string();
        if list.is_ok_and(|list| entries(&list) == 1) {
            self.remove(&directory)?;
        }
        Ok(())
    }
}

/// How many files and directories a list tells about. The first is the directory itself.
fn entries(list: &str) -> usize {
    let ends = list.split("</").skip(1);
    let names = ends.filter_map(|rest| rest.split('>').next());
    names
        .filter(|name| name.trim().rsplit(':').next() == Some("response"))
        .count()
}

fn wrong_address() -> Trouble {
    Trouble::Place("the address cannot be used".into())
}

fn judged(status: StatusCode) -> Result<(), Trouble> {
    let text = match status.as_u16() {
        200..=299 => return Ok(()),
        507 => return Err(Trouble::Full),
        401 => "the server refuses the name or the password (401)".into(),
        403 => "the server does not allow to write there (403)".into(),
        404 | 409 => format!(
            "there is no such folder on the server ({})",
            status.as_u16()
        ),
        405 | 501 => format!("there is no WebDAV at this address ({})", status.as_u16()),
        413 => "a recording is too large for the server (413)".into(),
        300..=399 => format!("the server wants another address ({})", status.as_u16()),
        other => format!("the server answered {other}"),
    };
    Err(Trouble::Place(text))
}

/// The error of the library may contain the address.
fn unreachable(e: &ureq::Error) -> Trouble {
    let text = match e {
        ureq::Error::HostNotFound => "there is no server with this name",
        ureq::Error::Timeout(_) => "the server does not answer in time",
        ureq::Error::Rustls(_) | ureq::Error::Tls(_) => {
            "the certificate of the server is not trusted"
        }
        _ => "the server cannot be reached",
    };
    Trouble::Place(text.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_that_hangs_is_noticed_soon() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        // It takes the connection, and nothing more.
        let hangs = std::thread::spawn(move || listener.accept().unwrap());
        let settings = Copies {
            enabled: true,
            url: format!("http://{address}"),
            username: None,
            password: None,
            keep_days: 30.0,
            max_mbit: 100_000.0,
        };
        let place = Place::with_patience(&settings, Duration::from_millis(300));
        let begun = Instant::now();
        let bytes = 200 << 20;
        let result = place.put("a.mp4", bytes, || Ok(io::repeat(0)));
        assert!(matches!(&result, Err(Trouble::Place(t)) if t.contains("in time")));
        assert!(begun.elapsed() < Duration::from_secs(10));
        drop(hangs.join().unwrap());
    }

    #[test]
    fn an_empty_directory_is_known_by_its_list() {
        let own = "<D:response><D:href>/a/</D:href></D:response>";
        let list = |inner: &str| format!("<D:multistatus xmlns:D=\"DAV:\">{inner}</D:multistatus>");
        assert_eq!(entries(&list(own)), 1);
        assert_eq!(entries(&list(&own.repeat(2))), 2);
        assert_eq!(entries("<response></response >"), 1);
        assert_eq!(entries("<html>no list</html>"), 0);
    }
}
