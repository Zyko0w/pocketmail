//! Messages chiffrés et signés. Ce module relie le format des mails (MIME) aux deux familles de
//! chiffrement, [`pgp`] et [`smime`].
//!
//! Règles de prudence :
//! - on n'ouvre que les messages chiffrés **en entier** : un morceau chiffré glissé dans un mail
//!   ordinaire servirait à en faire fuir le contenu (attaques « EFAIL ») ;
//! - le texte déchiffré reste en mémoire ; la réserve locale garde la version chiffrée ;
//! - une signature valable faite par quelqu'un d'autre que l'expéditeur affiché est une alerte.

mod ber;
pub mod issuers;
pub mod pgp;
pub mod smime;

use std::sync::Arc;

use ::pgp::composed::{SignedPublicKey, SignedSecretKey};
use base64::{Engine, prelude::BASE64_STANDARD};
use mail_parser::{MessageParser, MimeHeaders};

use crate::{
    Error, Result,
    model::{Authority, ContactKey, Protect, Scheme, Seal, Trust},
};

/// Taille maximale d'un message déchiffré : au-delà, sans doute une « bombe » de compression.
pub(crate) const MAX_PLAIN: usize = 64 << 20;

#[derive(Debug, Clone)]
pub struct KeyInfo {
    pub scheme: Scheme,
    pub emails: Vec<String>,
    pub fingerprint: String,
    /// Autorité (S/MIME) ou nom inscrit dans la clé (OpenPGP).
    pub issuer: String,
    pub expires: Option<i64>,
    pub revoked: bool,
    pub can_encrypt: bool,
}

/// Résultat brut d'une vérification, avant comparaison avec l'expéditeur.
#[derive(Debug)]
pub enum Verdict {
    Good(KeyInfo),
    Expired(KeyInfo),
    /// Certificat prévu pour autre chose que le courrier.
    Misused(KeyInfo),
    /// Le message a été modifié, ou la signature est fausse.
    Bad,
    NoKey,
}

/// Clés utilisables pour ouvrir un message.
#[derive(Default)]
pub struct Keyring {
    pub pgp: Vec<SignedSecretKey>,
    pub pgp_known: Vec<SignedPublicKey>,
    pub smime: Vec<smime::Identity>,
    /// Autorités reconnues par le système, pour S/MIME.
    pub issuers: Option<Arc<dyn issuers::Issuers>>,
    /// Demander aussi à l'autorité si le certificat est révoqué.
    pub online: bool,
}

