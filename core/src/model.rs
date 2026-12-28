//! Types partagés entre le cœur, l'interface et le serveur MCP.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::invite::Invite;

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
    /// Texte simple. Avec une signature mise en forme, sa version texte.
    pub signature: String,
    /// Signature mise en forme, images comprises ; vide, `signature` fait foi.
    #[serde(default)]
    pub signature_html: String,
    /// Identifiant d'application propre à ce compte ; vide, celui des réglages.
    #[serde(default)]
    pub client_id: String,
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

/// Étiquette : un mot-clé IMAP, avec le nom et la couleur choisis par l'utilisateur.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub id: String,
    pub name: String,
    pub color: String,
}

/// Modèle de message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub subject: String,
    pub html: String,
}

fn default_tags() -> Vec<Tag> {
    [
        ("$label1", "Important", "#e5484d"),
        ("$label2", "Travail", "#e08a1e"),
        ("$label3", "Personnel", "#1f9d61"),
        ("$label4", "À faire", "#2b8fd0"),
        ("$label5", "Plus tard", "#b04fd1"),
    ]
    .map(|(id, name, color)| Tag {
        id: id.into(),
        name: name.into(),
        color: color.into(),
    })
    .into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub theme: String,
    pub density: String,
    pub layout: String,
    pub threads: bool,
    pub remote_images: bool,
    /// Demande aux autorités S/MIME si un certificat est révoqué. Elles apprennent alors que le
    /// message est lu, et quand.
    pub check_revocation: bool,
    pub trusted_senders: Vec<String>,
    pub mark_read_secs: u32,
    pub undo_send_secs: u32,
    pub notifications: bool,
    /// Téléphone : relève régulière, au lieu de rester connecté pour prévenir dès l'arrivée.
    pub save_battery: bool,
    pub close_to_tray: bool,
    pub google_client_id: String,
    pub microsoft_client_id: String,
    pub mcp: McpSettings,
    pub tags: Vec<Tag>,
    pub templates: Vec<Template>,
    /// Dossiers épinglés en haut de la barre latérale.
    pub favorites: Vec<Source>,
    /// Dossiers surveillés en plus de la boîte de réception.
    pub watched: Vec<Source>,
    /// Réserve locale : durée en jours (0 = rien sur l'appareil) et taille en Mo.
    pub keep_days: u32,
    pub keep_mb: u32,
    /// Retire les paramètres de pistage des liens ouverts.
    pub clean_links: bool,
    /// Cherche une nouvelle version sur GitHub au démarrage.
    pub check_updates: bool,
    pub sidebar_width: u32,
    pub list_width: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            density: "comfortable".into(),
            layout: "columns".into(),
            threads: true,
            remote_images: false,
            check_revocation: false,
            trusted_senders: vec![],
            mark_read_secs: 1,
            undo_send_secs: 10,
            notifications: true,
            save_battery: false,
            close_to_tray: true,
            google_client_id: String::new(),
            microsoft_client_id: String::new(),
            mcp: McpSettings::default(),
            tags: default_tags(),
            templates: vec![],
            favorites: vec![],
            watched: vec![],
            keep_days: 7,
            keep_mb: 200,
            clean_links: true,
            check_updates: true,
            sidebar_width: 240,
            list_width: 400,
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
    /// Confirmation de lecture déjà envoyée, ou refusée.
    #[serde(default)]
    pub receipt_sent: bool,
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
    /// L'expéditeur accepte un désabonnement direct, sans page web (RFC 8058).
    #[serde(default)]
    pub one_click: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageView {
    #[serde(flatten)]
    pub row: Row,
    pub reply_to: Vec<Person>,
    /// Copie cachée : présente seulement dans nos propres brouillons.
    pub bcc: Vec<Person>,
    /// HTML assaini, à afficher uniquement dans une iframe sans script.
    pub html: Option<String>,
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub blocked_images: usize,
    pub unsubscribe: Option<Unsubscribe>,
    /// `fail` si le serveur a constaté un échec DMARC : expéditeur possiblement usurpé.
    pub dmarc: Option<String>,
    /// Adresse habituelle du contact que l'expéditeur semble imiter.
    pub lookalike: Option<String>,
    /// Présent si le message est chiffré ou signé.
    pub security: Option<Seal>,
    pub invite: Option<Invite>,
    /// Adresse qui demande une confirmation de lecture. Rien ne part sans accord.
    pub receipt: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scheme {
    Pgp,
    Smime,
}

/// Protection d'un message sortant. Chiffrer signe toujours aussi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protect {
    #[default]
    None,
    Sign,
    Encrypt,
}

/// Que vaut la signature d'un message reçu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Trust {
    /// Pas de signature.
    None,
    /// Clé contrôlée de vive voix par l'utilisateur.
    Verified,
    /// Même clé que les fois précédentes.
    Known,
    /// Première rencontre.
    New,
    /// Une autre clé que d'habitude.
    Changed,
    /// Clé expirée ou révoquée.
    Expired,
    /// Signé par quelqu'un d'autre que l'expéditeur affiché.
    Mismatch,
    /// Aucune clé pour vérifier.
    Unknown,
    /// Message modifié ou signature fausse.
    Invalid,
    /// Certificat qui n'est pas prévu pour signer du courrier.
    Purpose,
}

