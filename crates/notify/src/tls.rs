//! An encrypted connection to a broker, and whom it may be made to.

use std::sync::Arc;

use rumqttc::TlsError;
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{
    CryptoProvider, aws_lc_rs, verify_tls12_signature, verify_tls13_signature,
    verify_tls13_signature_with_raw_key,
};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, Error, RootCertStore, SignatureScheme,
};

/// At home most brokers have a certificate that somebody made there. Such a one is given in
/// the settings, and then nothing else counts. Otherwise the usual authorities do.
#[derive(Debug)]
struct Trust {
    /// Those of the settings. The broker may show one of them itself, whatever name and
    /// time it has: it is known already.
    own: Vec<CertificateDer<'static>>,
    /// For what was signed by somebody. `None` if nobody could have.
    signed: Option<Arc<WebPkiServerVerifier>>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Trust {
    fn verify_server_cert(
        &self,
        shown: &CertificateDer<'_>,
        between: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if self.own.iter().any(|own| own == shown) {
            return Ok(ServerCertVerified::assertion());
        }
        match &self.signed {
            Some(signed) => signed.verify_server_cert(shown, between, name, ocsp, now),
            None => Err(CertificateError::UnknownIssuer.into()),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        shown: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let known = &self.provider.signature_verification_algorithms;
        verify_tls12_signature(message, shown, signed, known)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        shown: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let known = &self.provider.signature_verification_algorithms;
        if self.own.iter().any(|own| own == shown)
            && let Some(key) = key_of(shown)
        {
            return verify_tls13_signature_with_raw_key(message, &key.into(), signed, known);
        }
        verify_tls13_signature(message, shown, signed, known)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        let known = &self.provider.signature_verification_algorithms;
        known.supported_schemes()
    }
}

/// One value of DER.
struct Value<'a> {
    kind: u8,
    whole: &'a [u8],
    inside: &'a [u8],
    /// What follows.
    rest: &'a [u8],
}

fn value(der: &[u8]) -> Option<Value<'_>> {
    let (&[kind, short], long) = der.split_first_chunk()?;
    let (length, head) = match short.checked_sub(0x80) {
        None => (usize::from(short), 2),
        Some(bytes @ 1..=3) => {
            let bytes = long.get(..usize::from(bytes))?;
            let length = bytes.iter().fold(0, |sum, b| sum << 8 | usize::from(*b));
            (length, 2 + bytes.len())
        }
        Some(_) => return None,
    };
    let (whole, rest) = der.split_at_checked(head + length)?;
    let inside = &whole[head..];
    Some(Value {
        kind,
        whole,
        inside,
        rest,
    })
}

/// The public key of a certificate. rustls reads only those of version 3, but the usual
/// commands for a broker at home make version 1 with OpenSSL before 3.2.
fn key_of(certificate: &[u8]) -> Option<&[u8]> {
    let signed = value(value(certificate)?.inside)?;
    let mut field = value(signed.inside)?;
    // The version stands at the beginning only since version 2.
    if field.kind == 0xa0 {
        field = value(field.rest)?;
    }
    // Number, kind of signature, who signed it, for how long, for whom.
    for _ in 0..5 {
        field = value(field.rest)?;
    }
    (field.kind == 0x30).then_some(field.whole)
}

/// `own` are the certificates of the settings, if there are any.
pub fn client(own: Vec<Vec<u8>>) -> Result<ClientConfig, Error> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let own: Vec<_> = own.into_iter().map(CertificateDer::from).collect();
    let mut roots = RootCertStore::empty();
    if own.is_empty() {
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    } else {
        roots.add_parsable_certificates(own.iter().cloned());
    }
    let signed = WebPkiServerVerifier::builder_with_provider(roots.into(), provider.clone());
    let trust = Trust {
        own,
        signed: signed.build().ok(),
        provider: provider.clone(),
    };
    let client = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        // It is not dangerous here: everything is checked, only a known certificate is enough.
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(trust));
    Ok(client.with_no_client_auth())
}

const NOT_ENCRYPTED: &str = "the broker does not seem to encrypt at this port, usually it is 8883";

