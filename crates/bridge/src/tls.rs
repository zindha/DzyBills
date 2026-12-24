use std::{fs, io::Write, net::Ipv4Addr, path::Path, sync::Arc};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use rcgen::{CertificateParams, KeyPair};
use sha2::{Digest, Sha256};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{ServerConfig, crypto::ring, pki_types::PrivatePkcs8KeyDer},
};

use crate::{BridgeError, invalid};

pub(super) struct Identity {
    pub acceptor: TlsAcceptor,
    pub certificate: Vec<u8>,
    pub pin: String,
}

// Keep the signing key outside the bill upload tree. A new certificate can cover
// the selected LAN address on each start without changing the paired SPKI pin.
pub(super) fn load(root: &Path, address: Ipv4Addr) -> Result<Identity, BridgeError> {
    let path = root.join("bridge-key.pk8");
    let key = match fs::read(&path) {
        Ok(bytes) => KeyPair::try_from(bytes.as_slice()).map_err(|_| {
            invalid("Cannot read the bridge TLS identity. Restore the original bridge key.")
        })?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let key =
                KeyPair::generate().map_err(|_| invalid("Cannot generate the bridge TLS key"))?;
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(path)?;
            file.write_all(key.serialized_der())?;
            file.sync_all()?;
            key
        }
        Err(e) => return Err(e.into()),
    };
    let pin = URL_SAFE_NO_PAD.encode(Sha256::digest(key.public_key_der()));
    let cert = CertificateParams::new(vec![address.to_string()])
        .and_then(|params| params.self_signed(&key))
        .map_err(|_| invalid("Cannot create the bridge TLS certificate"))?;
    let config = ServerConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|_| invalid("No suitable TLS protocol"))?
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.der().clone()],
            PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        )
        .map_err(|_| invalid("Cannot configure bridge TLS"))?;
    Ok(Identity {
        acceptor: TlsAcceptor::from(Arc::new(config)),
        certificate: cert.der().to_vec(),
        pin,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_preserves_pin_and_corrupt_key_fails_closed() {
        let root = tempfile::tempdir().unwrap();
        let first = load(root.path(), Ipv4Addr::LOCALHOST).unwrap();
        let second = load(root.path(), Ipv4Addr::new(192, 168, 1, 2)).unwrap();
        assert_eq!(first.pin, second.pin);
        assert_ne!(first.certificate, second.certificate);
        fs::write(root.path().join("bridge-key.pk8"), b"invalid").unwrap();
        assert!(load(root.path(), Ipv4Addr::LOCALHOST).is_err());
    }
}
