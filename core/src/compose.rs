//! Rédaction et envoi.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine, prelude::BASE64_STANDARD};
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Tokio1Executor,
    address::{Address, Envelope},
    transport::smtp::{
        authentication::{Credentials, Mechanism},
        client::{Tls, TlsParameters},
        extension::ClientId,
    },
};
use mail_builder::{MessageBuilder, headers::address::Address as Addr, mime::MimePart};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::{
    Error, Result,
    imap::Credential,
    model::{Account, MsgRef, Person, Protect, Security},
    provider, sanitize, tls,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Draft {
    pub account: String,
    /// Adresse d'expédition : celle du compte ou l'un de ses alias.
    pub from: String,
    pub to: Vec<Person>,
    pub cc: Vec<Person>,
    pub bcc: Vec<Person>,
    pub subject: String,
    pub html: String,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    /// Pièces jointes reprises d'un autre message (transfert, brouillon).
    pub forwarded: Vec<Forwarded>,
    /// Message auquel on répond : marqué « répondu » après l'envoi.
    pub replied: Option<MsgRef>,
    /// Brouillon enregistré à remplacer.
    pub draft: Option<MsgRef>,
    /// Signer, ou signer et chiffrer.
    pub protect: Protect,
    /// Demander une confirmation de lecture.
    pub receipt: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Forwarded {
    pub message: MsgRef,
    pub part: String,
    pub name: String,
    pub mime: String,
}

pub struct File {
    pub name: String,
    pub mime: String,
    pub data: Vec<u8>,
}

fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

fn address(p: &Person) -> Result<Address> {
    p.email
        .trim()
        .parse()
        .map_err(|_| Error::invalid(format!("Adresse invalide : « {} ».", clean(&p.email))))
}

fn list(people: &[Person]) -> Result<Addr<'static>> {
    let mut out = vec![];
    for p in people {
        let email = address(p)?.to_string();
        let name = clean(&p.name);
        out.push(if name.is_empty() {
            Addr::from(email)
        } else {
            Addr::from((name, email))
        });
    }
    Ok(Addr::new_list(out))
}

pub struct Built {
    pub raw: Vec<u8>,
    pub envelope: Option<Envelope>,
}

impl Built {
    /// Remplace l'expéditeur vide d'une confirmation par le nôtre.
    pub fn name_sender(&mut self, from: &str) -> Result<()> {
        let from: Address = from
            .parse()
            .map_err(|_| Error::invalid("Adresse d'expédition invalide."))?;
        if let Some(e) = &self.envelope {
            self.envelope = Some(
                Envelope::new(Some(from), e.to().to_vec())
                    .map_err(|e| Error::invalid(e.to_string()))?,
            );
        }
        Ok(())
    }
}

/// Construit le message. `sending` exige un destinataire et omet la copie cachée des en-têtes.
pub fn build(account: &Account, d: &Draft, files: Vec<File>, sending: bool) -> Result<Built> {
    let from = if d.from.is_empty() {
        &account.email
    } else {
        &d.from
    };
    let known = from.eq_ignore_ascii_case(&account.email)
        || account.aliases.iter().any(|a| a.eq_ignore_ascii_case(from));
    if !known {
        return Err(Error::invalid(
            "Cette adresse d'expédition n'appartient pas au compte.",
        ));
    }
    let sender: Address = address(&Person {
        name: String::new(),
        email: from.clone(),
    })?;
    let rcpt = d.to.iter().chain(&d.cc).chain(&d.bcc);
    let envelope = if sending {
        let to = rcpt.map(address).collect::<Result<Vec<_>>>()?;
        if to.is_empty() {
            return Err(Error::invalid("Ajoutez au moins un destinataire."));
        }
        Some(Envelope::new(Some(sender.clone()), to).map_err(|e| Error::invalid(e.to_string()))?)
    } else {
        None
    };
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|e| Error::invalid(e.to_string()))?;
    let nonce: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let html = sanitize::for_compose(&d.html);
    let text = sanitize::to_text(&html);
    let (html, images) = embed_images(&html, &nonce);
    let mut m = MessageBuilder::new()
        // Défini ici : par défaut, la bibliothèque y mettrait le nom de l'ordinateur.
        .message_id(format!("{nonce}@{}", provider::domain_of(from)?))
        .date(i64::try_from(now).unwrap_or(0))
        .from((clean(&account.name), sender.to_string()))
        .subject(clean(&d.subject))
        .body(body(text, html, images, files));
    if !d.to.is_empty() {
        m = m.to(list(&d.to)?);
    }
    if !d.cc.is_empty() {
        m = m.cc(list(&d.cc)?);
    }
    if !sending && !d.bcc.is_empty() {
        m = m.bcc(list(&d.bcc)?);
    }
    if d.receipt {
        m = m.header(
            "Disposition-Notification-To",
            Addr::from(sender.to_string()),
        );
    }
    let id = |s: &String| clean(s).replace(['<', '>', ' '], "");
    if let Some(r) = &d.in_reply_to {
        m = m.in_reply_to(id(r));
    }
    if !d.references.is_empty() {
        m = m.references(d.references.iter().map(id).collect::<Vec<_>>());
    }
    Ok(Built {
        raw: m.write_to_vec()?,
        envelope,
    })
}

