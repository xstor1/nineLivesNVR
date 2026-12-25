//! An encrypted connection to a broker, and whom it may be made to.

use std::sync::Arc;

use rumqttc::TlsError;
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, aws_lc_rs, verify_tls12_signature, verify_tls13_signature};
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
        verify_tls13_signature(message, shown, signed, known)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        let known = &self.provider.signature_verification_algorithms;
        known.supported_schemes()
    }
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

pub fn explain(error: &TlsError) -> String {
    let inner = match error {
        TlsError::TLS(e) => Some(e),
        TlsError::Io(e) => e.get_ref().and_then(|e| e.downcast_ref::<Error>()),
        _ => None,
    };
    match inner {
        Some(Error::InvalidCertificate(why)) => match why {
            // The second one: somebody made a new authority with the name of the old one.
            // The others: a certificate that was made to sign, but is shown itself.
            CertificateError::UnknownIssuer
            | CertificateError::BadSignature
            | CertificateError::Other(_) => {
                "nobody known has signed the certificate of the broker. Put the one it has now \
                 into the settings"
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
        Some(Error::InvalidMessage(_)) => {
            "the broker does not encrypt at this port, usually it is 8883".into()
        }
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
    use rustls::{ServerConfig, ServerConnection, StreamOwned};

    use crate::mqtt::Link;

    use super::*;

    type Shown = (CertificateDer<'static>, KeyPair);

    /// A broker that takes one connection, encrypted if it has something to show.
    fn broker(shown: Option<Shown>) -> u16 {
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
            let Some((shown, key)) = shown else {
                return answer(stream);
            };
            let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key.serialize_der()));
            let provider = Arc::new(aws_lc_rs::default_provider());
            let server = ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![shown], key)
                .unwrap();
            let server = ServerConnection::new(server.into()).unwrap();
            answer(StreamOwned::new(server, stream));
        });
        port
    }

    /// What the connection says in the end.
    async fn connect(shown: Option<Shown>, given: Option<&str>) -> Option<String> {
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
            connect(Some(signed(params("127.0.0.1"))), given).await,
            None
        );
        for (shown, given, why) in [
            (Some(signed(params("127.0.0.1"))), None, "nobody known"),
            (Some(signed(params("else.home"))), given, "another name"),
            (Some(signed(old())), given, "expired"),
            (None, given, "does not encrypt"),
            (Some((own.der().clone(), again)), None, "nobody known"),
        ] {
            let error = connect(shown, given).await.unwrap_or_default();
            assert!(error.contains(why), "{why}: {error}");
        }

        // One that somebody has made for the broker alone, as most guides say. It is
        // enough that it is the same, but it is the only one then.
        for made in [params("else.home"), old()] {
            let key = KeyPair::generate().unwrap();
            let alone = made.self_signed(&key).unwrap();
            let shown = (alone.der().clone(), key);
            assert_eq!(connect(Some(shown), Some(&alone.pem())).await, None);
            let other = connect(Some(signed(params("127.0.0.1"))), Some(&alone.pem())).await;
            assert!(other.unwrap_or_default().contains("nobody known"));
        }
    }
}
