//! The part of ONVIF that a recorder needs: which streams a camera has, turning it, and
//! what it notices itself.
//!
//! Errors are words for people and never contain addresses or passwords.

mod events;
mod nearby;
mod soap;

use std::time::Duration;

use config::Secret;
use roxmltree::Node;
use url::Url;

pub use events::{Listener, Told};
pub use nearby::{Nearby, nearby};
use soap::{Client, all, child, escape, text};

/// Where cameras usually answer, the most common first.
pub const PORTS: [u16; 6] = [80, 8000, 2020, 8899, 8080, 8999];
/// A camera stops by itself after this time if nobody asks again.
pub const MOVES_FOR: Duration = Duration::from_secs(2);

const DEVICE: &str = "http://www.onvif.org/ver10/device/wsdl";
const MEDIA: &str = "http://www.onvif.org/ver10/media/wsdl";
const PTZ: &str = "http://www.onvif.org/ver20/ptz/wsdl";

pub type Login = Option<(String, Secret)>;

/// Whether this problem is a wrong login. Whoever goes on trying is locked out by many
/// cameras, and that would stop the recording as well.
pub fn is_refusal(problem: &str) -> bool {
    problem == soap::REFUSED || problem == soap::BARE
}

/// A camera that answered.
pub struct Device {
    client: Client,
    media: String,
    ptz: Option<String>,
    events: Option<String>,
}

/// One of the streams that a camera offers.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub name: String,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    /// Without a login.
    pub url: String,
}

/// A place that a camera remembers.
#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    pub token: String,
    pub name: String,
}

/// How fast to turn, each from -1 to 1. Up, right and closer are positive.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Speed {
    pub pan: f32,
    pub tilt: f32,
    pub zoom: f32,
}

/// A camera that can be turned.
pub struct Movable {
    client: Client,
    path: String,
    profile: String,
}

/// Looks for a camera on all usual ports at once.
pub fn find(host: &str, login: &Login) -> Result<(u16, Device), String> {
    let results: Vec<_> = std::thread::scope(|s| {
        let tries = PORTS.map(|port| s.spawn(move || Device::open(host, port, login)));
        tries.map(|t| t.join()).into_iter().flatten().collect()
    });
    let mut problem = "nothing answers there with ONVIF".to_owned();
    for (port, result) in PORTS.into_iter().zip(results) {
        match result {
            Ok(device) => return Ok((port, device)),
            Err(e) if is_refusal(&e) => problem = e,
            Err(_) => {}
        }
    }
    Err(problem)
}

/// The path of a service. Cameras behind a router or with an old address name
/// another host, and a dishonest one could name any.
fn path(address: &str) -> Option<String> {
    let url = Url::parse(address.trim()).ok()?;
    Some(url[url::Position::BeforePath..url::Position::AfterQuery].to_owned())
}

impl Device {
    pub fn open(host: &str, port: u16, login: &Login) -> Result<Self, String> {
        let mut client = Client::new(host, port, login.clone())?;
        let told = client.set_clock(false);
        let ask = format!(
            "<GetCapabilities xmlns=\"{DEVICE}\"><Category>All</Category></GetCapabilities>"
        );
        let service = |answer: Node, name| {
            let service = all(answer, name).next()?;
            path(text(service, "XAddr")?)
        };
        let (media, ptz, events) = client.ask(soap::DEVICE_PATH, &ask, |answer| {
            let (ptz, events) = (service(answer, "PTZ"), service(answer, "Events"));
            Some((service(answer, "Media")?, ptz, events))
        })?;
        // The login is right, so there is no harm in another question with it.
        if !told {
            client.set_clock(true);
        }
        Ok(Self {
            client,
            media,
            ptz,
            events,
        })
    }

    fn profiles<T>(&self, read: impl Fn(Node) -> Option<T>) -> Result<Vec<T>, String> {
        let ask = format!("<GetProfiles xmlns=\"{MEDIA}\"/>");
        self.client.ask(&self.media, &ask, |answer| {
            Some(all(answer, "Profiles").filter_map(&read).collect())
        })
    }

