//! Réserve locale : les derniers mails, chiffrés, pour les relire sans attendre le réseau.
//!
//! Ce n'est pas une copie de la boîte. Trois garde-fous l'empêchent de grossir :
//! - une durée : un mail ni reçu ni relu depuis N jours est effacé ;
//! - une taille : au-delà du plafond, les plus anciens partent d'abord ;
//! - aucun gros message : les pièces jointes lourdes restent sur le serveur.
//!
//! Chaque fichier est chiffré (XChaCha20-Poly1305) par une clé gardée dans le coffre du système.
//! Une erreur de lecture ou d'écriture n'est jamais bloquante : le serveur fait foi.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, RwLock},
    time::{Duration, SystemTime},
};

use base64::{Engine, prelude::BASE64_STANDARD};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::{Result, secrets::SecretStore};

const KEY: &str = "store:key";
const NONCE: usize = 24;
/// Au-delà, un message n'est pas conservé.
const MAX_ITEM: usize = 2 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub days: u32,
    pub bytes: u64,
}

pub struct Store {
    dir: PathBuf,
    key: Zeroizing<[u8; 32]>,
    limits: RwLock<Limits>,
    /// Empreinte du dernier contenu écrit : évite de réécrire une liste inchangée.
    written: Mutex<HashMap<PathBuf, [u8; 32]>>,
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

impl Store {
    pub fn open(dir: PathBuf, secrets: &dyn SecretStore, limits: Limits) -> Result<Self> {
        let known = secrets
            .get(KEY)?
            .and_then(|k| BASE64_STANDARD.decode(k).ok())
            .and_then(|k| <[u8; 32]>::try_from(k).ok());
        let key = match known {
            Some(k) => k,
            None => {
                // Clé perdue : l'ancien contenu est illisible, autant l'effacer.
                let _ = std::fs::remove_dir_all(&dir);
                let mut k = [0u8; 32];
                getrandom::fill(&mut k).map_err(|e| crate::Error::invalid(e.to_string()))?;
                secrets.set(KEY, &BASE64_STANDARD.encode(k))?;
                k
            }
        };
        Ok(Self {
            dir,
            key: Zeroizing::new(key),
            limits: RwLock::new(limits),
            written: Mutex::default(),
        })
    }

    pub fn enabled(&self) -> bool {
        self.limits.read().is_ok_and(|l| l.days > 0 && l.bytes > 0)
    }

    /// Nouveau réglage, appliqué aussitôt.
    pub fn set_limits(&self, limits: Limits) {
        if let Ok(mut l) = self.limits.write() {
            if *l == limits {
                return;
            }
            *l = limits;
        }
        self.tidy();
    }

    /// Nom de fichier dérivé de la clé : il ne révèle ni l'adresse ni le dossier.
    fn path(&self, account: &str, kind: &str, id: &str) -> PathBuf {
        let name = |parts: &[&str]| {
            let mut h = Sha256::new();
            h.update(self.key.as_ref());
            for p in parts {
                h.update((p.len() as u64).to_le_bytes());
                h.update(p.as_bytes());
            }
            hex(&h.finalize()[..16])
        };
        self.dir
            .join(name(&[account]))
            .join(name(&[account, kind, id]))
    }

    pub fn put(&self, account: &str, kind: &str, id: &str, plain: &[u8]) {
        if !self.enabled() || plain.len() > MAX_ITEM {
            return;
        }
        let path = self.path(account, kind, id);
        let digest: [u8; 32] = Sha256::digest(plain).into();
        if let Ok(mut w) = self.written.lock() {
            if w.get(&path) == Some(&digest) {
                return;
            }
            if w.len() > 5_000 {
                w.clear();
            }
            w.insert(path.clone(), digest);
        }
        if self.write(&path, plain).is_none() {
            self.forget_digest(&path);
        }
    }

    fn write(&self, path: &Path, plain: &[u8]) -> Option<()> {
        let name = path.file_name()?.as_encoded_bytes();
        let mut out = vec![0u8; NONCE];
        getrandom::fill(&mut out).ok()?;
        let payload = Payload {
            msg: plain,
            aad: name,
        };
        let sealed = XChaCha20Poly1305::new(self.key.as_ref().into())
            .encrypt(XNonce::from_slice(&out), payload)
            .ok()?;
        out.extend_from_slice(&sealed);
        std::fs::create_dir_all(path.parent()?).ok()?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, out).ok()?;
        std::fs::rename(&tmp, path).ok()
    }

    fn forget_digest(&self, path: &Path) {
        if let Ok(mut w) = self.written.lock() {
            w.remove(path);
        }
    }

    pub fn get(&self, account: &str, kind: &str, id: &str) -> Option<Vec<u8>> {
        if !self.enabled() {
            return None;
        }
        let path = self.path(account, kind, id);
        let data = std::fs::read(&path).ok()?;
        let (nonce, body) = data.split_at_checked(NONCE)?;
        let payload = Payload {
            msg: body,
            aad: path.file_name()?.as_encoded_bytes(),
        };
        let plain = XChaCha20Poly1305::new(self.key.as_ref().into())
            .decrypt(XNonce::from_slice(nonce), payload)
            .ok()?;
        // Relire un mail prolonge sa durée de vie.
        if let Ok(f) = std::fs::File::options().write(true).open(&path) {
            let _ = f.set_modified(SystemTime::now());
        }
        Some(plain)
    }

