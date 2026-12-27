//! Grand ménage : qui remplit la boîte, et comment s'en désabonner.

use std::collections::HashMap;

use serde::Serialize;
use url::{Host, Url};

use crate::{Error, MailService, Result, compose::Draft, imap::Token, model::*};

/// Messages examinés au plus par dossier.
const SCAN: usize = 3_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase", tag = "type", content = "url")]
pub enum Unsubscribed {
    Done,
    /// L'expéditeur impose une page web.
    Open(String),
}

/// L'adresse vient d'un mail : elle ne doit pas viser une machine du réseau local.
fn public(url: &str) -> Result<Url> {
    let bad = || Error::invalid("Adresse de désabonnement refusée.");
    let u = Url::parse(url).map_err(|_| bad())?;
    let ok = u.scheme() == "https"
        && matches!(u.host(), Some(Host::Domain(d)) if d.contains('.')
            && ![".local", ".localhost", ".internal", ".lan", ".home", ".arpa"].iter().any(|s| d.trim_end_matches('.').ends_with(s)));
    if ok { Ok(u) } else { Err(bad()) }
}

fn mail_request(link: &str) -> Option<(String, String, String)> {
    let u = Url::parse(link).ok()?;
    let get = |k: &str| {
        u.query_pairs()
            .find(|(n, _)| n.eq_ignore_ascii_case(k))
            .map(|(_, v)| v.into_owned())
    };
    let to = url::form_urlencoded::parse(format!("a={}", u.path().replace('+', "%2B")).as_bytes())
        .next()?
        .1
        .into_owned();
    (u.scheme() == "mailto" && !to.contains(',')).then(|| {
        (
            to,
            get("subject").unwrap_or_else(|| "unsubscribe".into()),
            get("body").unwrap_or_else(|| "unsubscribe".into()),
        )
    })
}

impl MailService {
    /// Expéditeurs les plus présents, du plus envahissant au plus discret.
    pub async fn senders(&self, sources: &[Source]) -> Result<Vec<Sender>> {
        let mut found: HashMap<(String, String), Sender> = HashMap::new();
        for s in sources {
            let mut lease = self.lease(&s.account, Some(&s.folder)).await?;
            let mut uids = lease.conn.search(&[Token::Raw("ALL".into())]).await?;
            uids.truncate(SCAN);
            for part in uids.chunks(300) {
                for r in self.rows_by_uid(&mut lease.conn, s, part).await? {
                    let at = MsgRef {
                        account: r.account.clone(),
                        folder: r.folder.clone(),
                        uid: r.uid,
                    };
                    let e = found
                        .entry((r.account.clone(), r.from.email.to_lowercase()))
                        .or_insert_with(|| Sender {
                            from: r.from.clone(),
                            count: 0,
                            unread: 0,
                            size: 0,
                            last: i64::MIN,
                            is_list: false,
                            sample: at.clone(),
                            messages: vec![],
                        });
                    e.count += 1;
                    e.unread += usize::from(!r.seen);
                    e.size += u64::from(r.size);
                    // L'exemple doit porter un lien de désabonnement, si l'un d'eux en a un.
                    if r.is_list && !e.is_list || r.is_list == e.is_list && r.date > e.last {
                        e.sample = at.clone();
                        e.from = r.from;
                    }
                    e.is_list |= r.is_list;
                    e.last = e.last.max(r.date);
                    e.messages.push(at);
                }
            }
            lease.done();
        }
        let mut out: Vec<Sender> = found.into_values().collect();
        out.sort_by(|a, b| b.count.cmp(&a.count).then(b.size.cmp(&a.size)));
        out.truncate(200);
        Ok(out)
    }

    /// Se désabonne directement si l'expéditeur le permet, sinon donne la page à ouvrir.
    pub async fn unsubscribe(&self, m: &MsgRef) -> Result<Unsubscribed> {
        let view = self.message(m, false).await?;
        if view.dmarc.as_deref() == Some("fail") {
            return Err(Error::Denied(
                "l'expéditeur n'est pas authentifié. Signalez plutôt ce message comme indésirable."
                    .into(),
            ));
        }
        let u = view
            .unsubscribe
            .ok_or_else(|| Error::NotFound("aucun lien de désabonnement".into()))?;
        if let Some(url) = u.url.as_deref().filter(|_| u.one_click)
            && let Ok(target) = public(url)
        {
            let sent = self
                .direct
                .post(target)
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body("List-Unsubscribe=One-Click")
                .send()
                .await;
            if sent.is_ok_and(|r| r.status().is_success()) {
                return Ok(Unsubscribed::Done);
            }
        }
        if let Some((to, subject, body)) = u.mailto.as_deref().and_then(mail_request) {
            let d = Draft {
                account: m.account.clone(),
                to: vec![Person {
                    name: String::new(),
                    email: to,
                }],
                subject,
                html: format!("<p>{}</p>", body.replace('&', "&amp;").replace('<', "&lt;")),
                ..Draft::default()
            };
            self.send(&d, vec![]).await?;
            return Ok(Unsubscribed::Done);
        }
        u.url
            .map(Unsubscribed::Open)
            .ok_or_else(|| Error::NotFound("aucun lien de désabonnement utilisable".into()))
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests")]
mod tests {
    use super::*;

    #[test]
    fn local_targets_are_refused() {
        for bad in [
            "http://x.fr/u",
            "https://localhost/u",
            "https://192.168.1.1/u",
            "https://[::1]/u",
            "https://box.lan/u",
            "https://2130706433/u",
        ] {
            assert!(public(bad).is_err(), "{bad}");
        }
        assert!(public("https://news.x.fr/u?id=1").is_ok());
    }

    #[test]
    fn mail_request_keeps_the_token() {
        let r = mail_request("mailto:leave+abc%3D1@x.fr?subject=stop%20moi").unwrap();
        assert_eq!(
            r,
            (
                "leave+abc=1@x.fr".into(),
                "stop moi".into(),
                "unsubscribe".into()
            )
        );
        assert!(mail_request("mailto:a@x.fr,b@x.fr").is_none());
    }
}