pub struct Opened {
    /// Message équivalent, en clair.
    pub raw: Option<Vec<u8>>,
    pub security: Seal,
    /// Clé du correspondant trouvée dans ce message.
    pub found: Option<(KeyInfo, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    PgpEncrypted,
    PgpSigned,
    PgpInline,
    SmimeOpaque,
    SmimeSigned,
}

/// Types de parties qui trahissent un message chiffré ou signé.
pub fn is_marker(mime: &str) -> bool {
    matches!(
        mime,
        "application/pgp-encrypted"
            | "application/pgp-signature"
            | "application/pkcs7-signature"
            | "application/x-pkcs7-signature"
            | "application/pkcs7-mime"
            | "application/x-pkcs7-mime"
    )
}

fn shape(raw: &[u8]) -> Option<Shape> {
    let m = MessageParser::default().parse_headers(raw)?;
    let c = m.content_type()?;
    let sub = c.subtype().unwrap_or_default().to_lowercase();
    let protocol = c.attribute("protocol").unwrap_or_default().to_lowercase();
    match (c.ctype().to_lowercase().as_str(), sub.as_str()) {
        ("multipart", "encrypted") => Some(Shape::PgpEncrypted),
        ("multipart", "signed") if protocol.contains("pgp") => Some(Shape::PgpSigned),
        ("multipart", "signed") if protocol.contains("pkcs7") => Some(Shape::SmimeSigned),
        ("application", "pkcs7-mime" | "x-pkcs7-mime") => Some(Shape::SmimeOpaque),
        ("text", "plain") => {
            let m = MessageParser::default().parse(raw)?;
            let text = m.body_text(0)?;
            text.trim_start()
                .starts_with("-----BEGIN PGP MESSAGE-----")
                .then_some(Shape::PgpInline)
        }
        _ => None,
    }
}

pub fn concerns(raw: &[u8]) -> bool {
    shape(raw).is_some()
}

/// Position de la fin des en-têtes (ligne vide comprise).
fn head_end(raw: &[u8]) -> usize {
    let mut at = 0;
    for line in raw.split_inclusive(|b| *b == b'\n') {
        at += line.len();
        if line == b"\r\n" || line == b"\n" {
            return at;
        }
    }
    raw.len()
}

/// Découpe les en-têtes, chacun avec ses lignes de suite, selon leur nom.
fn split_headers(head: &[u8], mut keep: impl FnMut(&str) -> bool) -> (Vec<u8>, Vec<u8>) {
    let (mut yes, mut no, mut on) = (vec![], vec![], false);
    for line in head.split_inclusive(|b| *b == b'\n') {
        if line == b"\r\n" || line == b"\n" {
            break;
        }
        if !line.starts_with(b" ") && !line.starts_with(b"\t") {
            let name = line.split(|b| *b == b':').next().unwrap_or_default();
            on = keep(&String::from_utf8_lossy(name).trim().to_ascii_lowercase());
        }
        if on { &mut yes } else { &mut no }.extend_from_slice(line);
    }
    (yes, no)
}

/// Remet le contenu ouvert derrière les en-têtes d'origine. Ceux du contenu sont ignorés, sauf
/// la description du format et, s'il était chiffré, l'objet : le reste pourrait mentir.
fn reassemble(outer: &[u8], entity: &[u8], sealed: bool) -> Vec<u8> {
    let end = head_end(entity);
    let mut subject = false;
    let (kept, _) = split_headers(&entity[..end], |n| {
        subject |= sealed && n == "subject";
        n.starts_with("content-") || (sealed && n == "subject")
    });
    let (mut out, _) = split_headers(&outer[..head_end(outer)], |n| {
        !n.starts_with("content-") && !(subject && n == "subject")
    });
    out.extend(kept);
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(&entity[end..]);
    out
}

fn crlf(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 40);
    let mut last = 0;
    for &b in data {
        if b == b'\n' && last != b'\r' {
            out.push(b'\r');
        }
        out.push(b);
        last = b;
    }
    out
}

/// Octets exacts de la première partie d'un `multipart/signed`, et signature décodée.
fn signed_parts(raw: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let m = MessageParser::default().parse(raw)?;
    let mark = format!("--{}", m.content_type()?.attribute("boundary")?);
    let body = &raw[head_end(raw)..];
    let (mut at, mut start, mut end) = (0, None, None);
    for line in body.split_inclusive(|b| *b == b'\n') {
        if line.trim_ascii_end() == mark.as_bytes() {
            match start {
                None => start = Some(at + line.len()),
                Some(_) => {
                    end = Some(at);
                    break;
                }
            }
        }
        at += line.len();
    }
    let part = body.get(start?..end?)?;
    // Le retour à la ligne avant la frontière appartient à la frontière.
    let part = part.strip_suffix(b"\n")?;
    let part = part.strip_suffix(b"\r").unwrap_or(part);
    let sig = m.parts.iter().rev().find(|p| {
        p.content_type().is_some_and(|c| {
            is_marker(&format!("{}/{}", c.ctype(), c.subtype().unwrap_or_default()).to_lowercase())
        })
    })?;
    Some((crlf(part), sig.contents().to_vec()))
}

pub(crate) fn sender(raw: &[u8]) -> String {
    MessageParser::default()
        .parse_headers(raw)
        .and_then(|m| m.from()?.first()?.address.as_deref().map(str::to_lowercase))
        .unwrap_or_default()
}

/// Clé offerte dans l'en-tête `Autocrypt`, comme le font Thunderbird ou K-9.
fn autocrypt(raw: &[u8], from: &str) -> Option<SignedPublicKey> {
    let m = MessageParser::default().parse_headers(raw)?;
    let mut all = m
        .headers_raw()
        .filter(|(n, _)| n.eq_ignore_ascii_case("autocrypt"));
    let (_, v) = all.next()?;
    // Deux en-têtes : la norme demande de les ignorer.
    if all.next().is_some() {
        return None;
    }
    let field = |name: &str| {
        v.split(';').find_map(|p| {
            let (k, v) = p.split_once('=')?;
            k.trim()
                .eq_ignore_ascii_case(name)
                .then(|| v.split_whitespace().collect::<String>())
        })
    };
    if !field("addr")?.eq_ignore_ascii_case(from) {
        return None;
    }
    pgp::public(&BASE64_STANDARD.decode(field("keydata")?).ok()?).ok()
}

