//! Rédaction et envoi.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lettre::{
    AsyncSmtpTransport, AsyncTransport, Tokio1Executor,
    address::{Address, Envelope},
    transport::smtp::{
        authentication::{Credentials, Mechanism},
        client::{Tls, TlsParameters},
        extension::ClientId,
    },
};
use mail_builder::{MessageBuilder, headers::address::Address as Addr};
use serde::{Deserialize, Serialize};

use crate::{
    Error, Result,
    imap::Credential,
    model::{Account, MsgRef, Person, Security},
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
    let mut m = MessageBuilder::new()
        // Défini ici : par défaut, la bibliothèque y mettrait le nom de l'ordinateur.
        .message_id(format!("{nonce}@{}", provider::domain_of(from)?))
        .date(i64::try_from(now).unwrap_or(0))
        .from((clean(&account.name), sender.to_string()))
        .subject(clean(&d.subject))
        .text_body(sanitize::to_text(&html))
        .html_body(html);
    if !d.to.is_empty() {
        m = m.to(list(&d.to)?);
    }
    if !d.cc.is_empty() {
        m = m.cc(list(&d.cc)?);
    }
    if !sending && !d.bcc.is_empty() {
        m = m.bcc(list(&d.bcc)?);
    }
    let id = |s: &String| clean(s).replace(['<', '>', ' '], "");
    if let Some(r) = &d.in_reply_to {
        m = m.in_reply_to(id(r));
    }
    if !d.references.is_empty() {
        m = m.references(d.references.iter().map(id).collect::<Vec<_>>());
    }
    for f in files {
        m = m.attachment(clean(&f.mime), clean(&f.name), f.data);
    }
    Ok(Built {
        raw: m.write_to_vec()?,
        envelope,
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
