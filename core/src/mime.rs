//! Décodage des messages : en-têtes de liste et corps complets.

use std::collections::HashMap;

use async_imap::{
    imap_proto::{BodyStructure, MessageSection, SectionPath},
    types::{Fetch, Flag},
};
use base64::{Engine, prelude::BASE64_STANDARD};
use mail_parser::{Address, HeaderValue, Message, MessageParser, MessagePart, MimeHeaders};

use serde::{Deserialize, Serialize};

use crate::{
    invite::{self, Invite},
    model::{Attachment, MessageView, Person, Row, Seal, Source, Unsubscribe},
    sanitize,
};

/// Champs demandés pour une ligne de liste. `PEEK` : consulter ne marque pas comme lu.
pub const ROW_QUERY: &str = "(UID FLAGS RFC822.SIZE INTERNALDATE BODY.PEEK[HEADER.FIELDS (DATE FROM TO CC SUBJECT MESSAGE-ID REFERENCES IN-REPLY-TO CONTENT-TYPE LIST-ID LIST-UNSUBSCRIBE)])";

/// Images intégrées au-delà de cette taille : laissées en pièce jointe.
const MAX_INLINE: usize = 3 << 20;
const MAX_INVITE: usize = 256 << 10;

fn people(a: Option<&Address<'_>>) -> Vec<Person> {
    a.map(|a| {
        a.iter()
            .filter(|x| x.address.is_some() || x.name.is_some())
            .map(|x| Person {
                name: x.name.as_deref().unwrap_or_default().trim().into(),
                email: x.address.as_deref().unwrap_or_default().trim().into(),
            })
            .collect()
    })
    .unwrap_or_default()
}

fn ids(v: &HeaderValue<'_>) -> Vec<String> {
    match v {
        HeaderValue::Text(t) => vec![t.to_string()],
        HeaderValue::TextList(l) => l.iter().map(ToString::to_string).collect(),
        _ => vec![],
    }
}

fn references(m: &Message<'_>) -> Vec<String> {
    let mut refs = ids(m.references());
    for id in ids(m.in_reply_to()) {
        if !refs.contains(&id) {
            refs.push(id);
        }
    }
    refs
}

/// Confirmation de lecture traitée (RFC 3503) : aucun logiciel ne la redemandera.
pub const RECEIPT_SENT: &str = "$MDNSent";

/// Mots-clés posés par d'autres logiciels, sans intérêt pour l'utilisateur.
fn is_noise(tag: &str) -> bool {
    let t = tag.to_ascii_lowercase();
    [
        "$forwarded",
        "forwarded",
        "nonjunk",
        "$notjunk",
        "junk",
        "$junk",
        "$submitted",
        "$notphishing",
        "$phishing",
        "notjunk",
        "receiptchecked",
        "$x-me-annot-2",
    ]
    .contains(&t.as_str())
}

pub fn set_flags<'a>(row: &mut Row, flags: impl Iterator<Item = Flag<'a>>) {
    (row.seen, row.flagged, row.answered, row.draft) = (false, false, false, false);
    row.receipt_sent = false;
    row.tags.clear();
    for f in flags {
        match f {
            Flag::Seen => row.seen = true,
            Flag::Flagged => row.flagged = true,
            Flag::Answered => row.answered = true,
            Flag::Draft => row.draft = true,
            Flag::Custom(t) if t.eq_ignore_ascii_case(RECEIPT_SENT) => row.receipt_sent = true,
            Flag::Custom(t) if !is_noise(&t) => row.tags.push(t.into_owned()),
            _ => {}
        }
    }
}

/// Adresse à qui confirmer la lecture. Une demande pour plusieurs adresses est ignorée : personne
/// d'autre que l'expéditeur n'a à savoir quand un message est lu.
fn receipt(m: &Message<'_>) -> Option<String> {
    let v = m.header_raw("Disposition-Notification-To")?;
    let head = format!("To: {}\r\n\r\n", v.trim());
    let m = MessageParser::default().parse_headers(head.as_bytes())?;
    let mut to = people(m.to());
    let one = to.pop().filter(|_| to.is_empty())?.email;
    one.contains('@').then_some(one)
}