/// Confirmation de lecture (RFC 8098), envoyée après accord. Elle ne dit rien d'autre que « lu ».
pub fn receipt(account: &Account, from: &str, to: &str, read: &crate::model::Row) -> Result<Built> {
    let parse = |e: &str| {
        address(&Person {
            name: String::new(),
            email: e.into(),
        })
    };
    let (from, to) = (parse(from)?, parse(to)?);
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|e| Error::invalid(e.to_string()))?;
    let nonce: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
    let id: String = clean(&read.message_id)
        .chars()
        .filter(|c| c.is_ascii_graphic() && !matches!(c, '<' | '>'))
        .collect();
    let subject = clean(&read.subject);
    let text = format!(
        "Votre message « {subject} » a été affiché.\r\n\r\nCela ne garantit pas qu'il a été lu ou compris.\r\n"
    );
    let original = if id.is_empty() {
        String::new()
    } else {
        format!("Original-Message-ID: <{id}>\r\n")
    };
    let facts = format!(
        "Final-Recipient: rfc822;{from}\r\n{original}Disposition: manual-action/MDN-sent-manually; displayed\r\n"
    );
    let mut m = MessageBuilder::new()
        .message_id(format!("{nonce}@{}", provider::domain_of(from.as_ref())?))
        .from((clean(&account.name), from.to_string()))
        .to(to.to_string())
        .subject(format!("Lu : {subject}"))
        .body(MimePart::new(
            mail_builder::headers::content_type::ContentType::new("multipart/report")
                .attribute("report-type", "disposition-notification"),
            vec![
                MimePart::new("text/plain; charset=utf-8", text),
                MimePart::new("message/disposition-notification", facts),
            ],
        ));
    if !id.is_empty() {
        m = m.in_reply_to(id);
    }
    Ok(Built {
        raw: m.write_to_vec()?,
        // Sans expéditeur d'enveloppe : une erreur de livraison ne doit pas créer de boucle.
        envelope: Some(Envelope::new(None, vec![to]).map_err(|e| Error::invalid(e.to_string()))?),
    })
}

type Image = (String, String, Vec<u8>);

/// Sort les images du HTML : beaucoup de messageries, dont Gmail, n'affichent pas celles écrites
/// directement dans le texte (`data:`). Elles deviennent des parties jointes, citées par `cid:`.
fn embed_images(html: &str, nonce: &str) -> (String, Vec<Image>) {
    let Ok(re) = Regex::new(r#"src="data:(image/[a-z]+);base64,([^"]*)""#) else {
        return (html.into(), vec![]);
    };
    let mut images: Vec<Image> = vec![];
    let out = re.replace_all(html, |c: &regex::Captures<'_>| {
        let raw: String = c[2].split_whitespace().collect();
        let Ok(data) = BASE64_STANDARD.decode(raw) else {
            return c[0].to_string();
        };
        let cid = format!("image{}.{nonce}@pocketmail", images.len() + 1);
        images.push((cid.clone(), c[1].to_string(), data));
        format!(r#"src="cid:{cid}""#)
    });
    (out.into_owned(), images)
}