/// Que vaut l'autorité qui a délivré un certificat S/MIME.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Authority {
    /// Sans objet (OpenPGP), ou liste du système indisponible.
    #[default]
    Unchecked,
    /// Reconnue par le système.
    Recognized,
    /// Reconnue, mais elle n'a pas dit si le certificat est révoqué.
    Unreachable,
    /// Inconnue du système : n'importe qui peut fabriquer un tel certificat.
    Unknown,
    /// Elle a annulé ce certificat.
    Revoked,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Seal {
    pub scheme: Scheme,
    pub encrypted: bool,
    pub trust: Trust,
    /// Adresses inscrites dans la clé du signataire.
    pub signer: Vec<String>,
    pub fingerprint: String,
    pub issuer: String,
    #[serde(default)]
    pub authority: Authority,
    /// Pourquoi le message n'a pas pu être ouvert.
    pub error: Option<String>,
}

/// Clé publique ou certificat d'un correspondant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactKey {
    pub email: String,
    pub scheme: Scheme,
    pub fingerprint: String,
    pub issuer: String,
    #[serde(default)]
    pub expires: Option<i64>,
    #[serde(default)]
    pub verified: bool,
    /// Clé OpenPGP « armored », ou certificat DER en base64.
    pub data: String,
}

/// Notre propre clé, sans sa partie secrète.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnKey {
    pub email: String,
    pub scheme: Scheme,
    pub fingerprint: String,
    pub issuer: String,
    pub expires: Option<i64>,
}

/// Ce qu'il est possible de faire pour ces destinataires.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Possible {
    pub sign: bool,
    pub encrypt: bool,
    /// Méthode qui servirait à chiffrer. Seul OpenPGP cache aussi l'objet.
    pub scheme: Option<Scheme>,
    /// Destinataires sans clé connue.
    pub missing: Vec<String>,
}

/// Trace d'un déplacement, pour pouvoir l'annuler.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Moved {
    pub account: String,
    pub from: String,
    pub to: String,
    /// Premier UID attribué à l'arrivée.
    pub first: u32,
    pub ids: Vec<String>,
}

/// Ce qui attend une date : un mail à remettre en réception, ou un brouillon à envoyer.
/// Le contenu reste sur le serveur ; seule cette référence est enregistrée.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Later {
    pub id: String,
    pub kind: LaterKind,
    pub account: String,
    pub folder: String,
    pub message_id: String,
    /// Secondes Unix.
    pub at: i64,
    pub title: String,
    #[serde(default)]
    pub replied: Option<MsgRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LaterKind {
    Snooze,
    Send,
}

/// Résultat d'une échéance, à montrer à l'utilisateur.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Due {
    pub item: Later,
    pub row: Option<Row>,
    pub error: Option<String>,
}

/// Volume reçu d'un même expéditeur.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sender {
    pub from: Person,
    pub count: usize,
    pub unread: usize,
    pub size: u64,
    pub last: i64,
    pub is_list: bool,
    /// Message le plus récent, d'où lire le lien de désabonnement.
    pub sample: MsgRef,
    pub messages: Vec<MsgRef>,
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
    /// Cherche aussi dans les messages chiffrés récents, déchiffrés ici le temps de les lire.
    pub sealed: bool,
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
