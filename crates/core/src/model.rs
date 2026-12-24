//! Types partagés entre le cœur, l'interface et le serveur MCP.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    Tls,
    Starttls,
    /// Sans chiffrement : accepté uniquement vers la machine locale (voir [`crate::tls`]).
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    pub host: String,
    pub port: u16,
    pub security: Security,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthKind {
    Password,
    Google,
    Microsoft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Inbox,
    Flagged,
    Drafts,
    Sent,
    Archive,
    Junk,
    Trash,
    All,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub email: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub color: String,
    pub username: String,
    pub auth: AuthKind,
    pub imap: Server,
    pub smtp: Server,
    #[serde(default)]
    pub signature: String,
    /// Autres adresses utilisables comme expéditeur.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Dossiers spéciaux choisis à la main ; prioritaires sur la détection.
    #[serde(default)]
    pub roles: BTreeMap<String, String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub needs_auth: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpSend {
    /// L'IA ne peut rien rédiger.
    #[default]
    Off,
    /// L'IA dépose des brouillons, l'utilisateur envoie.
    Drafts,
    /// L'IA peut envoyer elle-même.
    Send,
}

/// Permissions du serveur MCP. Tout est fermé par défaut.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct McpSettings {
    pub enabled: bool,
    pub organize: bool,
    pub send: McpSend,
    /// Comptes masqués à l'IA.
    pub hidden_accounts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub theme: String,
    pub density: String,
    pub layout: String,
    pub threads: bool,
    pub remote_images: bool,
    pub trusted_senders: Vec<String>,
    pub mark_read_secs: u32,
    pub undo_send_secs: u32,
    pub notifications: bool,
    pub close_to_tray: bool,
    pub google_client_id: String,
    pub microsoft_client_id: String,
    pub mcp: McpSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            density: "comfortable".into(),
            layout: "columns".into(),
            threads: true,
            remote_images: false,
            trusted_senders: vec![],
            mark_read_secs: 1,
            undo_send_secs: 10,
            notifications: true,
            close_to_tray: true,
            google_client_id: String::new(),
            microsoft_client_id: String::new(),
            mcp: McpSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    /// Nom brut côté serveur (UTF-7 modifié) : c'est l'identifiant.
    pub path: String,
    /// Chemin lisible, découpé par niveau.
    pub segments: Vec<String>,
    pub delimiter: String,
    pub role: Option<Role>,
    pub selectable: bool,
    pub unread: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub name: String,
    pub email: String,
}

/// Ligne de la liste des messages.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub account: String,
    pub folder: String,
    pub uid: u32,
    pub from: Person,
    pub to: Vec<Person>,
    pub cc: Vec<Person>,
    pub subject: String,
    /// Secondes Unix.
    pub date: i64,
    pub size: u32,
    pub message_id: String,
    pub references: Vec<String>,
    pub has_attachments: bool,
    pub is_list: bool,
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub draft: bool,
    /// Mots-clés IMAP (`$label1`…), compatibles avec les étiquettes Thunderbird.
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Source {
    pub account: String,
    pub folder: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub part: String,
    pub name: String,
    pub mime: String,
    pub size: u32,
    pub inline: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Unsubscribe {
    pub url: Option<String>,
    pub mailto: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageView {
    #[serde(flatten)]
    pub row: Row,
    pub reply_to: Vec<Person>,
    /// HTML assaini, à afficher uniquement dans une iframe sans script.
    pub html: Option<String>,
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub blocked_images: usize,
    pub unsubscribe: Option<Unsubscribe>,
    /// `fail` si le serveur a constaté un échec DMARC : expéditeur possiblement usurpé.
    pub dmarc: Option<String>,
}

/// Référence à un message.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MsgRef {
    pub account: String,
    pub folder: String,
    pub uid: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Query {
    pub text: String,
    pub from: String,
    pub to: String,
    pub subject: String,
    pub body: String,
    /// Dates `AAAA-MM-JJ`.
    pub since: String,
    pub before: String,
    pub unread: bool,
    pub flagged: bool,
    pub attachments: bool,
    pub tag: String,
    /// Expression régulière appliquée à l'expéditeur et à l'objet (comme Betterbird).
    pub regex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Page {
    pub rows: Vec<Row>,
    /// Curseur à renvoyer tel quel pour la page suivante ; absent en fin de liste.
    pub next: Option<Vec<Cursor>>,
    /// Comptes injoignables pendant cette requête (les autres sont affichés).
    pub errors: Vec<SourceError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    pub source: Source,
    /// On reprend strictement en dessous de cet UID ; 0 = source épuisée.
    pub before: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceError {
    pub account: String,
    pub code: String,
    pub message: String,
}