    pub fn streams(&self) -> Result<Vec<Profile>, String> {
        let found = self.profiles(|p| {
            let encoder = child(p, "VideoEncoderConfiguration")?;
            let size = child(encoder, "Resolution");
            let size = |name| size.and_then(|s| text(s, name)?.parse().ok()).unwrap_or(0);
            let profile = Profile {
                name: text(p, "Name").unwrap_or_default().to_owned(),
                codec: text(encoder, "Encoding").unwrap_or_default().to_owned(),
                width: size("Width"),
                height: size("Height"),
                url: String::new(),
            };
            Some((p.attribute("token")?.to_owned(), profile))
        })?;
        let mut streams = Vec::new();
        for (token, profile) in found.into_iter().take(8) {
            let ask = format!(
                "<GetStreamUri xmlns=\"{MEDIA}\"><StreamSetup>\
                 <Stream xmlns=\"http://www.onvif.org/ver10/schema\">RTP-Unicast</Stream>\
                 <Transport xmlns=\"http://www.onvif.org/ver10/schema\"><Protocol>RTSP</Protocol></Transport>\
                 </StreamSetup><ProfileToken>{}</ProfileToken></GetStreamUri>",
                escape(&token)
            );
            let address = |a: Node| all(a, "Uri").next()?.text().map(str::to_owned);
            let address = self.client.ask(&self.media, &ask, address)?;
            if let Some(url) = self.reachable(&address) {
                streams.push(Profile { url, ..profile });
            }
        }
        Ok(streams)
    }

    /// The address at the host where the camera answered, without a login.
    fn reachable(&self, address: &str) -> Option<String> {
        let mut url = Url::parse(address.trim()).ok()?;
        url.set_host(Some(self.client.host())).ok()?;
        url.set_username("").ok()?;
        url.set_password(None).ok()?;
        (url.scheme() == "rtsp").then(|| url.into())
    }

    /// The camera as something that can be turned, if it can.
    pub fn movable(self) -> Result<Movable, String> {
        const CANNOT: &str = "this camera cannot be turned";
        let profiles = self.profiles(|p| {
            child(p, "PTZConfiguration")?;
            p.attribute("token").map(str::to_owned)
        })?;
        let profile = profiles.into_iter().next().ok_or(CANNOT)?;
        Ok(Movable {
            path: self.ptz.ok_or(CANNOT)?,
            client: self.client,
            profile,
        })
    }
}

impl Movable {
    fn ask<T>(
        &self,
        name: &str,
        content: &str,
        read: impl FnOnce(Node) -> Option<T>,
    ) -> Result<T, String> {
        let profile = escape(&self.profile);
        let ask = format!(
            "<{name} xmlns=\"{PTZ}\"><ProfileToken>{profile}</ProfileToken>{content}</{name}>"
        );
        self.client.ask(&self.path, &ask, read)
    }

    /// Turns until `stop`, or for `MOVES_FOR` if the camera keeps to it.
    pub fn go(&self, speed: Speed) -> Result<(), String> {
        const SCHEMA: &str = "xmlns=\"http://www.onvif.org/ver10/schema\"";
        let part = |n: f32| {
            if n.is_finite() {
                n.clamp(-1.0, 1.0)
            } else {
                0.0
            }
        };
        let (pan, tilt, zoom) = (part(speed.pan), part(speed.tilt), part(speed.zoom));
        let mut velocity = String::new();
        // Cameras without a zoom refuse to be asked for one, even for none.
        if pan != 0.0 || tilt != 0.0 || zoom == 0.0 {
            velocity += &format!("<PanTilt {SCHEMA} x=\"{pan}\" y=\"{tilt}\"/>");
        }
        if zoom != 0.0 {
            velocity += &format!("<Zoom {SCHEMA} x=\"{zoom}\"/>");
        }
        let seconds = MOVES_FOR.as_secs();
        let content = format!("<Velocity>{velocity}</Velocity><Timeout>PT{seconds}S</Timeout>");
        self.ask("ContinuousMove", &content, |_| Some(()))
    }

    pub fn stop(&self) -> Result<(), String> {
        let content = "<PanTilt>true</PanTilt><Zoom>true</Zoom>";
        self.ask("Stop", content, |_| Some(()))
    }

    pub fn presets(&self) -> Result<Vec<Preset>, String> {
        self.ask("GetPresets", "", |answer| {
            let preset = |p: Node| {
                let token = p.attribute("token")?.to_owned();
                let name = text(p, "Name").unwrap_or_default().trim().to_owned();
                let name = if name.is_empty() { token.clone() } else { name };
                Some(Preset { token, name })
            };
            Some(all(answer, "Preset").filter_map(preset).collect())
        })
    }

    pub fn go_to(&self, preset: &str) -> Result<(), String> {
        let content = format!("<PresetToken>{}</PresetToken>", escape(preset));
        self.ask("GotoPreset", &content, |_| Some(()))
    }

    /// Remembers where the camera looks now.
    pub fn remember(&self, name: &str) -> Result<(), String> {
        let content = format!("<PresetName>{}</PresetName>", escape(name));
        self.ask("SetPreset", &content, |_| Some(()))
    }
}

#[cfg(test)]
mod tests;
