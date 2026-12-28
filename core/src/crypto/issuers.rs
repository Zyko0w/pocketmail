//! Contrôle de l'autorité qui a délivré un certificat S/MIME.
//!
//! Chaque système a sa liste d'autorités : Windows vérifie lui-même (`pocketmail-certs`), Android
//! fournit ses racines à [`Roots`].

use base64::{Engine, prelude::BASE64_STANDARD};
use rustls::pki_types::{CertificateDer, TrustAnchor, UnixTime};
use webpki::{EndEntityCert, KeyUsage, anchor_from_trusted_cert, ring};

use crate::model::Authority;

pub trait Issuers: Send + Sync {
    /// Remonte de `leaf` à une autorité reconnue, à l'aide des certificats joints au message.
    /// `online` : demande en plus à l'autorité si le certificat est révoqué.
    fn check(&self, leaf: &[u8], others: &[Vec<u8>], online: bool) -> Authority;
}

/// `id-kp-emailProtection`, sans l'en-tête ASN.1.
const FOR_MAIL: &[u8] = &[0x2b, 6, 1, 5, 5, 7, 3, 4];

/// Liste de racines fournie par le système. Ne sait pas interroger les autorités.
pub struct Roots(Vec<TrustAnchor<'static>>);

impl Roots {
    /// Les certificats illisibles sont ignorés.
    pub fn new(certs: &[Vec<u8>]) -> Self {
        Self(
            certs
                .iter()
                .filter_map(|c| {
                    let c = CertificateDer::from(c.as_slice());
                    anchor_from_trusted_cert(&c).ok().map(|a| a.to_owned())
                })
                .collect(),
        )
    }
}

impl Roots {
    /// Un certificat DER en base64 par ligne.
    pub fn from_base64(text: &str) -> Self {
        let certs: Vec<Vec<u8>> = text
            .lines()
            .filter_map(|l| BASE64_STANDARD.decode(l.trim()).ok())
            .collect();
        Self::new(&certs)
    }
}

impl Issuers for Roots {
    fn check(&self, leaf: &[u8], others: &[Vec<u8>], _: bool) -> Authority {
        if self.0.is_empty() {
            return Authority::Unchecked;
        }
        let leaf = CertificateDer::from(leaf);
        let others: Vec<CertificateDer<'_>> = others
            .iter()
            .map(|c| CertificateDer::from(c.as_slice()))
            .collect();
        let valid = EndEntityCert::try_from(&leaf).is_ok_and(|c| {
            c.verify_for_usage(
                &[
                    ring::RSA_PKCS1_2048_8192_SHA256,
                    ring::RSA_PKCS1_2048_8192_SHA384,
                    ring::RSA_PKCS1_2048_8192_SHA512,
                    ring::RSA_PSS_2048_8192_SHA256_LEGACY_KEY,
                    ring::RSA_PSS_2048_8192_SHA384_LEGACY_KEY,
                    ring::RSA_PSS_2048_8192_SHA512_LEGACY_KEY,
                    ring::ECDSA_P256_SHA256,
                    ring::ECDSA_P256_SHA384,
                    ring::ECDSA_P384_SHA256,
                    ring::ECDSA_P384_SHA384,
                    ring::ED25519,
                ],
                &self.0,
                &others,
                UnixTime::now(),
                KeyUsage::required_if_present(FOR_MAIL),
                None,
                None,
            )
            .is_ok()
        });
        if valid {
            Authority::Recognized
        } else {
            Authority::Unknown
        }
    }
}