fn hung_up(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, UnexpectedEof};
    let kind = error.kind();
    matches!(
        kind,
        UnexpectedEof | ConnectionReset | ConnectionAborted | BrokenPipe
    )
}

pub fn explain(error: &TlsError) -> String {
    let inner = match error {
        TlsError::TLS(e) => Some(e),
        TlsError::Io(e) => e.get_ref().and_then(|e| e.downcast_ref::<Error>()),
        _ => None,
    };
    match inner {
        Some(Error::InvalidCertificate(why)) => match why {
            // The second one: somebody made a new authority with the name of the old one.
            // The others: one that was made to sign, but is shown itself, and one of an old
            // kind, which counts only if it is given itself.
            CertificateError::UnknownIssuer
            | CertificateError::BadSignature
            | CertificateError::Other(_) => {
                "nobody known has signed the certificate of the broker. Put its own one, as it \
                 is now, into the settings"
            }
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
                "the certificate of the broker is for another name. Enter the broker by that \
                 name, or put its own certificate into the settings"
            }
            CertificateError::Expired | CertificateError::ExpiredContext { .. } => {
                "the certificate of the broker has expired, or the clock here is wrong"
            }
            _ => "the certificate of the broker is not valid",
        }
        .into(),
        Some(Error::InvalidMessage(_)) => NOT_ENCRYPTED.into(),
        // Mosquitto closes the connection when it gets something it does not know.
        None if matches!(error, TlsError::Io(e) if hung_up(e)) => NOT_ENCRYPTED.into(),
        _ => "the encrypted connection to the broker could not be made".into(),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    use rcgen::{
        BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair, date_time_ymd,
    };
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    use rustls::sign::{CertifiedKey, SingleCertAndKey};
    use rustls::{ServerConfig, ServerConnection, StreamOwned};

    use crate::mqtt::Link;

    use super::*;
    use Broker::{Answers, Encrypts, Leaves};

    type Shown = (CertificateDer<'static>, KeyPair);

    /// A broker that takes one connection.
    enum Broker {
        Encrypts(Shown),
        /// It answers without encryption.
        Answers,
        /// It leaves when it does not understand.
        Leaves,
    }

    fn broker(broker: Broker) -> u16 {
        fn answer(mut stream: impl Read + Write) {
            let mut some = [0; 4096];
            // CONNACK: accepted. Nobody else is meant by it.
            if stream.read(&mut some).is_ok_and(|n| n > 0) {
                let _ = stream.write_all(&[0x20, 2, 0, 0]);
            }
            let _ = stream.read(&mut some);
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (shown, key) = match broker {
                Broker::Encrypts(shown) => shown,
                Broker::Answers => return answer(stream),
                Broker::Leaves => {
                    let _ = (&stream).read(&mut [0; 4096]);
                    return;
                }
            };
            let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key.serialize_der()));
            let provider = Arc::new(aws_lc_rs::default_provider());
            // Without a look at the certificate, as Mosquitto shows it.
            let key = provider.key_provider.load_private_key(key).unwrap();
            let shown = CertifiedKey::new(vec![shown], key);
            let server = ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_cert_resolver(Arc::new(SingleCertAndKey::from(shown)));
            let server = ServerConnection::new(server.into()).unwrap();
            answer(StreamOwned::new(server, stream));
        });
        port
    }

    /// What the connection says in the end.
    async fn connect(shown: Broker, given: Option<&str>) -> Option<String> {
        let settings = config::Mqtt {
            enabled: true,
            server: format!("127.0.0.1:{}", broker(shown)),
            username: None,
            password: None,
            encrypted: true,
            certificate: given.map(str::to_owned),
            topic: "ninelives".into(),
            discovery: false,
        };
        let dir = tempfile::tempdir().unwrap();
        let link = Link::open(&settings, dir.path()).unwrap();
        for _ in 0..500 {
            let error = link.error();
            if error.as_deref() != Some("not connected yet") {
                return error;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("neither connected nor refused");
    }

    fn params(name: &str) -> CertificateParams {
        CertificateParams::new([name.to_owned()]).unwrap()
    }

    fn pem(der: &[u8]) -> String {
        use base64::Engine;
        let text = base64::prelude::BASE64_STANDARD.encode(der);
        format!("-----BEGIN CERTIFICATE-----\n{text}\n-----END CERTIFICATE-----\n")
    }

    /// As `openssl x509 -req` makes them without a file of extensions.
    fn version_1() -> Shown {
        use rcgen::{PublicKeyData, SigningKey};
        fn put(kind: u8, parts: &[&[u8]]) -> Vec<u8> {
            let inside = parts.concat();
            let length = u16::try_from(inside.len()).unwrap().to_be_bytes();
            [&[kind, 0x82][..], &length, &inside].concat()
        }
        let key = KeyPair::generate().unwrap();
        // ECDSA with SHA-256.
        let kind = [0x30, 10, 6, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, 2];
        let (from, to) = (
            put(0x17, &[b"260101000000Z"]),
            put(0x17, &[b"360101000000Z"]),
        );
        let (nobody, time) = (put(0x30, &[]), put(0x30, &[&from, &to]));
        let public = key.subject_public_key_info();
        let signed = put(0x30, &[&[2, 1, 7], &kind, &nobody, &time, &nobody, &public]);
        let signature = put(3, &[&[0], &key.sign(&signed).unwrap()]);
        let all = put(0x30, &[&signed, &kind, &signature]);
        (all.into(), key)
    }

    #[test]
    fn a_broken_certificate_has_no_key() {
        let (whole, _) = version_1();
        assert!(key_of(&whole).is_some());
        for end in 0..whole.len() {
            assert_eq!(key_of(&whole[..end]), None);
        }
    }

    #[tokio::test]
    async fn only_the_right_broker_is_talked_to() {
        let mut own = params("home");
        own.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let key = KeyPair::generate().unwrap();
        let again = KeyPair::try_from(key.serialize_der()).unwrap();
        let own = CertifiedIssuer::self_signed(own, key).unwrap();
        let signed = |params: CertificateParams| -> Shown {
            let key = KeyPair::generate().unwrap();
            let shown = params.signed_by(&key, &own).unwrap();
            (shown.der().clone(), key)
        };
        let old = || {
            let mut old = params("127.0.0.1");
            old.not_before = date_time_ymd(2020, 1, 1);
            old.not_after = date_time_ymd(2021, 1, 1);
            old
        };
        let given = own.pem();
        let given = Some(given.as_str());

        assert_eq!(
            connect(Encrypts(signed(params("127.0.0.1"))), given).await,
            None
        );
        for (shown, given, why) in [
            (Encrypts(signed(params("127.0.0.1"))), None, "nobody known"),
            (Encrypts(signed(params("else.home"))), given, "another name"),
            (Encrypts(signed(old())), given, "expired"),
            (Answers, given, "not seem to encrypt"),
            (Leaves, given, "not seem to encrypt"),
            (Encrypts((own.der().clone(), again)), None, "nobody known"),
        ] {
            let error = connect(shown, given).await.unwrap_or_default();
            assert!(error.contains(why), "{why}: {error}");
        }

        // One that somebody has made for the broker alone, as most guides say. It is
        // enough that it is the same, but it is the only one then.
        let new = |made: CertificateParams| {
            let key = KeyPair::generate().unwrap();
            (made.self_signed(&key).unwrap().der().clone(), key)
        };
        for shown in [new(params("else.home")), new(old()), version_1()] {
            let pem = pem(&shown.0);
            // Everybody can get the certificate, but not the key that belongs to it.
            let copied = (shown.0.clone(), KeyPair::generate().unwrap());
            assert_eq!(connect(Encrypts(shown), Some(&pem)).await, None);
            let copied = connect(Encrypts(copied), Some(&pem)).await;
            assert!(copied.unwrap_or_default().contains("nobody known"));
            let other = connect(Encrypts(signed(params("127.0.0.1"))), Some(&pem)).await;
            assert!(other.unwrap_or_default().contains("nobody known"));
        }
    }
}
