//! Détection des serveurs : fournisseurs connus, puis base publique ISPDB de Thunderbird,
//! puis convention `imap.`/`smtp.`.

use quick_xml::{Reader, events::Event};
use serde::Serialize;

use crate::{
    Error, Result,
    model::{AuthKind, Security, Server},
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub name: String,
    pub imap: Server,
    pub smtp: Server,
    pub username: String,
    /// Méthodes possibles, la recommandée en premier.
    pub auth: Vec<AuthKind>,
    /// Connexions par navigateur utilisables sans rien configurer.
    pub ready: Vec<AuthKind>,
    pub hint: String,
    pub help_url: Option<String>,
    /// Faux si les serveurs sont devinés et doivent être vérifiés.
    pub certain: bool,
}

struct Preset {
    name: &'static str,
    domains: &'static [&'static str],
    imap: (&'static str, u16, Security),
    smtp: (&'static str, u16, Security),
    auth: &'static [AuthKind],
    hint: &'static str,
    help: Option<&'static str>,
}

const APP_PASSWORD: &str =
    "Ce service exige un mot de passe d'application, pas votre mot de passe habituel.";

use AuthKind::{Google, Microsoft, Password};
use Security::{Starttls, Tls};

const PRESETS: &[Preset] = &[
    Preset {
        name: "Gmail",
        domains: &["gmail.com", "googlemail.com"],
        imap: ("imap.gmail.com", 993, Tls),
        smtp: ("smtp.gmail.com", 465, Tls),
        auth: &[Password, Google],
        hint: "Créez un mot de passe d'application Google (validation en deux étapes requise), puis collez-le ici.",
        help: Some("https://myaccount.google.com/apppasswords"),
    },
    Preset {
        name: "Outlook",
        domains: &[
            "outlook.com",
            "outlook.fr",
            "hotmail.com",
            "hotmail.fr",
            "live.com",
            "live.fr",
            "msn.com",
            "hotmail.co.uk",
            "outlook.be",
            "hotmail.be",
            "live.be",
        ],
        imap: ("outlook.office365.com", 993, Tls),
        smtp: ("smtp-mail.outlook.com", 587, Starttls),
        auth: &[Microsoft],
        hint: "Microsoft n'accepte plus les mots de passe : la connexion se fait dans votre navigateur.",
        help: None,
    },
    Preset {
        name: "Yahoo",
        domains: &[
            "yahoo.com",
            "yahoo.fr",
            "ymail.com",
            "rocketmail.com",
            "yahoo.co.uk",
            "yahoo.be",
        ],
        imap: ("imap.mail.yahoo.com", 993, Tls),
        smtp: ("smtp.mail.yahoo.com", 465, Tls),
        auth: &[Password],
        hint: APP_PASSWORD,
        help: Some("https://login.yahoo.com/account/security"),
    },
    Preset {
        name: "AOL",
        domains: &["aol.com", "aol.fr"],
        imap: ("imap.aol.com", 993, Tls),
        smtp: ("smtp.aol.com", 465, Tls),
        auth: &[Password],
        hint: APP_PASSWORD,
        help: Some("https://login.aol.com/account/security"),
    },
    Preset {
        name: "iCloud",
        domains: &["icloud.com", "me.com", "mac.com"],
        imap: ("imap.mail.me.com", 993, Tls),
        smtp: ("smtp.mail.me.com", 587, Starttls),
        auth: &[Password],
        hint: APP_PASSWORD,
        help: Some("https://account.apple.com/account/manage"),
    },
    Preset {
        name: "Orange",
        domains: &["orange.fr", "wanadoo.fr"],
        imap: ("imap.orange.fr", 993, Tls),
        smtp: ("smtp.orange.fr", 465, Tls),
        auth: &[Password],
        hint: "",
        help: None,
    },
    Preset {
        name: "Free",
        domains: &["free.fr"],
        imap: ("imap.free.fr", 993, Tls),
        smtp: ("smtp.free.fr", 465, Tls),
        auth: &[Password],
        hint: "Le SMTP authentifié doit être activé dans votre espace abonné Free.",
        help: None,
    },
    Preset {
        name: "SFR",
        domains: &["sfr.fr", "neuf.fr"],
        imap: ("imap.sfr.fr", 993, Tls),
        smtp: ("smtp.sfr.fr", 465, Tls),
        auth: &[Password],
        hint: "",
        help: None,
    },
    Preset {
        name: "La Poste",
        domains: &["laposte.net"],
        imap: ("imap.laposte.net", 993, Tls),
        smtp: ("smtp.laposte.net", 465, Tls),
        auth: &[Password],
        hint: "",
        help: None,
    },
    Preset {
        name: "GMX",
        domains: &["gmx.com", "gmx.fr", "gmx.net", "gmx.de"],
        imap: ("imap.gmx.com", 993, Tls),
        smtp: ("mail.gmx.com", 465, Tls),
        auth: &[Password],
        hint: "Activez d'abord l'accès IMAP dans les réglages du site GMX.",
        help: None,
    },
    Preset {
        name: "Fastmail",
        domains: &["fastmail.com", "fastmail.fm"],
        imap: ("imap.fastmail.com", 993, Tls),
        smtp: ("smtp.fastmail.com", 465, Tls),
        auth: &[Password],
        hint: APP_PASSWORD,
        help: Some("https://app.fastmail.com/settings/security/apps"),
    },
    Preset {
        name: "Proton Mail (via Proton Mail Bridge)",
        domains: &["proton.me", "protonmail.com", "pm.me"],
        imap: ("127.0.0.1", 1143, Starttls),
        smtp: ("127.0.0.1", 1025, Starttls),
        auth: &[Password],
        hint: "Installez Proton Mail Bridge et utilisez le mot de passe qu'il affiche.",
        help: Some("https://proton.me/mail/bridge"),
    },
];

fn server((host, port, security): (&str, u16, Security)) -> Server {
    Server {
        host: host.into(),
        port,
        security,
    }
}

/// Un jeton Google ou Microsoft ouvre toute la boîte : il ne part que vers leurs serveurs, même si
/// quelqu'un fait saisir une autre adresse à l'utilisateur.
pub fn trusted(kind: AuthKind, host: &str) -> bool {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let under = |d: &str| host == d || host.strip_suffix(d).is_some_and(|h| h.ends_with('.'));
    match kind {
        Password => true,
        Google => ["gmail.com", "googlemail.com", "google.com"]
            .iter()
            .any(|d| under(d)),
        Microsoft => [
            "office365.com",
            "outlook.com",
            "office.com",
            "partner.outlook.cn",
            "office365.us",
        ]
        .iter()
        .any(|d| under(d)),
    }
}

pub fn domain_of(email: &str) -> Result<String> {
    let bad = || Error::invalid("Adresse e-mail invalide.");
    let (local, domain) = email.trim().rsplit_once('@').ok_or_else(bad)?;
    // `Host::parse` refuse les caractères qui permettraient de détourner l'URL de l'ISPDB.
    match url::Host::parse(domain) {
        Ok(url::Host::Domain(d)) if !local.is_empty() && d.contains('.') => Ok(d),
        _ => Err(bad()),
    }
}

pub fn preset(email: &str) -> Result<Option<Provider>> {
    let domain = domain_of(email)?;
    Ok(PRESETS
        .iter()
        .find(|p| p.domains.contains(&domain.as_str()))
        .map(|p| Provider {
            name: p.name.into(),
            imap: server(p.imap),
            smtp: server(p.smtp),
            username: email.trim().into(),
            auth: p.auth.to_vec(),
            ready: vec![],
            hint: p.hint.into(),
            help_url: p.help.map(Into::into),
            certain: true,
        }))
}

/// Trouve les serveurs d'une adresse. Seul le nom de domaine quitte la machine.
pub async fn discover(http: &reqwest::Client, email: &str) -> Result<Provider> {
    if let Some(p) = preset(email)? {
        return Ok(p);
    }
    let domain = domain_of(email)?;
    let url = format!("https://autoconfig.thunderbird.net/v1.1/{domain}");
    if let Ok(resp) = http.get(url).send().await
        && resp.status().is_success()
        && let Some(xml) = crate::service::body(resp, 256 << 10).await
        && let Some(p) = parse_ispdb(&String::from_utf8_lossy(&xml), email)
    {
        return Ok(p);
    }
    Ok(Provider {
        name: domain.clone(),
        imap: server((&format!("imap.{domain}"), 993, Tls)),
        smtp: server((&format!("smtp.{domain}"), 465, Tls)),
        username: email.trim().into(),
        auth: vec![Password],
        ready: vec![],
        hint: "Serveurs non répertoriés : vérifiez les adresses ci-dessous.".into(),
        help_url: None,
        certain: false,
    })
}

#[derive(Default)]
struct Draft {
    host: String,
    port: u16,
    socket: String,
    user: String,
}

impl Draft {
    /// Une entrée non chiffrée de l'ISPDB est ignorée plutôt que dégradée en clair.
    fn finish(&self) -> Option<Server> {
        let security = match self.socket.as_str() {
            "SSL" => Tls,
            "STARTTLS" => Starttls,
            _ => return None,
        };
        (!self.host.is_empty() && self.port != 0).then(|| Server {
            host: self.host.clone(),
            port: self.port,
            security,
        })
    }
}

fn parse_ispdb(xml: &str, email: &str) -> Option<Provider> {
    let (local, domain) = email.trim().rsplit_once('@')?;
    let expand = |s: &str| {
        s.replace("%EMAILADDRESS%", email.trim())
            .replace("%EMAILLOCALPART%", local)
            .replace("%EMAILDOMAIN%", domain)
    };
    let mut reader = Reader::from_str(xml);
    let (mut tag, mut name) = (String::new(), String::new());
    let (mut imap, mut smtp): (Option<(Server, String)>, Option<Server>) = (None, None);
    let mut draft: Option<Draft> = None;
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => {
                tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                let is_imap = e
                    .attributes()
                    .flatten()
                    .any(|a| a.key.as_ref() == b"type" && a.value.as_ref() == b"imap");
                if (tag == "incomingServer" && is_imap) || tag == "outgoingServer" {
                    draft = Some(Draft::default());
                }
            }
            Event::Text(t) => {
                let text = t.decode().ok()?.trim().to_string();
                if text.is_empty() {
                    continue;
                }
                match (&mut draft, tag.as_str()) {
                    (Some(d), "hostname") => d.host = expand(&text),
                    (Some(d), "port") => d.port = text.parse().unwrap_or(0),
                    (Some(d), "socketType") => d.socket = text,
                    (Some(d), "username") => d.user = expand(&text),
                    (None, "displayName") => name = text,
                    _ => {}
                }
            }
            Event::End(e) => match e.name().as_ref() {
                b"incomingServer" => {
                    if let Some(d) = draft.take()
                        && imap.is_none()
                    {
                        imap = d.finish().map(|s| (s, d.user));
                    }
                }
                b"outgoingServer" => {
                    if let Some(d) = draft.take()
                        && smtp.is_none()
                    {
                        smtp = d.finish();
                    }
                }
                _ => tag.clear(),
            },
            Event::Eof => break,
            _ => {}
        }
    }
    let (imap, user) = imap?;
    // Domaine professionnel hébergé chez Google ou Microsoft : proposer la bonne connexion.
    let auth = match imap.host.as_str() {
        "imap.gmail.com" => vec![Password, Google],
        h if trusted(Microsoft, h) => vec![Microsoft],
        _ => vec![Password],
    };
    Some(Provider {
        name: if name.is_empty() { domain.into() } else { name },
        imap,
        smtp: smtp?,
        username: if user.is_empty() {
            email.trim().into()
        } else {
            user
        },
        auth,
        ready: vec![],
        hint: String::new(),
        help_url: None,
        certain: true,
    })
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests")]
mod tests {
    use super::*;