pub fn contact(info: &KeyInfo, email: &str, data: String) -> ContactKey {
    ContactKey {
        email: email.to_lowercase(),
        scheme: info.scheme,
        fingerprint: info.fingerprint.clone(),
        issuer: info.issuer.clone(),
        expires: info.expires,
        verified: false,
        data,
    }
}

/// Compare la signature à l'expéditeur affiché et à la clé déjà connue pour lui.
fn judge(
    v: &Verdict,
    from: &str,
    known: &[ContactKey],
    own: &[String],
) -> (Trust, Option<KeyInfo>) {
    let (info, late) = match v {
        Verdict::Good(i) => (i, false),
        Verdict::Expired(i) => (i, true),
        Verdict::Misused(i) => (i, false),
        Verdict::Bad => return (Trust::Invalid, None),
        Verdict::NoKey => return (Trust::Unknown, None),
    };
    let some = Some(info.clone());
    if !info.emails.iter().any(|e| e == from) {
        return (Trust::Mismatch, some);
    }
    if late {
        return (Trust::Expired, some);
    }
    if matches!(v, Verdict::Misused(_)) {
        return (Trust::Purpose, some);
    }
    if own.contains(&info.fingerprint) {
        return (Trust::Known, some);
    }
    let same: Vec<&ContactKey> = known
        .iter()
        .filter(|k| k.scheme == info.scheme && k.email == from)
        .collect();
    let trust = match same.iter().find(|k| k.fingerprint == info.fingerprint) {
        Some(k) if k.verified => Trust::Verified,
        Some(_) => Trust::Known,
        None if same.is_empty() => Trust::New,
        None => Trust::Changed,
    };
    (trust, some)
}

/// Ouvre un message chiffré et vérifie sa signature. `None` : message ordinaire.
pub fn open(raw: &[u8], ring: &Keyring, known: &[ContactKey], own: &[String]) -> Option<Opened> {
    let mut form = shape(raw)?;
    let from = sender(raw);
    let offered = autocrypt(raw, &from);
    let mut keys: Vec<SignedPublicKey> = ring.pgp_known.clone();
    keys.extend(ring.pgp.iter().map(SignedSecretKey::to_public_key));
    keys.extend(offered.clone());

    let mut security = Seal {
        scheme: match form {
            Shape::SmimeOpaque | Shape::SmimeSigned => Scheme::Smime,
            _ => Scheme::Pgp,
        },
        encrypted: false,
        trust: Trust::None,
        signer: vec![],
        fingerprint: String::new(),
        issuer: String::new(),
        authority: Authority::Unchecked,
        error: None,
    };
    let mut current = raw.to_vec();
    let mut verdict = None;
    let mut cert = None;
    // Chiffré, puis signé à l'intérieur : deux couches au plus, une troisième par tolérance.
    for _ in 0..3 {
        match peel(form, &current, ring, &keys) {
            Ok(layer) => {
                security.encrypted |= layer.sealed;
                verdict = layer.verdict.or(verdict);
                cert = layer.cert.or(cert);
                current = reassemble(raw, &layer.entity, layer.sealed);
            }
            Err(e) => {
                security.encrypted |= matches!(
                    form,
                    Shape::PgpEncrypted | Shape::PgpInline | Shape::SmimeOpaque
                );
                security.error = Some(e.to_string());
                return Some(Opened {
                    raw: None,
                    security,
                    found: None,
                });
            }
        }
        match shape(&current) {
            Some(next) if verdict.is_none() => form = next,
            _ => break,
        }
    }
    let mut found = None;
    if let Some(v) = &verdict {
        let (trust, info) = judge(v, &from, known, own);
        security.trust = trust;
        if let Some(i) = info {
            security.signer = i.emails.clone();
            security.fingerprint = i.fingerprint.clone();
            security.issuer = i.issuer.clone();
            if let (Some(c), Some(issuers), Verdict::Good(_)) = (&cert, &ring.issuers, v) {
                // Notre propre certificat : rien à demander à l'autorité.
                let online = ring.online && !own.contains(&i.fingerprint);
                security.authority = issuers.check(&c.der, &c.others, online);
            }
            if security.authority == Authority::Revoked && trust != Trust::Mismatch {
                security.trust = Trust::Expired;
            } else if let Some(c) = cert.filter(|_| matches!(trust, Trust::New | Trust::Changed)) {
                found = Some((i, BASE64_STANDARD.encode(c.der)));
            }
        }
    }
    if found.is_none() {
        found = offer(offered);
    }
    Some(Opened {
        raw: Some(current),
        security,
        found,
    })
}

