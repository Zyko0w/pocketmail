//! Protections à la lecture : liens débarrassés du pistage, expéditeurs qui imitent un contact.

use url::Url;

use crate::model::Person;

const TRACKERS: &[&str] = &[
    "fbclid",
    "gclid",
    "dclid",
    "gbraid",
    "wbraid",
    "msclkid",
    "yclid",
    "twclid",
    "ttclid",
    "igshid",
    "mc_cid",
    "mc_eid",
    "mkt_tok",
    "_hsenc",
    "_hsmi",
    "__hssc",
    "__hstc",
    "vero_id",
    "vero_conv",
    "oly_anon_id",
    "oly_enc_id",
    "wickedid",
    "s_cid",
    "ml_subscriber",
    "ml_subscriber_hash",
    "_openstat",
];

fn is_tracker(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("utm_")
        || n.starts_with("pk_")
        || n.starts_with("mtm_")
        || TRACKERS.contains(&n.as_str())
}

/// Redirections connues dont l'adresse finale est lisible dans le lien.
fn unwrap(u: &Url) -> Option<Url> {
    let host = u.host_str()?;
    let name = match (host, u.path()) {
        ("www.google.com" | "www.google.fr" | "google.com", "/url") => ["q", "url"],
        ("l.facebook.com" | "lm.facebook.com" | "l.instagram.com", _) => ["u", "u"],
        _ => return None,
    };
    let to = u.query_pairs().find(|(k, _)| name.contains(&k.as_ref()))?.1;
    Url::parse(&to)
        .ok()
        .filter(|t| matches!(t.scheme(), "http" | "https"))
}

/// Retire les paramètres de pistage ; le reste du lien est rendu à l'identique.
pub fn clean_url(url: &str) -> String {
    let Ok(parsed) = Url::parse(url) else {
        return url.into();
    };
    let inner = unwrap(&parsed);
    let changed = inner.is_some();
    let mut u = inner.unwrap_or(parsed);
    let Some(query) = u.query().map(str::to_string) else {
        return if changed { u.into() } else { url.into() };
    };
    // Découpe à la main : réencoder les autres paramètres casserait certains liens signés.
    let kept: Vec<&str> = query
        .split('&')
        .filter(|p| !is_tracker(p.split('=').next().unwrap_or_default()))
        .collect();
    let kept = kept.join("&");
    if kept == query {
        return if changed { u.into() } else { url.into() };
    }
    u.set_query((!kept.is_empty()).then_some(&kept));
    u.into()
}

fn domain(email: &str) -> String {
    email
        .rsplit_once('@')
        .map(|(_, d)| d.to_lowercase())
        .unwrap_or_default()
}

/// Vrai si les deux textes ne diffèrent que d'une lettre (ajout, oubli, remplacement).
fn one_edit(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a == b || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (ra, rb) = (&a[head..], &b[head..]);
    match ra.len().cmp(&rb.len()) {
        std::cmp::Ordering::Equal => ra[1..] == rb[1..],
        std::cmp::Ordering::Less => *ra == rb[1..],
        std::cmp::Ordering::Greater => ra[1..] == *rb,
    }
}

/// Messageries ouvertes à tous : partager ce domaine avec un contact ne prouve rien.
const PUBLIC: &[&str] = &[
    "gmail.com",
    "googlemail.com",
    "outlook.com",
    "outlook.fr",
    "hotmail.com",
    "hotmail.fr",
    "live.com",
    "live.fr",
    "msn.com",
    "yahoo.com",
    "yahoo.fr",
    "ymail.com",
    "icloud.com",
    "me.com",
    "mac.com",
    "proton.me",
    "protonmail.com",
    "pm.me",
    "gmx.com",
    "gmx.fr",
    "gmx.net",
    "gmx.de",
    "web.de",
    "mail.com",
    "aol.com",
    "zoho.com",
    "yandex.com",
    "fastmail.com",
    "tuta.com",
    "tutanota.com",
    "orange.fr",
    "wanadoo.fr",
    "free.fr",
    "sfr.fr",
    "neuf.fr",
    "bbox.fr",
    "numericable.fr",
    "laposte.net",
];

