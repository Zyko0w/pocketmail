//! Export d'un PC à l'autre : comptes, réglages, règles et mots de passe dans un fichier chiffré.
//!
//! Argon2id dérive la clé, XChaCha20-Poly1305 chiffre et authentifie. L'en-tête est inclus dans
//! les données authentifiées. Les jetons Google/Microsoft ne sont **pas** exportés : ces comptes
//! demandent une reconnexion sur le nouveau PC.

use std::collections::BTreeMap;

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{Error, Result, config::Config};

const MAGIC: &[u8; 8] = b"PKTMAIL1";
const SALT: usize = 16;
const NONCE: usize = 24;
const HEADER: usize = MAGIC.len() + SALT + NONCE;
pub const MIN_PASSWORD: usize = 10;

#[derive(Serialize, Deserialize)]
pub struct Bundle {
    pub config: Config,
    /// Clé du coffre → valeur.
    pub secrets: BTreeMap<String, String>,
}

fn key(password: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    // Paramètres figés avec la version du format : ils ne sont jamais lus depuis le fichier.
    let params = Params::new(64 * 1024, 3, 1, Some(32)).map_err(|_| Error::BadBackup)?;
    let mut out = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, out.as_mut())
        .map_err(|_| Error::BadBackup)?;
    Ok(out)
}

pub fn seal(bundle: &Bundle, password: &str) -> Result<Vec<u8>> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(Error::invalid(format!(
            "Choisissez un mot de passe d'au moins {MIN_PASSWORD} caractères."
        )));
    }
    let mut out = vec![0u8; HEADER];
    out[..MAGIC.len()].copy_from_slice(MAGIC);
    getrandom::fill(&mut out[MAGIC.len()..])
        .map_err(|e| Error::invalid(format!("Générateur aléatoire indisponible : {e}")))?;
    let key = key(password, &out[MAGIC.len()..MAGIC.len() + SALT])?;
    let plain =
        Zeroizing::new(serde_json::to_vec(bundle).map_err(|e| Error::invalid(e.to_string()))?);
    let sealed = XChaCha20Poly1305::new(key.as_ref().into())
        .encrypt(
            XNonce::from_slice(&out[MAGIC.len() + SALT..HEADER]),
            Payload {
                msg: &plain,
                aad: &out[..HEADER],
            },
        )
        .map_err(|_| Error::BadBackup)?;
    out.extend_from_slice(&sealed);
    Ok(out)
}

pub fn open(data: &[u8], password: &str) -> Result<Bundle> {
    if data.len() < HEADER || !data.starts_with(MAGIC) {
        return Err(Error::invalid(
            "Ce fichier n'est pas un export Pocket Mail.",
        ));
    }
    let (header, body) = data.split_at(HEADER);
    let key = key(password, &header[MAGIC.len()..MAGIC.len() + SALT])?;
    let plain = XChaCha20Poly1305::new(key.as_ref().into())
        .decrypt(
            XNonce::from_slice(&header[MAGIC.len() + SALT..]),
            Payload {
                msg: body,
                aad: header,
            },
        )
        .map_err(|_| Error::BadBackup)?;
    serde_json::from_slice(&Zeroizing::new(plain)).map_err(|_| Error::BadBackup)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests")]
mod tests {
    use super::*;

    fn bundle() -> Bundle {
        Bundle {
            config: Config::default(),
            secrets: [("account:1".to_string(), "s3cret-value".to_string())].into(),
        }
    }

    #[test]
    fn roundtrip_restores_secrets() {
        let sealed = seal(&bundle(), "correct horse").unwrap();
        assert_eq!(
            open(&sealed, "correct horse").unwrap().secrets,
            bundle().secrets
        );
    }

    #[test]
    fn sealed_file_does_not_leak_secret() {
        let sealed = seal(&bundle(), "correct horse").unwrap();
        assert!(!sealed.windows(12).any(|w| w == b"s3cret-value"));
    }

    #[test]
    fn wrong_password_is_rejected() {
        let sealed = seal(&bundle(), "correct horse").unwrap();
        assert!(matches!(
            open(&sealed, "wrong horse!"),
            Err(Error::BadBackup)
        ));
    }

    #[test]
    fn any_flipped_byte_is_rejected() {
        let sealed = seal(&bundle(), "correct horse").unwrap();
        for i in [MAGIC.len(), HEADER - 1, HEADER, sealed.len() - 1] {
            let mut bad = sealed.clone();
            bad[i] ^= 1;
            assert!(
                matches!(open(&bad, "correct horse"), Err(Error::BadBackup)),
                "octet {i}"
            );
        }
    }

    #[test]
    fn short_password_is_refused() {
        assert!(matches!(seal(&bundle(), "court"), Err(Error::Invalid(_))));
    }
}
