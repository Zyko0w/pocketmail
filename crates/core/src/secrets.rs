//! Stockage des secrets. Sous Windows : gestionnaire d'identifiants (chiffré par DPAPI,
//! lié à la session de l'utilisateur). Jamais de secret dans le fichier de configuration.

use std::{collections::HashMap, sync::Mutex};

use crate::Result;

pub trait SecretStore: Send + Sync + 'static {
    fn get(&self, key: &str) -> Result<Option<String>>;
    fn set(&self, key: &str, value: &str) -> Result<()>;
    fn delete(&self, key: &str) -> Result<()>;
}

#[cfg(not(target_os = "android"))]
pub use system::SystemStore;

/// Sur Android, le coffre est fourni par l'application (Android Keystore).
#[cfg(not(target_os = "android"))]
mod system {
    use super::SecretStore;
    use crate::{Error, Result};

    const SERVICE: &str = "PocketMail";
    /// Windows limite une entrée à 2 560 octets ; un jeton Microsoft peut dépasser cette taille.
    const CHUNK: usize = 2048;

    /// Coffre du système d'exploitation.
    pub struct SystemStore;

    impl SystemStore {
        fn entry(key: &str, i: usize) -> Result<keyring::Entry> {
            keyring::Entry::new(SERVICE, &format!("{key}#{i}")).map_err(err)
        }
    }

    fn err(e: keyring::Error) -> Error {
        Error::Secrets(e.to_string())
    }

    impl SecretStore for SystemStore {
        fn get(&self, key: &str) -> Result<Option<String>> {
            let mut out = Vec::new();
            for i in 0.. {
                match Self::entry(key, i)?.get_secret() {
                    Ok(mut part) => {
                        let more = part.len() > CHUNK && part.pop().is_some();
                        out.append(&mut part);
                        if !more {
                            break;
                        }
                    }
                    Err(keyring::Error::NoEntry) if i == 0 => return Ok(None),
                    Err(e) => return Err(err(e)),
                }
            }
            String::from_utf8(out)
                .map(Some)
                .map_err(|_| Error::Secrets("entrée illisible".into()))
        }

        fn set(&self, key: &str, value: &str) -> Result<()> {
            // Un morceau suivi d'un autre porte un octet de continuation final.
            let chunks: Vec<&[u8]> = value.as_bytes().chunks(CHUNK).collect();
            let last = chunks.len().saturating_sub(1);
            if chunks.is_empty() {
                return Self::entry(key, 0)?.set_secret(b"").map_err(err);
            }
            for (i, chunk) in chunks.iter().enumerate().rev() {
                let mut data = chunk.to_vec();
                if i < last {
                    data.push(b'+');
                }
                Self::entry(key, i)?.set_secret(&data).map_err(err)?;
            }
            Ok(())
        }

        fn delete(&self, key: &str) -> Result<()> {
            for i in 0..16 {
                match Self::entry(key, i)?.delete_credential() {
                    Ok(()) => {}
                    Err(keyring::Error::NoEntry) => break,
                    Err(e) => return Err(err(e)),
                }
            }
            Ok(())
        }
    }
}

/// Coffre volatil, pour les tests.
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, String>>);

impl MemoryStore {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(self.map().get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.map().insert(key.into(), value.into());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.map().remove(key);
        Ok(())
    }
}