fn offer(key: Option<SignedPublicKey>) -> Option<(KeyInfo, String)> {
    let key = key?;
    Some((pgp::info(&key), pgp::public_text(&key).ok()?))
}

/// Clé proposée par un message ordinaire.
pub fn offered(raw: &[u8]) -> Option<(KeyInfo, String)> {
    offer(autocrypt(raw, &sender(raw)))
}

struct Layer {
    entity: Vec<u8>,
    sealed: bool,
    verdict: Option<Verdict>,
    cert: Option<smime::Signer>,
}

fn peel(form: Shape, raw: &[u8], ring: &Keyring, keys: &[SignedPublicKey]) -> Result<Layer> {
    let broken = || Error::invalid("Message chiffré ou signé illisible.");
    let layer = |entity, sealed, verdict| Layer {
        entity,
        sealed,
        verdict,
        cert: None,
    };
    let m = MessageParser::default().parse(raw).ok_or_else(broken)?;
    match form {
        Shape::PgpEncrypted => {
            let part = m
                .parts
                .iter()
                .find(|p| {
                    p.contents()
                        .trim_ascii_start()
                        .starts_with(b"-----BEGIN PGP MESSAGE-----")
                })
                .ok_or_else(broken)?;
            let (plain, v) = pgp::decrypt(part.contents(), &ring.pgp, keys)?;
            Ok(layer(plain, true, v))
        }
        Shape::PgpInline => {
            let text = m.body_text(0).ok_or_else(broken)?;
            let (plain, v) = pgp::decrypt(text.trim().as_bytes(), &ring.pgp, keys)?;
            let mut entity = b"Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n".to_vec();
            entity.extend(plain);
            Ok(layer(entity, true, v))
        }
        Shape::PgpSigned => {
            let (data, sig) = signed_parts(raw).ok_or_else(broken)?;
            let v = pgp::verify(&data, &sig, keys);
            Ok(layer(data, false, Some(v)))
        }
        Shape::SmimeSigned => {
            let (data, sig) = signed_parts(raw).ok_or_else(broken)?;
            let (v, cert, _) = smime::verify(&sig, Some(&data))?;
            Ok(Layer {
                cert,
                ..layer(data, false, Some(v))
            })
        }
        Shape::SmimeOpaque => {
            let der = m.parts.first().ok_or_else(broken)?.contents();
            if smime::is_signed(der) {
                let (v, cert, inner) = smime::verify(der, None)?;
                return Ok(Layer {
                    cert,
                    ..layer(inner, false, Some(v))
                });
            }
            Ok(layer(smime::decrypt(der, &ring.smime)?, true, None))
        }
    }
}

/// De quoi protéger un message sortant.
pub enum Lock<'a> {
    Pgp {
        me: &'a SignedSecretKey,
        to: Vec<SignedPublicKey>,
    },
    Smime {
        me: &'a smime::Identity,
        to: Vec<Vec<u8>>,
    },
}

fn base64_lines(data: &[u8]) -> String {
    let text = BASE64_STANDARD.encode(data);
    let mut out = String::with_capacity(text.len() + text.len() / 38);
    let mut rest = text.as_str();
    while !rest.is_empty() {
        let (line, next) = rest.split_at(rest.len().min(76));
        out.push_str(line);
        out.push_str("\r\n");
        rest = next;
    }
    out
}

/// Annonce que l'objet du message se trouve dans la partie chiffrée, comme le font Thunderbird et
/// Enigmail : sans ce paramètre, ils garderaient l'objet de remplacement.
fn announce(content: &[u8]) -> Vec<u8> {
    let (kind, rest) = split_headers(content, |n| n == "content-type");
    let mut out = kind.trim_ascii_end().to_vec();
    out.extend_from_slice(b";\r\n protected-headers=\"v1\"\r\n");
    out.extend(rest);
    out
}

