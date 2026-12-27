//! Fichier de configuration : comptes, réglages, règles. Ne contient aucun secret ni aucun mail.

use std::{
    path::{Path, PathBuf},
    sync::RwLock,
    time::SystemTime,
};

use serde::{Deserialize, Serialize};

use crate::{
    Error, Result,
    model::{Account, ContactKey, Later, Settings},
    rules::Rule,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub accounts: Vec<Account>,
    pub settings: Settings,
    pub rules: Vec<Rule>,
    /// Rappels et envois programmés, propres à cet appareil.
    pub later: Vec<Later>,
    /// Clés publiques et certificats des correspondants.
    pub keys: Vec<ContactKey>,
}

impl Config {
    pub fn order(&mut self, ids: &[String]) {
        let rank = |a: &Account| ids.iter().position(|id| *id == a.id).unwrap_or(ids.len());
        self.accounts.sort_by_key(rank);
    }
}

pub struct ConfigStore {
    path: PathBuf,
    state: RwLock<(Config, Option<SystemTime>)>,
}

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn read(path: &Path) -> Result<Config> {
    match std::fs::read(path) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(|e| {
            Error::invalid(format!(
                "Configuration illisible ({}) : {e}",
                path.display()
            ))
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(e.into()),
    }
}

impl ConfigStore {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        let config = read(&path)?;
        let seen = mtime(&path);
        Ok(Self {
            path,
            state: RwLock::new((config, seen)),
        })
    }

    pub fn get(&self) -> Config {
        self.state
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .0
            .clone()
    }

    /// Relit le fichier s'il a changé. Le processus MCP l'appelle avant chaque outil : une
    /// permission retirée dans l'interface s'applique donc immédiatement.
    pub fn reload(&self) -> Result<()> {
        let now = mtime(&self.path);
        let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
        if now != state.1 {
            *state = (read(&self.path)?, now);
        }
        Ok(())
    }

    /// Modifie puis écrit de façon atomique (fichier temporaire + renommage).
    pub fn update<T>(&self, f: impl FnOnce(&mut Config) -> Result<T>) -> Result<T> {
        let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
        let mut next = state.0.clone();
        let out = f(&mut next)?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("tmp");
        let raw = serde_json::to_vec_pretty(&next).map_err(|e| Error::invalid(e.to_string()))?;
        std::fs::write(&tmp, raw)?;
        std::fs::rename(&tmp, &self.path)?;
        *state = (next, mtime(&self.path));
        Ok(out)
    }

    pub fn account(&self, id: &str) -> Result<Account> {
        let state = self.state.read().unwrap_or_else(|e| e.into_inner());
        state
            .0
            .accounts
            .iter()
            .find(|a| a.id == id)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("compte {id}")))
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests")]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn unlisted_accounts_stay_last_in_their_order() {
        let server = json!({ "host": "mail.fr", "port": 993, "security": "tls" });
        let account = |id: &str| -> Account {
            serde_json::from_value(json!({
                "id": id, "email": "", "username": "", "auth": "password", "imap": server, "smtp": server
            }))
            .unwrap()
        };
        let mut c = Config {
            accounts: ["a", "b", "c", "d"].map(account).to_vec(),
            ..Config::default()
        };
        c.order(&["d".into(), "gone".into(), "b".into()]);
        let ids: Vec<_> = c.accounts.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["d", "b", "a", "c"]);
    }
}