fn fill_headers(row: &mut Row, m: &Message<'_>) {
    row.from = people(m.from()).into_iter().next().unwrap_or_default();
    row.to = people(m.to());
    row.cc = people(m.cc());
    row.subject = m.subject().unwrap_or_default().trim().into();
    row.message_id = m.message_id().unwrap_or_default().into();
    row.references = references(m);
    row.is_list = m.header("List-Unsubscribe").is_some() || m.header("List-Id").is_some();
    if let Some(d) = m.date().filter(|d| d.is_valid()) {
        row.date = d.to_timestamp();
    }
    // Indice sans télécharger la structure ; corrigé à l'ouverture du message.
    row.has_attachments = m.content_type().is_some_and(|c| {
        c.ctype().eq_ignore_ascii_case("multipart")
            && c.subtype().is_some_and(|s| s.eq_ignore_ascii_case("mixed"))
    });
}

fn empty_row(source: &Source, uid: u32) -> Row {
    Row {
        account: source.account.clone(),
        folder: source.folder.clone(),
        uid,
        from: Person::default(),
        to: vec![],
        cc: vec![],
        subject: String::new(),
        date: 0,
        size: 0,
        message_id: String::new(),
        references: vec![],
        has_attachments: false,
        is_list: false,
        seen: false,
        flagged: false,
        answered: false,
        draft: false,
        receipt_sent: false,
        tags: vec![],
    }
}

/// `None` pour un message marqué supprimé, en attente de purge par le serveur.
pub fn row(f: &Fetch, source: &Source) -> Option<Row> {
    if f.flags().any(|x| x == Flag::Deleted) {
        return None;
    }
    let mut row = empty_row(source, f.uid?);
    row.size = f.size.unwrap_or(0);
    // Date d'arrivée par défaut ; l'en-tête Date prime s'il est valide.
    row.date = f.internal_date().map_or(0, |d| d.timestamp());
    if let Some(m) = f.header().and_then(|h| MessageParser::default().parse(h)) {
        let arrived = row.date;
        fill_headers(&mut row, &m);
        // Une date falsifiée dans le futur épinglerait le message en haut de la liste.
        if arrived > 0 && row.date > arrived + 86_400 {
            row.date = arrived;
        }
    }
    set_flags(&mut row, f.flags());
    Some(row)
}

/// Message décodé, tel que conservé dans le cache mémoire.
#[derive(Serialize, Deserialize)]
pub struct Loaded {
    pub row: Row,
    reply_to: Vec<Person>,
    #[serde(default)]
    bcc: Vec<Person>,
    html: Option<String>,
    text: String,
    cids: HashMap<String, String>,
    pub attachments: Vec<Attachment>,
    unsubscribe: Option<Unsubscribe>,
    dmarc: Option<String>,
    #[serde(default)]
    pub security: Option<Seal>,
    #[serde(default)]
    invite: Option<Invite>,
    #[serde(default)]
    receipt: Option<String>,
    /// Présent si le message a été téléchargé en entier.
    #[serde(skip)]
    raw: Option<Vec<u8>>,
}

impl Loaded {
    /// Pour la réserve locale : le message brut s'il est là, sinon sa version décodée.
    pub fn pack(&self) -> Option<Vec<u8>> {
        let (kind, head, body) = match &self.raw {
            Some(raw) => (0u8, serde_json::to_vec(&self.row).ok()?, raw.as_slice()),
            None => (1, serde_json::to_vec(self).ok()?, &[][..]),
        };
        let mut out = vec![kind];
        out.extend(u32::try_from(head.len()).ok()?.to_le_bytes());
        out.extend(head);
        out.extend(body);
        Some(out)
    }

    pub fn unpack(data: &[u8]) -> Option<Self> {
        let (kind, rest) = data.split_first()?;
        let (len, rest) = rest.split_at_checked(4)?;
        let len = u32::from_le_bytes(len.try_into().ok()?) as usize;
        let (head, body) = rest.split_at_checked(len)?;
        match kind {
            0 => full(serde_json::from_slice(head).ok()?, body.to_vec()),
            _ => serde_json::from_slice(head).ok(),
        }
    }

