//! Recherche de mises à jour dans les publications GitHub du projet.
//!
//! Windows vérifie la signature de l'installateur (module de mise à jour de Tauri). Android
//! vérifie lui-même que le nouvel APK porte la même clé que l'ancien. L'empreinte contrôlée ici
//! ne sert qu'à détecter un téléchargement abîmé.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Error, MailService, Result};

const BASE: &str = "https://github.com/Zyko0w/pocketmail/releases/";
/// Fichier décrivant la dernière version, commun à Windows et Android.
pub const LATEST: &str =
    "https://github.com/Zyko0w/pocketmail/releases/latest/download/latest.json";
const MAX_APK: usize = 100 << 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub url: String,
    pub sha256: String,
}

#[derive(Debug, Deserialize)]
struct Latest {
    version: String,
    #[serde(default)]
    notes: String,
    android: Option<Package>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Update {
    pub version: String,
    pub notes: String,
    pub package: Package,
}

fn parts(v: &str) -> Option<[u32; 3]> {
    let mut n = v
        .trim()
        .trim_start_matches('v')
        .split('.')
        .map(|x| x.parse().ok());
    let out = [n.next()??, n.next()??, n.next()??];
    n.next().is_none().then_some(out)
}

fn newer(candidate: &str, current: &str) -> bool {
    matches!((parts(candidate), parts(current)), (Some(a), Some(b)) if a > b)
}

fn read(raw: &str, current: &str) -> Option<Update> {
    let l: Latest = serde_json::from_str(raw).ok()?;
    let package = l.android?;
    (newer(&l.version, current) && package.url.starts_with(BASE)).then_some(Update {
        version: l.version,
        notes: l.notes,
        package,
    })
}

impl MailService {
    /// Mise à jour Android disponible. Sans publication, ou hors ligne : rien.
    pub async fn check_update(&self, current: &str) -> Result<Option<Update>> {
        let failed = |e: reqwest::Error| Error::Connect {
            host: "github.com".into(),
            reason: e.without_url().to_string(),
        };
        let r = self.http.get(LATEST).send().await.map_err(failed)?;
        if !r.status().is_success() {
            return Ok(None);
        }
        let raw = crate::service::body(r, 1 << 20).await.unwrap_or_default();
        Ok(read(&String::from_utf8_lossy(&raw), current))
    }

    pub async fn download_update(&self, p: &Package) -> Result<Vec<u8>> {
        if !p.url.starts_with(BASE) {
            return Err(Error::Denied(
                "cette mise à jour ne vient pas du projet".into(),
            ));
        }
        let failed = |e: reqwest::Error| Error::Connect {
            host: "github.com".into(),
            reason: e.without_url().to_string(),
        };
        let mut r = self
            .http
            .get(&p.url)
            .timeout(std::time::Duration::from_secs(600))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(failed)?;
        let mut out = vec![];
        while let Some(chunk) = r.chunk().await.map_err(failed)? {
            out.extend_from_slice(&chunk);
            if out.len() > MAX_APK {
                return Err(Error::invalid("Mise à jour trop volumineuse."));
            }
        }
        let sum: String = Sha256::digest(&out)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if !sum.eq_ignore_ascii_case(&p.sha256) {
            return Err(Error::invalid("Téléchargement abîmé. Réessayez."));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn latest(version: &str, url: &str) -> String {
        format!(
            r#"{{"version":"{version}","notes":"n","platforms":{{}},"android":{{"url":"{url}","sha256":"00"}}}}"#
        )
    }

    #[test]
    fn only_newer_versions_are_offered() {
        let url = format!("{BASE}download/v0.10.0/PocketMail.apk");
        assert!(read(&latest("0.10.0", &url), "0.9.3").is_some());
        for same_or_older in ["0.10.0", "0.10.1", "1.0.0"] {
            assert!(read(&latest("0.10.0", &url), same_or_older).is_none());
        }
        assert!(read(&latest("n'importe quoi", &url), "0.1.0").is_none());
    }

    #[test]
    fn packages_from_elsewhere_are_refused() {
        assert!(read(&latest("9.0.0", "https://pirate.example/a.apk"), "0.1.0").is_none());
        let near = "https://github.com/Zyko0w/pocketmail-pirate/releases/a.apk";
        assert!(read(&latest("9.0.0", near), "0.1.0").is_none());
    }
}