fn body(text: String, html: String, images: Vec<Image>, files: Vec<File>) -> MimePart<'static> {
    let mut part = MimePart::new(
        "multipart/alternative",
        vec![
            MimePart::new("text/plain; charset=utf-8", text),
            MimePart::new("text/html; charset=utf-8", html),
        ],
    );
    if !images.is_empty() {
        let mut all = vec![part];
        for (i, (cid, mime, data)) in images.into_iter().enumerate() {
            let ext = mime.rsplit('/').next().unwrap_or("png").to_string();
            let mut image = MimePart::new(mime, data).inline().cid(cid);
            // Un nom évite « pièce jointe sans titre » dans certains logiciels.
            for (name, value) in &mut image.headers {
                if name == "Content-Disposition" {
                    *value = mail_builder::headers::content_type::ContentType::new("inline")
                        .attribute("filename", format!("image{}.{ext}", i + 1))
                        .into();
                }
            }
            all.push(image);
        }
        part = MimePart::new("multipart/related", all);
    }
    if files.is_empty() {
        return part;
    }
    let mut all = vec![part];
    all.extend(
        files
            .into_iter()
            .map(|f| MimePart::new(clean(&f.mime), f.data).attachment(clean(&f.name))),
    );
    MimePart::new("multipart/mixed", all)
}