    pub fn raw(&self) -> Option<&[u8]> {
        self.raw.as_deref()
    }

    /// Vrai si le serveur a constaté que l'expéditeur affiché est usurpé.
    pub fn forged(&self) -> bool {
        self.dmarc.as_deref() == Some("fail")
    }

    /// Texte du message, pour les règles.
    pub fn plain(&self) -> String {
        match &self.html {
            Some(h) if self.text.trim().is_empty() => sanitize::to_text(h),
            _ => self.text.clone(),
        }
    }

    pub fn weight(&self) -> usize {
        self.html.as_ref().map_or(0, String::len)
            + self.text.len()
            + self.cids.values().map(String::len).sum::<usize>()
            + self.raw.as_ref().map_or(0, Vec::len)
            + 1024
    }

    pub fn view(&self, allow_remote: bool) -> MessageView {
        let clean = self
            .html
            .as_ref()
            .map(|h| sanitize::for_reading(h, self.cids.clone(), allow_remote));
        let text = match &self.html {
            Some(h) if self.text.trim().is_empty() => sanitize::to_text(h),
            _ => self.text.clone(),
        };
        MessageView {
            row: self.row.clone(),
            reply_to: self.reply_to.clone(),
            blocked_images: clean.as_ref().map_or(0, |c| c.blocked),
            html: clean.map(|c| c.html),
            text,
            attachments: self.attachments.clone(),
            unsubscribe: self.unsubscribe.clone(),
            dmarc: self.dmarc.clone(),
            bcc: self.bcc.clone(),
            lookalike: None,
            security: self.security.clone(),
            invite: self.invite.clone(),
            receipt: self.receipt.clone(),
        }
    }

    /// Octets d'une pièce jointe si le message entier est en mémoire.
    pub fn local_part(&self, part: &str) -> Option<Vec<u8>> {
        let i: usize = part.strip_prefix('p')?.parse().ok()?;
        let m = MessageParser::default().parse(self.raw.as_deref()?)?;
        let part = m.parts.get(i)?;
        Some(match part.message() {
            Some(inner) => inner.raw_message().to_vec(),
            None => part.contents().to_vec(),
        })
    }

    fn new(mut row: Row, headers: &Message<'_>) -> Self {
        fill_headers(&mut row, headers);
        Self {
            row,
            reply_to: people(headers.reply_to()),
            bcc: people(headers.bcc()),
            html: None,
            text: String::new(),
            cids: HashMap::new(),
            attachments: vec![],
            unsubscribe: unsubscribe(headers),
            dmarc: dmarc(headers),
            security: None,
            invite: None,
            receipt: receipt(headers),
            raw: None,
        }
    }

    fn add_body(&mut self, part: &MessagePart<'_>) {
        let Some(t) = part.text_contents() else {
            return;
        };
        if part.is_text_html() {
            self.html.get_or_insert_default().push_str(t);
        } else {
            if !self.text.is_empty() {
                self.text.push('\n');
            }
            self.text.push_str(t);
        }
    }

    fn add_cid(&mut self, cid: &str, mime: &str, data: &[u8]) {
        let uri = format!(
            "data:{};base64,{}",
            mime.to_lowercase(),
            BASE64_STANDARD.encode(data)
        );
        self.cids
            .insert(cid.trim_matches(['<', '>']).to_string(), uri);
    }

    /// Une image citée dans le HTML n'est pas une pièce jointe à présenter.
    fn finish(mut self) -> Self {
        self.row.has_attachments = self.attachments.iter().any(|a| !a.inline);
        self
    }
}

fn mime_of(p: &impl MimeHeadersExt) -> String {
    p.mime()
}

trait MimeHeadersExt {
    fn mime(&self) -> String;
}

impl MimeHeadersExt for MessagePart<'_> {
    fn mime(&self) -> String {
        self.content_type()
            .map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("octet-stream")))
            .unwrap_or_else(|| "application/octet-stream".into())
            .to_lowercase()
    }
}

