//! Fichiers choisis par l'utilisateur. La page web ne manipule que des identifiants : même
//! compromise, elle ne pourrait pas joindre un fichier de son choix.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

use pocketmail_core::{Error, Result, compose::File, service::new_id};
use serde::Serialize;

/// Limite usuelle des fournisseurs, marge d'encodage comprise.
const MAX_TOTAL: u64 = 25 << 20;

#[derive(Clone)]
enum Content {
    Path(PathBuf),
    Bytes(Vec<u8>),
}

#[derive(Clone)]
struct Entry {
    name: String,
    size: u64,
    content: Content,
}

#[derive(Default)]
pub struct Files(Mutex<HashMap<String, Entry>>);

#[derive(Serialize)]
pub struct Picked {
    pub id: String,
    pub name: String,
    pub size: u64,
}

impl Files {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn insert(&self, entry: Entry) -> Result<Picked> {
        if entry.size > MAX_TOTAL {
            return Err(Error::Invalid(format!("« {} » dépasse 25 Mo.", entry.name)));
        }
        let picked = Picked {
            id: new_id()?,
            name: entry.name.clone(),
            size: entry.size,
        };
        self.lock().insert(picked.id.clone(), entry);
        Ok(picked)
    }

    pub fn add_path(&self, path: PathBuf) -> Result<Picked> {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let size = std::fs::metadata(&path)?.len();
        self.insert(Entry {
            name,
            size,
            content: Content::Path(path),
        })
    }

    pub fn add_bytes(&self, name: String, data: Vec<u8>) -> Result<Picked> {
        self.insert(Entry {
            name,
            size: data.len() as u64,
            content: Content::Bytes(data),
        })
    }

    pub async fn read(&self, ids: &[String]) -> Result<Vec<File>> {
        let entries: Vec<Entry> = {
            let map = self.lock();
            ids.iter()
                .map(|id| {
                    map.get(id)
                        .cloned()
                        .ok_or_else(|| Error::NotFound("pièce jointe".into()))
                })
                .collect::<Result<_>>()?
        };
        if entries.iter().map(|e| e.size).sum::<u64>() > MAX_TOTAL {
            return Err(Error::Invalid(
                "Les pièces jointes dépassent 25 Mo au total.".into(),
            ));
        }
        let mut out = vec![];
        for e in entries {
            let data = match e.content {
                Content::Path(p) => tokio::fs::read(p).await?,
                Content::Bytes(b) => b,
            };
            out.push(File {
                mime: mime(&e.name).into(),
                name: e.name,
                data,
            });
        }
        Ok(out)
    }

    pub fn drop_ids(&self, ids: &[String]) {
        let mut map = self.lock();
        for id in ids {
            map.remove(id);
        }
    }
}

fn mime(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "txt" | "log" | "md" => "text/plain",
        "csv" => "text/csv",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        _ => "application/octet-stream",
    }
}

/// Nom de fichier sûr : le nom d'une pièce jointe est choisi par l'expéditeur.
pub fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        // Caractères de direction qui déguisent « exe.pdf » en « fdp.exe ».
        .filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}'))
        .take(150)
        .collect();
    let cleaned = cleaned.trim_matches(['.', ' ']);
    if cleaned.is_empty() {
        "fichier".into()
    } else {
        cleaned.into()
    }
}

/// Écrit un fichier reçu, marqué « provenant d'Internet » pour que Windows (SmartScreen, mode
/// protégé d'Office) s'en méfie.
pub async fn save_received(path: &Path, data: &[u8]) -> Result<()> {
    tokio::fs::write(path, data).await?;
    if cfg!(windows) {
        let mut zone = path.as_os_str().to_owned();
        zone.push(":Zone.Identifier");
        // Impossible sur une clé FAT : le fichier reste utilisable.
        let _ = tokio::fs::write(zone, "[ZoneTransfer]\r\nZoneId=3\r\n").await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_names_are_neutralised() {
        assert_eq!(safe_name("../../a.exe"), "_.._a.exe");
        assert_eq!(safe_name("facture\u{202e}fdp.exe"), "facturefdp.exe");
        assert_eq!(safe_name("..."), "fichier");
        assert_eq!(safe_name("a.txt:flux"), "a.txt_flux");
    }
}