/// Prépare l'envoi d'un brouillon relu sur le serveur : destinataires tirés des en-têtes, copie
/// cachée retirée, date du jour.
pub fn from_stored(account: &Account, raw: &[u8], now: i64) -> Result<Built> {
    let m = mail_parser::MessageParser::default()
        .parse_headers(raw)
        .ok_or_else(|| Error::invalid("Brouillon illisible."))?;
    let emails = |a: Option<&mail_parser::Address<'_>>| -> Vec<String> {
        a.map(|a| {
            a.iter()
                .filter_map(|x| x.address.as_deref().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
    };
    let parse = |e: &String| {
        address(&Person {
            name: String::new(),
            email: e.clone(),
        })
    };
    let from = emails(m.from())
        .into_iter()
        .next()
        .unwrap_or_else(|| account.email.clone());
    let to = [m.to(), m.cc(), m.bcc()]
        .into_iter()
        .flat_map(emails)
        .map(|e| parse(&e))
        .collect::<Result<Vec<_>>>()?;
    if to.is_empty() {
        return Err(Error::invalid("Ce message n'a pas de destinataire."));
    }
    let envelope =
        Envelope::new(Some(parse(&from)?), to).map_err(|e| Error::invalid(e.to_string()))?;
    let date = mail_parser::DateTime::from_timestamp(now).to_rfc822();
    let mut out = format!("Date: {date}\r\n").into_bytes();
    let (mut headers, mut skip) = (true, false);
    for line in raw.split_inclusive(|b| *b == b'\n') {
        if headers {
            if line == b"\r\n" || line == b"\n" {
                headers = false;
            } else {
                // Une ligne qui commence par un blanc prolonge l'en-tête précédent.
                if !line.starts_with(b" ") && !line.starts_with(b"\t") {
                    let name = line.split(|b| *b == b':').next().unwrap_or_default();
                    skip = name.eq_ignore_ascii_case(b"bcc") || name.eq_ignore_ascii_case(b"date");
                }
                if skip {
                    continue;
                }
            }
        }
        out.extend_from_slice(line);
    }
    Ok(Built {
        raw: out,
        envelope: Some(envelope),
    })
}

pub async fn transport(
    account: &Account,
    cred: &Credential,
) -> Result<AsyncSmtpTransport<Tokio1Executor>> {
    let s = &account.smtp;
    tls::check(s)?;
    let smtp = |e: lettre::transport::smtp::Error| Error::Smtp(e.to_string());
    let params = TlsParameters::builder(s.host.clone())
        .dangerous_accept_invalid_certs(tls::is_loopback(&s.host))
        .build_rustls()
        .map_err(smtp)?;
    let tls = match s.security {
        Security::Tls => Tls::Wrapper(params),
        Security::Starttls => Tls::Required(params),
        Security::None => Tls::None,
    };
    let (secret, mechanisms) = match cred {
        Credential::Password(p) => (p, vec![Mechanism::Plain, Mechanism::Login]),
        Credential::Bearer(t) => (t, vec![Mechanism::Xoauth2]),
    };
    Ok(
        AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&s.host)
            .port(s.port)
            .tls(tls)
            .timeout(Some(Duration::from_secs(60)))
            // Évite de divulguer le nom de l'ordinateur au serveur.
            .hello_name(ClientId::Domain("localhost".into()))
            .credentials(Credentials::new(account.username.clone(), secret.clone()))
            .authentication(mechanisms)
            .build(),
    )
}

pub async fn send(account: &Account, cred: &Credential, built: &Built) -> Result<()> {
    let envelope = built
        .envelope
        .as_ref()
        .ok_or_else(|| Error::invalid("Destinataire manquant."))?;
    transport(account, cred)
        .await?
        .send_raw(envelope, &built.raw)
        .await
        .map_err(|e| {
            if e.is_permanent() || e.is_transient() || e.is_client() {
                Error::Smtp(e.to_string())
            } else {
                Error::Connect {
                    host: account.smtp.host.clone(),
                    reason: e.to_string(),
                }
            }
        })?;
    Ok(())
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests")]
mod tests {
    use super::*;

    fn account() -> Account {
        serde_json::from_value(serde_json::json!({
            "id":"a","email":"moi@x.fr","name":"Moi","username":"moi@x.fr","auth":"password",
            "imap":{"host":"h","port":993,"security":"tls"},"smtp":{"host":"h","port":465,"security":"tls"}
        }))
        .unwrap()
    }

    fn to(email: &str) -> Vec<Person> {
        vec![Person {
            name: "É\r\nBcc: evil@x.y".into(),
            email: email.into(),
        }]
    }

    #[test]
    fn bcc_is_delivered_but_never_written() {
        let d = Draft {
            to: to("a@b.fr"),
            bcc: to("secret@b.fr"),
            ..Default::default()
        };
        let b = build(&account(), &d, vec![], true).unwrap();
        assert_eq!(b.envelope.unwrap().to().len(), 2);
        assert!(!String::from_utf8(b.raw).unwrap().contains("secret@b.fr"));
    }

    #[test]
    fn newlines_cannot_inject_headers() {
        let d = Draft {
            to: to("a@b.fr"),
            subject: "x\r\nBcc: evil@x.y".into(),
            ..Default::default()
        };
        let raw = String::from_utf8(build(&account(), &d, vec![], true).unwrap().raw).unwrap();
        assert!(!raw.lines().any(|l| l.starts_with("Bcc:")));
    }

    #[test]
    fn pasted_images_travel_as_parts() {
        let d = Draft {
            to: to("a@b.fr"),
            html: r#"<p>avant</p><img src="data:image/png;base64,iVBORw0="><p>après</p>"#.into(),
            ..Default::default()
        };
        let file = File {
            name: "a.txt".into(),
            mime: "text/plain".into(),
            data: b"abc".to_vec(),
        };
        let raw = build(&account(), &d, vec![file], true).unwrap().raw;
        assert!(!String::from_utf8_lossy(&raw).contains("data:image"));
        // Relu par notre propre lecteur : image intégrée, un seul vrai fichier.
        let l = crate::mime::full(crate::rules::tests::row("a@b.c", ""), raw).unwrap();
        let v = l.view(false);
        assert!(v.html.unwrap().contains("data:image/png;base64,iVBORw0="));
        let names: Vec<_> = v.attachments.iter().filter(|a| !a.inline).collect();
        assert_eq!((names.len(), names[0].name.as_str()), (1, "a.txt"));
        assert!(v.text.contains("avant"));
    }

    #[test]
    fn stored_draft_reaches_hidden_recipients_without_naming_them() {
        let d = Draft {
            to: to("a@b.fr"),
            bcc: (0..6)
                .flat_map(|i| to(&format!("secret{i}@une-adresse-assez-longue.fr")))
                .collect(),
            html: "<p>Bcc: dans le texte</p>".into(),
            ..Default::default()
        };
        let draft = build(&account(), &d, vec![], false).unwrap().raw;
        let b = from_stored(&account(), &draft, 1_800_000_000).unwrap();
        assert_eq!(b.envelope.unwrap().to().len(), 7);
        let raw = String::from_utf8(b.raw).unwrap();
        assert!(!raw.contains("secret") && raw.contains("Bcc: dans le texte"));
        assert_eq!(
            raw.matches("\nDate:").count() + usize::from(raw.starts_with("Date:")),
            1
        );
        assert!(raw.contains("2027"));
    }

    #[test]
    fn foreign_sender_is_refused() {
        let d = Draft {
            from: "boss@x.fr".into(),
            to: to("a@b.fr"),
            ..Default::default()
        };
        assert!(build(&account(), &d, vec![], true).is_err());
    }

    #[test]
    fn sending_requires_a_recipient() {
        assert!(build(&account(), &Draft::default(), vec![], true).is_err());
        assert!(build(&account(), &Draft::default(), vec![], false).is_ok());
    }
}