/// Décode un message complet.
pub fn full(row: Row, raw: Vec<u8>) -> Option<Loaded> {
    let m = MessageParser::default().parse(&raw)?;
    let mut out = Loaded::new(row, &m);
    for p in m.html_bodies().filter(|p| p.is_text_html()) {
        out.add_body(p);
    }
    for p in m.text_bodies().filter(|p| p.is_text() && !p.is_text_html()) {
        out.add_body(p);
    }
    for &i in &m.attachments {
        let Some(p) = m.parts.get(i as usize) else {
            continue;
        };
        let mime = mime_of(p);
        let cid = p
            .content_id()
            .map(|c| c.trim_matches(['<', '>']).to_string());
        let used = cid.as_ref().is_some_and(|c| {
            out.html
                .as_ref()
                .is_some_and(|h| h.contains(&format!("cid:{c}")))
        });
        if let Some(cid) =
            cid.filter(|_| used && mime.starts_with("image/") && p.len() <= MAX_INLINE)
        {
            out.add_cid(&cid, &mime, p.contents());
        }
        let name = p.attachment_name().map(str::to_string).or_else(|| {
            p.message()
                .and_then(|m| m.subject())
                .map(|s| format!("{s}.eml"))
        });
        out.attachments.push(Attachment {
            part: format!("p{i}"),
            name: name.unwrap_or_else(|| format!("piece-jointe-{i}")),
            size: p.len().try_into().unwrap_or(u32::MAX),
            mime,
            inline: used,
        });
    }
    out.invite = m.parts.iter().enumerate().find_map(|(i, p)| {
        let fits = mime_of(p) == "text/calendar" && p.len() <= MAX_INVITE;
        invite::parse(p.text_contents().filter(|_| fits)?, &format!("p{i}"))
    });
    out.raw = Some(raw);
    Some(out.finish())
}

/// Feuille d'un message volumineux.
pub struct Leaf {
    pub path: Vec<u32>,
    pub mime: String,
    pub size: u32,
    pub name: Option<String>,
    pub cid: Option<String>,
    pub body: bool,
}

impl Leaf {
    pub fn section(&self) -> String {
        section(&self.path)
    }
    /// À télécharger pour afficher le message ; le reste ne l'est qu'à la demande.
    pub fn needed(&self) -> bool {
        self.body
            || (self.cid.is_some()
                && self.mime.starts_with("image/")
                && self.size as usize <= MAX_INLINE)
    }
}

pub fn section(path: &[u32]) -> String {
    path.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

/// Feuilles d'un message multipart, ou `None` si le message n'a qu'une partie.
pub fn leaves(bs: &BodyStructure<'_>) -> Option<Vec<Leaf>> {
    let mut out = vec![];
    if !matches!(bs, BodyStructure::Multipart { .. }) {
        return None;
    }
    walk(bs, &mut vec![], &mut out);
    Some(out)
}

fn walk(bs: &BodyStructure<'_>, path: &mut Vec<u32>, out: &mut Vec<Leaf>) {
    if let BodyStructure::Multipart { bodies, .. } = bs {
        for (i, b) in (1u32..).zip(bodies) {
            path.push(i);
            walk(b, path, out);
            path.pop();
        }
        return;
    }
    let (common, other) = match bs {
        BodyStructure::Basic { common, other, .. }
        | BodyStructure::Text { common, other, .. }
        | BodyStructure::Message { common, other, .. } => (common, other),
        BodyStructure::Multipart { .. } => return,
    };
    let param = |params: &async_imap::imap_proto::BodyParams<'_>, key: &str| {
        params
            .as_ref()?
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| decode(v))
    };
    let disposition = common.disposition.as_ref();
    let attached = disposition.is_some_and(|d| d.ty.eq_ignore_ascii_case("attachment"));
    let name = disposition
        .and_then(|d| param(&d.params, "filename"))
        .or_else(|| param(&common.ty.params, "name"));
    let mime = format!("{}/{}", common.ty.ty, common.ty.subtype).to_lowercase();
    out.push(Leaf {
        path: path.clone(),
        body: !attached && name.is_none() && (mime == "text/plain" || mime == "text/html"),
        mime,
        size: other.octets,
        name,
        cid: other
            .id
            .as_ref()
            .map(|c| c.trim_matches(['<', '>']).to_string()),
    });
}

