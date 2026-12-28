//! Connexions TLS. Les certificats sont vérifiés par le système (magasin Windows).
//!
//! Seule exception, non configurable : la boucle locale (`127.0.0.1`, `localhost`), utilisée par
//! des passerelles comme Proton Mail Bridge avec un certificat auto-signé.

use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

use rustls::{
    ClientConfig, DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::CryptoProvider,
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use rustls_platform_verifier::ConfigVerifierExt;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

use crate::{
    Error, Result,
    model::{Security, Server},
};

const CONNECT: Duration = Duration::from_secs(15);

pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send + Sync + std::fmt::Debug {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + Sync + std::fmt::Debug> Stream for T {}
pub type BoxStream = Box<dyn Stream>;

/// `ring` plutôt que `aws-lc-rs` : ce dernier exige CMake et NASM pour compiler sous Windows.
#[expect(
    deprecated,
    reason = "avertissement post-quantique, sans objet pour IMAP/SMTP aujourd'hui"
)]
fn provider() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// À appeler une fois au démarrage.
pub fn init() {
    // Une erreur signifie seulement qu'un fournisseur est déjà installé.
    let _ = provider().install_default();
}

pub fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Refuse toute configuration qui enverrait un mot de passe en clair sur le réseau.
pub fn check(server: &Server) -> Result<()> {
    if server.host.trim().is_empty() || server.port == 0 {
        return Err(Error::invalid("Indiquez l'adresse et le port du serveur."));
    }
    if server.security == Security::None && !is_loopback(&server.host) {
        return Err(Error::invalid(
            "Connexion non chiffrée refusée : choisissez TLS ou STARTTLS.",
        ));
    }
    Ok(())
}

#[derive(Debug)]
struct LoopbackVerifier(Arc<CryptoProvider>);

impl ServerCertVerifier for LoopbackVerifier {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Configuration vérifiée par le magasin de certificats du système.
pub fn system() -> Result<ClientConfig> {
    ClientConfig::with_platform_verifier().map_err(|e| Error::invalid(e.to_string()))
}

/// Une seule configuration pour toutes les connexions : elle retient les sessions TLS, et se
/// reconnecter au même serveur demande alors moins d'échanges.
fn config(host: &str) -> Result<Arc<ClientConfig>> {
    static SHARED: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    if is_loopback(host) {
        let provider = Arc::new(provider());
        let config = ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(|e| Error::Connect {
                host: host.into(),
                reason: e.to_string(),
            })?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(LoopbackVerifier(provider)))
            .with_no_client_auth();
        return Ok(Arc::new(config));
    }
    if let Some(c) = SHARED.get() {
        return Ok(c.clone());
    }
    let new = ClientConfig::with_platform_verifier().map_err(|e| Error::Connect {
        host: host.into(),
        reason: e.to_string(),
    })?;
    Ok(SHARED.get_or_init(|| Arc::new(new)).clone())
}

async fn handshake(tcp: TcpStream, host: &str) -> Result<BoxStream> {
    let fail = |reason: String| Error::Connect {
        host: host.into(),
        reason,
    };
    let name = ServerName::try_from(host.to_string()).map_err(|e| fail(e.to_string()))?;
    let tls = tokio_rustls::TlsConnector::from(config(host)?)
        .connect(name, tcp)
        .await
        .map_err(|e| fail(e.to_string()))?;
    Ok(Box::new(tls))
}

/// Lit une ligne octet par octet : rien de ce qui suit le STARTTLS ne doit être mis en tampon,
/// sinon un attaquant pourrait injecter des réponses en clair avant la négociation.
async fn line(tcp: &mut TcpStream) -> std::io::Result<String> {
    let mut out = Vec::new();
    while out.last() != Some(&b'\n') && out.len() < 4096 {
        out.push(tcp.read_u8().await?);
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Ouvre une connexion IMAP prête pour l'authentification (message d'accueil déjà lu).
pub async fn connect_imap(server: &Server) -> Result<BoxStream> {
    check(server)?;
    let host = server.host.as_str();
    let fail = |e: std::io::Error| Error::Connect {
        host: host.into(),
        reason: e.to_string(),
    };
    timeout(CONNECT, async {
        let mut tcp = TcpStream::connect((host, server.port))
            .await
            .map_err(fail)?;
        let _ = tcp.set_nodelay(true);
        match server.security {
            Security::Tls => {
                let mut s = handshake(tcp, host).await?;
                let mut seen = 0u8;
                while seen != b'\n' {
                    seen = s.read_u8().await.map_err(fail)?;
                }
                Ok(s)
            }
            Security::Starttls => {
                line(&mut tcp).await.map_err(fail)?;
                tcp.write_all(b"s1 STARTTLS\r\n").await.map_err(fail)?;
                let reply = line(&mut tcp).await.map_err(fail)?;
                if !reply.to_ascii_uppercase().starts_with("S1 OK") {
                    return Err(Error::Connect {
                        host: host.into(),
                        reason: "le serveur refuse STARTTLS".into(),
                    });
                }
                handshake(tcp, host).await
            }
            Security::None => {
                line(&mut tcp).await.map_err(fail)?;
                Ok(Box::new(tcp) as BoxStream)
            }
        }
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// L'exception de la boucle locale ne doit jamais passer dans la configuration partagée.
    #[test]
    fn real_servers_share_one_verified_configuration() {
        init();
        let (Ok(local), Ok(a), Ok(b)) = (config("127.0.0.1"), config("a.fr"), config("b.fr"))
        else {
            panic!("configuration TLS");
        };
        assert!(Arc::ptr_eq(&a, &b) && !Arc::ptr_eq(&a, &local));
    }

    #[test]
    fn cleartext_is_refused_outside_loopback() {
        let s = |host: &str| Server {
            host: host.into(),
            port: 143,
            security: Security::None,
        };
        assert!(check(&s("imap.x.fr")).is_err());
        assert!(check(&s("127.0.0.1.evil.fr")).is_err());
        assert!(check(&s("127.0.0.1")).is_ok());
    }
}