/// Adresse habituelle du contact que cet expéditeur semble imiter.
///
/// Deux signaux seulement, pour ne pas crier au loup : le même nom complet avec une autre
/// adresse, ou un domaine à une lettre près de celui d'un contact. Un collègue (même domaine
/// privé qu'un contact) n'est jamais signalé.
pub fn lookalike(from: &Person, contacts: &[Person]) -> Option<String> {
    let email = from.email.to_lowercase();
    if email.is_empty()
        || contacts
            .iter()
            .any(|c| c.email.eq_ignore_ascii_case(&email))
    {
        return None;
    }
    let host = domain(&email);
    let public = PUBLIC.contains(&host.as_str());
    if !public && contacts.iter().any(|c| domain(&c.email) == host) {
        return None;
    }
    let name = from.name.trim().to_lowercase();
    let same_name = |c: &&Person| name.contains(' ') && c.name.trim().to_lowercase() == name;
    let close = |c: &&Person| !public && host.len() > 6 && one_edit(&host, &domain(&c.email));
    contacts
        .iter()
        .find(same_name)
        .or_else(|| contacts.iter().find(close))
        .map(|c| c.email.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(name: &str, email: &str) -> Person {
        Person {
            name: name.into(),
            email: email.into(),
        }
    }

    #[test]
    fn trackers_leave_and_the_rest_is_untouched() {
        assert_eq!(
            clean_url("https://x.fr/a?id=%2B3&utm_source=n&fbclid=1&sig=a%2Fb#ici"),
            "https://x.fr/a?id=%2B3&sig=a%2Fb#ici"
        );
        assert_eq!(clean_url("https://x.fr/?utm_medium=e"), "https://x.fr/");
        assert_eq!(clean_url("https://X.fr/a?b"), "https://X.fr/a?b");
    }

    #[test]
    fn known_redirects_are_unwrapped_to_web_pages_only() {
        assert_eq!(
            clean_url("https://www.google.com/url?q=https%3A%2F%2Fx.fr%2Fp%3Futm_id%3D1&sa=D"),
            "https://x.fr/p"
        );
        let odd = "https://www.google.com/url?q=file%3A%2F%2F%2Fc%3A%2Fx";
        assert_eq!(clean_url(odd), odd);
    }

    #[test]
    fn imitation_of_a_contact_is_reported() {
        let known = [p("Léa Robin", "lea@client-nord.fr")];
        assert_eq!(
            lookalike(&p("Léa Robin", "lea.robin@gmail.com"), &known).as_deref(),
            Some("lea@client-nord.fr")
        );
        assert!(lookalike(&p("Compta", "compta@cliemt-nord.fr"), &known).is_some());
    }

    #[test]
    fn public_mail_domains_do_not_vouch_for_the_sender() {
        // Marc écrit depuis Gmail : cela ne rend pas digne de confiance tout Gmail.
        let known = [
            p("Léa Robin", "lea@client-nord.fr"),
            p("Marc Petit", "marc.petit@gmail.com"),
        ];
        assert_eq!(
            lookalike(&p("Léa Robin", "faux.compte@gmail.com"), &known).as_deref(),
            Some("lea@client-nord.fr")
        );
        assert!(lookalike(&p("Marc Petit", "marc.petit.pro@gmail.com"), &known).is_some());
        assert!(lookalike(&p("Zoé Blanc", "zoe@gmail.com"), &known).is_none());
        // ymail.com est à une lettre de gmail.com, sans imiter personne.
        assert!(lookalike(&p("Zoé Blanc", "zoe@ymail.com"), &known).is_none());
        assert!(lookalike(&p("Zoé Blanc", "zoe@gmai.com"), &known).is_some());
    }

    #[test]
    fn ordinary_senders_are_left_alone() {
        let known = [p("Léa Robin", "lea@client-nord.fr"), p("Léa", "lea@x.fr")];
        assert!(lookalike(&p("Léa Robin", "LEA@client-nord.fr"), &known).is_none());
        assert!(lookalike(&p("Marc Petit", "marc@client-nord.fr"), &known).is_none());
        assert!(lookalike(&p("Léa", "lea@autre.org"), &known).is_none());
    }
}