    pub fn has(&self, account: &str, kind: &str, id: &str) -> bool {
        self.enabled() && self.path(account, kind, id).exists()
    }

    pub fn put_json<T: Serialize>(&self, account: &str, kind: &str, id: &str, v: &T) {
        if let Ok(raw) = serde_json::to_vec(v) {
            self.put(account, kind, id, &raw);
        }
    }

    pub fn get_json<T: DeserializeOwned>(&self, account: &str, kind: &str, id: &str) -> Option<T> {
        serde_json::from_slice(&self.get(account, kind, id)?).ok()
    }

    pub fn remove(&self, account: &str, kind: &str, id: &str) {
        let path = self.path(account, kind, id);
        let _ = std::fs::remove_file(&path);
        self.forget_digest(&path);
    }

    pub fn forget_account(&self, account: &str) {
        if let Some(dir) = self.path(account, "", "").parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
        self.reset_digests();
    }

    fn reset_digests(&self) {
        if let Ok(mut w) = self.written.lock() {
            w.clear();
        }
    }

    pub fn clear(&self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        self.reset_digests();
    }

    fn files(&self) -> Vec<(PathBuf, u64, SystemTime)> {
        let dirs = std::fs::read_dir(&self.dir).into_iter().flatten().flatten();
        dirs.flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
            .filter_map(|f| {
                let m = f.metadata().ok()?;
                Some((f.path(), m.len(), m.modified().ok()?))
            })
            .collect()
    }

    pub fn usage(&self) -> u64 {
        self.files().iter().map(|f| f.1).sum()
    }

    /// Ménage : trop vieux, puis trop gros. Appelé au démarrage puis toutes les heures.
    pub fn tidy(&self) {
        let limits = match self.limits.read() {
            Ok(l) => *l,
            Err(_) => return,
        };
        if limits.days == 0 || limits.bytes == 0 {
            self.clear();
            return;
        }
        let life = Duration::from_secs(u64::from(limits.days) * 86_400);
        let now = SystemTime::now();
        let mut files = self.files();
        // Les plus récents d'abord ; tout ce qui dépasse le plafond part.
        files.sort_unstable_by_key(|f| std::cmp::Reverse(f.2));
        let mut total = 0;
        for (path, size, at) in files {
            total += size;
            let old = now.duration_since(at).is_ok_and(|age| age > life);
            if old || total > limits.bytes {
                let _ = std::fs::remove_file(&path);
                self.forget_digest(&path);
            }
        }
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests")]
mod tests {
    use super::*;
    use crate::secrets::MemoryStore;

    fn store(dir: &Path, days: u32, bytes: u64) -> Store {
        Store::open(
            dir.join("mails"),
            &MemoryStore::default(),
            Limits { days, bytes },
        )
        .unwrap()
    }

    #[test]
    fn content_and_names_are_unreadable_on_disk() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path(), 7, 1 << 20);
        s.put("moi@x.fr", "body", "1", b"rendez-vous secret");
        assert_eq!(
            s.get("moi@x.fr", "body", "1").unwrap(),
            b"rendez-vous secret"
        );
        for (path, ..) in s.files() {
            assert!(!path.to_string_lossy().contains("moi@x.fr"));
            let raw = std::fs::read(path).unwrap();
            assert!(!raw.windows(6).any(|w| w == b"secret"));
        }
    }

    #[test]
    fn oldest_leave_first_when_full() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path(), 7, 2_500);
        for (i, age) in [(1, 300), (2, 200), (3, 100)] {
            let id = i.to_string();
            s.put("a", "body", &id, &[i; 1_000]);
            let f = std::fs::File::options()
                .write(true)
                .open(s.path("a", "body", &id))
                .unwrap();
            f.set_modified(SystemTime::now() - Duration::from_secs(age))
                .unwrap();
        }
        s.tidy();
        assert!(!s.has("a", "body", "1"));
        assert!(s.has("a", "body", "2") && s.has("a", "body", "3"));
        assert!(s.usage() <= 2_500);
    }

    #[test]
    fn expired_items_are_erased_and_reading_renews() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path(), 7, 1 << 20);
        let old = SystemTime::now() - Duration::from_secs(8 * 86_400);
        for id in ["lu", "oublié"] {
            s.put("a", "body", id, b"x");
            let f = std::fs::File::options()
                .write(true)
                .open(s.path("a", "body", id))
                .unwrap();
            f.set_modified(old).unwrap();
        }
        s.get("a", "body", "lu").unwrap();
        s.tidy();
        assert!(s.has("a", "body", "lu") && !s.has("a", "body", "oublié"));
    }

    #[test]
    fn switching_off_erases_everything() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path(), 7, 1 << 20);
        s.put("a", "body", "1", b"x");
        s.set_limits(Limits { days: 0, bytes: 0 });
        assert_eq!(s.usage(), 0);
        s.put("a", "body", "2", b"x");
        assert_eq!(s.usage(), 0);
    }

    #[test]
    fn swapped_or_damaged_files_are_refused() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path(), 7, 1 << 20);
        s.put("a", "body", "1", b"un");
        s.put("a", "body", "2", b"deux");
        std::fs::copy(s.path("a", "body", "1"), s.path("a", "body", "2")).unwrap();
        assert!(s.get("a", "body", "2").is_none());
    }
}