/// Signe, ou signe et chiffre, un message déjà construit. Les en-têtes d'adresse restent
/// lisibles : les serveurs en ont besoin. L'objet, lui, est chiffré avec OpenPGP ; avec S/MIME il
/// reste lisible, car Outlook et Apple Mail ne montreraient que l'objet de remplacement.
pub fn protect(raw: &[u8], how: Protect, lock: &Lock<'_>, nonce: &str) -> Result<Vec<u8>> {
    let end = head_end(raw);
    let (mut entity, mut outer) = split_headers(&raw[..end], |n| n.starts_with("content-"));
    if matches!((how, lock), (Protect::Encrypt, Lock::Pgp { .. })) {
        let (subject, rest) = split_headers(&outer, |n| n == "subject");
        if !subject.is_empty() {
            entity = announce(&entity);
            entity.extend(subject);
            outer = rest;
            outer.extend_from_slice(b"Subject: ...\r\n");
        }
    }
    entity.extend_from_slice(b"\r\n");
    entity.extend_from_slice(&raw[end..]);
    let entity = crlf(&entity);
    let mark = format!("pm-{nonce}");
    let mut out = outer;
    let signed = |micalg: &str, kind: &str, sig: String| -> Vec<u8> {
        let mut b = format!(
            "Content-Type: multipart/signed; micalg={micalg};\r\n protocol=\"{kind}\"; boundary=\"{mark}\"\r\n\r\n--{mark}\r\n"
        )
        .into_bytes();
        b.extend_from_slice(&entity);
        b.extend(format!("\r\n--{mark}\r\n{sig}\r\n--{mark}--\r\n").into_bytes());
        b
    };
    match (how, lock) {
        (Protect::None, _) => return Ok(raw.to_vec()),
        (Protect::Sign, Lock::Pgp { me, .. }) => {
            let sig = pgp::sign(&entity, me)?
                .replace("\r\n", "\n")
                .replace('\n', "\r\n");
            out.extend(signed(
                "pgp-sha256",
                "application/pgp-signature",
                format!(
                    "Content-Type: application/pgp-signature; name=\"signature.asc\"\r\n\r\n{sig}"
                ),
            ));
        }
        (Protect::Encrypt, Lock::Pgp { me, to }) => {
            let text = pgp::encrypt(&entity, to, me)?
                .replace("\r\n", "\n")
                .replace('\n', "\r\n");
            out.extend(
                format!(
                    "Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\";\r\n boundary=\"{mark}\"\r\n\r\n\
                     --{mark}\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\r\n\
                     --{mark}\r\nContent-Type: application/octet-stream; name=\"encrypted.asc\"\r\n\r\n{text}\r\n--{mark}--\r\n"
                )
                .into_bytes(),
            );
        }
        (_, Lock::Smime { me, to }) => {
            let sig = format!(
                "Content-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\nContent-Transfer-Encoding: base64\r\n\
                 Content-Disposition: attachment; filename=\"smime.p7s\"\r\n\r\n{}",
                base64_lines(&smime::sign(&entity, me)?)
            );
            let whole = signed(me.micalg()?, "application/pkcs7-signature", sig);
            if how == Protect::Sign {
                out.extend(whole);
            } else {
                out.extend_from_slice(
                    b"Content-Type: application/pkcs7-mime; smime-type=enveloped-data; name=\"smime.p7m\"\r\n\
                      Content-Transfer-Encoding: base64\r\n\
                      Content-Disposition: attachment; filename=\"smime.p7m\"\r\n\r\n",
                );
                out.extend(base64_lines(&smime::encrypt(&whole, to)?).into_bytes());
            }
        }
    }
    Ok(out)
}

/// En-tête `Autocrypt` : offre notre clé publique au destinataire, sans pièce jointe.
pub fn autocrypt_header(email: &str, key: &SignedPublicKey) -> Option<Vec<u8>> {
    let data = BASE64_STANDARD.encode(pgp::public_bytes(key).ok()?);
    // Au-delà de 10 Ko, la norme demande de l'ignorer.
    if data.len() > 10_000 {
        return None;
    }
    let mut out = format!("Autocrypt: addr={email}; keydata=\r\n").into_bytes();
    for line in data.as_bytes().chunks(76) {
        out.push(b' ');
        out.extend_from_slice(line);
        out.extend_from_slice(b"\r\n");
    }
    Some(out)
}