/// Décode un mot encodé (RFC 2047) en réutilisant l'analyseur d'en-têtes.
fn decode(v: &str) -> String {
    if !v.contains("=?") {
        return v.to_string();
    }
    let raw = format!("Subject: {}\r\n\r\n", v.replace(['\r', '\n'], ""));
    MessageParser::default()
        .parse(raw.as_bytes())
        .and_then(|m| m.subject().map(str::to_string))
        .unwrap_or_else(|| v.to_string())
}

fn assemble(mime: &[u8], body: &[u8]) -> Vec<u8> {
    let mut raw = mime.trim_ascii_end().to_vec();
    raw.extend_from_slice(b"\r\n\r\n");
    raw.extend_from_slice(body);
    raw
}

/// Extrait et décode une partie reçue avec sa section `MIME`.
pub fn part(f: &Fetch, path: &[u32]) -> Option<Vec<u8>> {
    let mime = f.section(&SectionPath::Part(
        path.to_vec(),
        Some(MessageSection::Mime),
    ))?;
    let body = f.section(&SectionPath::Part(path.to_vec(), None))?;
    let raw = assemble(mime, body);
    let m = MessageParser::default().parse(&raw)?;
    let p = m.parts.first()?;
    // Un message transféré ou un multipart se livre tel quel.
    Some(match p.message() {
        Some(_) => body.to_vec(),
        None if p.is_multipart() => body.to_vec(),
        None => p.contents().to_vec(),
    })
}

/// Reconstitue un message volumineux à partir des seules parties utiles à l'affichage.
pub fn partial(row: Row, f: &Fetch, leaves: Vec<Leaf>) -> Option<Loaded> {
    let headers = MessageParser::default().parse(f.header()?)?;
    let mut out = Loaded::new(row, &headers);
    for leaf in &leaves {
        if !leaf.body {
            continue;
        }
        let mime = f.section(&SectionPath::Part(
            leaf.path.clone(),
            Some(MessageSection::Mime),
        ))?;
        let body = f.section(&SectionPath::Part(leaf.path.clone(), None))?;
        let raw = assemble(mime, body);
        if let Some(m) = MessageParser::default().parse(&raw)
            && let Some(p) = m.parts.first()
        {
            out.add_body(p);
        }
    }
    for (i, leaf) in leaves.into_iter().enumerate().filter(|(_, l)| !l.body) {
        let used = leaf.cid.as_ref().is_some_and(|c| {
            out.html
                .as_ref()
                .is_some_and(|h| h.contains(&format!("cid:{c}")))
        });
        if used
            && leaf.needed()
            && let (Some(cid), Some(data)) = (&leaf.cid, part(f, &leaf.path))
        {
            out.add_cid(cid, &leaf.mime, &data);
        }
        out.attachments.push(Attachment {
            part: leaf.section(),
            name: leaf
                .name
                .unwrap_or_else(|| format!("piece-jointe-{}", i + 1)),
            // Taille encodée en base64 → taille réelle approchée.
            size: leaf.size / 4 * 3,
            mime: leaf.mime,
            inline: used,
        });
    }
    Some(out.finish())
}

fn unsubscribe(m: &Message<'_>) -> Option<Unsubscribe> {
    let raw = m.header_raw("List-Unsubscribe")?;
    let mut out = Unsubscribe::default();
    for item in raw.split(['<', '>']).map(str::trim) {
        let low = item.to_ascii_lowercase();
        if low.starts_with("https://") && out.url.is_none() {
            out.url = Some(item.into());
        } else if low.starts_with("mailto:") && out.mailto.is_none() {
            out.mailto = Some(item.into());
        }
    }
    out.one_click = out.url.is_some()
        && m.header_raw("List-Unsubscribe-Post")
            .is_some_and(|v| v.to_ascii_lowercase().contains("one-click"));
    (out.url.is_some() || out.mailto.is_some()).then_some(out)
}