    const XML: &str = r#"<clientConfig version="1.1"><emailProvider id="x.fr"><domain>x.fr</domain>
      <displayName>X Mail</displayName>
      <incomingServer type="imap"><hostname>imap.%EMAILDOMAIN%</hostname><port>143</port><socketType>plain</socketType><username>%EMAILADDRESS%</username></incomingServer>
      <incomingServer type="pop3"><hostname>pop.x.fr</hostname><port>995</port><socketType>SSL</socketType></incomingServer>
      <incomingServer type="imap"><hostname>imap.%EMAILDOMAIN%</hostname><port>993</port><socketType>SSL</socketType><username>%EMAILLOCALPART%</username></incomingServer>
      <outgoingServer type="smtp"><hostname>smtp.x.fr</hostname><port>587</port><socketType>STARTTLS</socketType></outgoingServer>
      </emailProvider></clientConfig>"#;

    #[test]
    fn ispdb_skips_cleartext_and_expands_placeholders() {
        let p = parse_ispdb(XML, "jean@x.fr").unwrap();
        assert_eq!(
            p.imap,
            Server {
                host: "imap.x.fr".into(),
                port: 993,
                security: Tls
            }
        );
        assert_eq!((p.username.as_str(), p.name.as_str()), ("jean", "X Mail"));
        assert_eq!(p.smtp.security, Starttls);
    }

    #[test]
    fn known_domain_uses_preset() {
        assert_eq!(
            preset("A@Yahoo.fr").unwrap().unwrap().imap.host,
            "imap.mail.yahoo.com"
        );
    }

    #[test]
    fn hostile_domains_are_refused() {
        for bad in [
            "a@",
            "@x.fr",
            "a@x",
            "a@x.fr/../evil",
            "a@127.0.0.1",
            "sans-arobase",
        ] {
            assert!(domain_of(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn tokens_only_go_to_their_owner() {
        assert!(trusted(Google, "imap.gmail.com") && trusted(Google, "SMTP.GMAIL.COM."));
        assert!(
            trusted(Microsoft, "outlook.office365.com")
                && trusted(Microsoft, "smtp-mail.outlook.com")
        );
        for h in [
            "evil-gmail.com",
            "imap.gmail.com.evil.fr",
            "gmail.co",
            "",
            "evil.fr/gmail.com",
        ] {
            assert!(!trusted(Google, h), "{h}");
        }
        assert!(!trusted(Microsoft, "notoutlook.com") && !trusted(Microsoft, "imap.gmail.com"));
        assert!(trusted(Password, "imap.x.fr"));
    }
}
