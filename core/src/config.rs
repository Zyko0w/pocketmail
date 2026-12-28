//! Fichier de configuration : comptes, réglages, règles. Ne contient aucun secret ni aucun mail.

use std::{
    path::{Path, PathBuf},
    sync::RwLock,
    time::SystemTime,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Error, Result,
    model::{Account, ContactKey, Later, McpSettings, Settings},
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

/// Copie de secours, refaite à chaque ouverture réussie.
fn backup(path: &Path) -> PathBuf {
    path.with_extension("json.bak")
}

/// Écrit sans jamais laisser de fichier à moitié écrit : fichier temporaire mis sur le disque,
/// puis renommé. Une coupure de courant laisse l'ancienne version ou la nouvelle.
fn write(path: &Path, raw: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    // Un nom par processus : l'application et le serveur MCP peuvent écrire en même temps.
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let done = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(raw)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Garde tout ce qui reste lisible, élément par élément. `None` si ce n'est plus du JSON.
fn salvage(raw: &[u8]) -> Option<Config> {
    let Ok(Value::Object(saved)) = serde_json::from_slice(raw) else {
        return None;
    };
    let mut kept = serde_json::to_value(Config::default()).ok()?;
    let mut keep = |path: &[&str], value: Value| {
        let mut next = kept.clone();
        *path.iter().fold(&mut next, |node, key| &mut node[*key]) = value;
        let ok = serde_json::from_value::<Config>(next.clone()).is_ok();
        if ok {
            kept = next;
        }
        ok
    };
    for (key, value) in saved {
        if keep(&[&key], value.clone()) {
            continue;
        }
        match value {
            Value::Array(items) => {
                let mut good = vec![];
                for item in items {
                    good.push(item);
                    if !keep(&[&key], Value::Array(good.clone())) {
                        good.pop();
                    }
                }
            }
            Value::Object(fields) => {
                for (name, value) in fields {
                    keep(&[&key, &name], value);
                }
            }
            _ => {}
        }
    }
    serde_json::from_value(kept).ok()
}

/// Fichier abîmé : mis de côté, puis repris au mieux. L'application doit pouvoir démarrer.
fn rescue(path: &Path) -> Result<Config> {
    let raw = std::fs::read(path)?;
    let _ = std::fs::copy(path, path.with_extension("json.illisible"));
    let saved = || serde_json::from_slice(&std::fs::read(backup(path)).ok()?).ok();
    let mut config: Config = salvage(&raw).or_else(saved).unwrap_or_default();
    // Une permission retirée depuis la copie ne doit pas revenir.
    config.settings.mcp = McpSettings::default();
    Ok(config)
}

impl ConfigStore {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        let seen = mtime(&path);
        let config = match read(&path) {
            Ok(c) => {
                if seen.is_some()
                    && let Ok(raw) = serde_json::to_vec_pretty(&c)
                {
                    // Facultatif : un disque plein ne doit pas empêcher de lire ses mails.
                    let _ = write(&backup(&path), &raw);
                }
                c
            }
            Err(Error::Invalid(_)) => rescue(&path)?,
            Err(e) => return Err(e),
        };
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
        // Modifié entre-temps par l'autre processus (application ou serveur MCP) : partir de sa
        // version, sinon ses changements seraient effacés.
        let now = mtime(&self.path);
        if now.is_some()
            && now != state.1
            && let Ok(fresh) = read(&self.path)
        {
            *state = (fresh, now);
        }
        let mut next = state.0.clone();
        let out = f(&mut next)?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let raw = serde_json::to_vec_pretty(&next).map_err(|e| Error::invalid(e.to_string()))?;
        write(&self.path, &raw)?;
        // Un compte retiré ne doit pas rester dans la copie.
        if next.accounts.len() < state.0.accounts.len() {
            let _ = write(&backup(&self.path), &raw);
        }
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

    fn account(id: &str) -> Account {
        let server = json!({ "host": "mail.fr", "port": 993, "security": "tls" });
        serde_json::from_value(json!({
            "id": id, "email": "", "username": "", "auth": "password", "imap": server, "smtp": server
        }))
        .unwrap()
    }

    fn ids(c: &Config) -> Vec<&str> {
        c.accounts.iter().map(|a| a.id.as_str()).collect()
    }

    fn add(s: &ConfigStore, id: &str) {
        s.update(|c| {
            c.accounts.push(account(id));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_damaged_file_never_prevents_starting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let s = ConfigStore::open(&path).unwrap();
        add(&s, "a");
        s.update(|c| {
            c.settings.mcp.enabled = true;
            Ok(())
        })
        .unwrap();
        // Ouverture réussie : la copie est faite.
        assert!(ConfigStore::open(&path).unwrap().get().settings.mcp.enabled);

        // Coupure de courant : fichier plein de zéros, puis tronqué. La copie prend le relais,
        // sans rouvrir l'accès d'une IA.
        for broken in [&[0u8; 64][..], b"{\"accounts\": [{\"id\""] {
            std::fs::write(&path, broken).unwrap();
            let c = ConfigStore::open(&path).unwrap().get();
            assert_eq!(ids(&c), ["a"]);
            assert!(!c.settings.mcp.enabled);
            assert_eq!(
                std::fs::read(dir.path().join("config.json.illisible")).unwrap(),
                broken
            );
        }

        // Un seul élément abîmé : le reste est gardé.
        let mut v = serde_json::to_value(Config {
            accounts: vec![account("x"), account("y")],
            ..Config::default()
        })
        .unwrap();
        v["accounts"][0]["imap"] = json!(42);
        v["settings"]["keepDays"] = json!("beaucoup");
        std::fs::write(&path, v.to_string()).unwrap();
        assert_eq!(ids(&ConfigStore::open(&path).unwrap().get()), ["y"]);

        // Sans copie non plus : on repart de zéro plutôt que de rester fermé.
        std::fs::remove_file(backup(&path)).unwrap();
        std::fs::write(&path, "").unwrap();
        assert!(ConfigStore::open(&path).unwrap().get().accounts.is_empty());
    }

    #[test]
    fn two_processes_do_not_erase_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let app = ConfigStore::open(&path).unwrap();
        add(&app, "a");
        let mcp = ConfigStore::open(&path).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        add(&mcp, "b");
        add(&app, "c");
        assert_eq!(
            ids(&ConfigStore::open(&path).unwrap().get()),
            ["a", "b", "c"]
        );
        // Compte retiré : absent de la copie aussi, et aucun fichier temporaire laissé.
        app.update(|c| {
            c.accounts.retain(|a| a.id != "a");
            Ok(())
        })
        .unwrap();
        let copy: Config = serde_json::from_slice(&std::fs::read(backup(&path)).unwrap()).unwrap();
        assert_eq!(ids(&copy), ["b", "c"]);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn unlisted_accounts_stay_last_in_their_order() {
        let mut c = Config {
            accounts: ["a", "b", "c", "d"].map(account).to_vec(),
            ..Config::default()
        };
        c.order(&["d".into(), "gone".into(), "b".into()]);
        assert_eq!(ids(&c), ["d", "b", "a", "c"]);
    }
}