/// Verdict DMARC du premier `Authentication-Results`, celui ajouté par notre propre serveur.
/// Les suivants peuvent avoir été écrits par l'expéditeur.
fn dmarc(m: &Message<'_>) -> Option<String> {
    let (_, raw) = m
        .headers_raw()
        .find(|(n, _)| n.eq_ignore_ascii_case("Authentication-Results"))?;
    let low = raw.to_ascii_lowercase();
    let v = low.split("dmarc=").nth(1)?;
    Some(v.chars().take_while(char::is_ascii_alphabetic).collect())
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests")]
mod tests {
    use super::*;

    const RAW: &str = "Authentication-Results: mx; spf=pass; dmarc=fail (p=none)\r\nAuthentication-Results: evil; dmarc=pass\r\nFrom: =?UTF-8?Q?H=C3=A9l=C3=A8ne?= <h@x.fr>\r\nTo: a@b.c\r\nSubject: =?UTF-8?B?w4l0w6k=?=\r\nMessage-ID: <1@x>\r\nReferences: <0@x>\r\nList-Unsubscribe: <mailto:u@x.fr>, <https://x.fr/u>\r\nContent-Type: multipart/mixed; boundary=B\r\n\r\n--B\r\nContent-Type: multipart/related; boundary=C\r\n\r\n--C\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Bonjour</p><img src=\"cid:i1\">\r\n--C\r\nContent-Type: image/png\r\nContent-ID: <i1>\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw0=\r\n--C--\r\n--B\r\nContent-Type: application/pdf; name=\"f.pdf\"\r\nContent-Disposition: attachment; filename=\"f.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\naGVsbG8=\r\n--B--\r\n";

    fn load() -> Loaded {
        let s = Source {
            account: "a".into(),
            folder: "INBOX".into(),
        };
        full(empty_row(&s, 1), RAW.as_bytes().to_vec()).unwrap()
    }

    #[test]
    fn headers_are_decoded() {
        let v = load().view(false);
        assert_eq!(
            (v.row.from.name.as_str(), v.row.subject.as_str()),
            ("Hélène", "Été")
        );
        assert_eq!(v.row.references, ["0@x"]);
        assert_eq!(v.unsubscribe.unwrap().url.unwrap(), "https://x.fr/u");
    }

    #[test]
    fn only_the_first_dmarc_verdict_counts() {
        assert_eq!(load().view(false).dmarc.as_deref(), Some("fail"));
    }

    #[test]
    fn inline_image_is_embedded_and_file_is_listed() {
        let v = load().view(false);
        assert!(v.html.unwrap().contains("data:image/png;base64,"));
        let files: Vec<_> = v.attachments.iter().filter(|a| !a.inline).collect();
        assert_eq!((files.len(), files[0].name.as_str()), (1, "f.pdf"));
    }

    #[test]
    fn attachment_bytes_are_decoded() {
        let l = load();
        let pdf = l.attachments.iter().find(|a| a.name == "f.pdf").unwrap();
        assert_eq!(l.local_part(&pdf.part).unwrap(), b"hello");
    }

    #[test]
    fn invitation_beside_the_text_is_found() {
        let raw = b"From: a@b.fr\r\nContent-Type: multipart/alternative; boundary=B\r\n\r\n--B\r\nContent-Type: text/plain\r\n\r\nBonjour\r\n--B\r\nContent-Type: text/calendar; charset=utf-8; method=REQUEST\r\nContent-Transfer-Encoding: base64\r\n\r\nQkVHSU46VkNBTEVOREFSCkJFR0lOOlZFVkVOVApTVU1NQVJZOlBvaW50CkRUU1RBUlQ6MjAyNjEyMjhUMDkwMDAwWgpFTkQ6VkVWRU5UCkVORDpWQ0FMRU5EQVI=\r\n--B--\r\n";
        let l = full(load().row, raw.to_vec()).unwrap();
        let v = l.view(false);
        let i = v.invite.unwrap();
        assert_eq!(
            (i.title.as_str(), i.start.zone.as_deref()),
            ("Point", Some("UTC"))
        );
        assert!(!v.text.contains("VCALENDAR"), "{}", v.text);
        assert!(
            String::from_utf8(l.local_part(&i.part).unwrap())
                .unwrap()
                .starts_with("BEGIN:VCALENDAR")
        );
    }
}
