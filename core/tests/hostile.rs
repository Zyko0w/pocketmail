//! Mails et réponses de serveur hostiles : rien ne doit planter, boucler ni s'échapper.
//!
//! Les fils de travail n'ont que 2 Mo de pile : une imbrication sans fin y fermerait toute
//! l'application, et à chaque lancement puisque les derniers mails sont lus d'avance.
#![expect(clippy::unwrap_used, reason = "tests")]

use std::time::{Duration, Instant};

use pocketmail_core::{
    compose::{self, Draft, File},
    crypto::{self, Keyring},
    invite, mime,
    model::{Account, Person, Row},
    sanitize,
};

fn row() -> Row {
    serde_json::from_value(serde_json::json!({
        "account": "a", "folder": "INBOX", "uid": 1, "from": {"name": "", "email": ""}, "to": [], "cc": [],
        "subject": "", "date": 0, "size": 0, "messageId": "", "references": [], "hasAttachments": false,
        "isList": false, "seen": false, "flagged": false, "answered": false, "draft": false, "tags": []
    }))
    .unwrap()
}

fn account() -> Account {
    serde_json::from_value(serde_json::json!({
        "id": "a", "email": "moi@x.fr", "name": "Moi", "username": "moi", "auth": "password",
        "imap": {"host": "x.fr", "port": 993, "security": "tls"}, "smtp": {"host": "x.fr", "port": 465, "security": "tls"}
    }))
    .unwrap()
}

/// Lit un message comme le fait l'application, avec la pile d'un fil de travail.
fn read(raw: Vec<u8>) -> Duration {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || {
            let t = Instant::now();
            let _ = crypto::open(&raw, &Keyring::default(), &[], &[]);
            let _ = crypto::offered(&raw);
            if let Some(l) = mime::full(row(), raw) {
                let v = l.view(true);
                let _ = l.plain();
                for a in &v.attachments {
                    let _ = l.local_part(&a.part);
                }
                if let Some(h) = &v.html {
                    let _ = sanitize::to_text(&sanitize::for_compose(h));
                }
            }
            t.elapsed()
        })
        .unwrap()
        .join()
        .unwrap()
}

fn html(body: &str) -> Vec<u8> {
    format!("From: a@b.fr\r\nContent-Type: text/html; charset=utf-8\r\n\r\n{body}").into_bytes()
}

#[test]
fn endless_nesting_does_not_exhaust_the_stack() {
    for tag in ["div", "b", "table><tr><td", "blockquote", "a href=x", "svg"] {
        let t = read(html(&format!("<{tag}>").repeat(20_000)));
        assert!(t < Duration::from_secs(20), "{tag} : {t:?}");
    }
    let parts: String = (0..3_000)
        .map(|i| format!("Content-Type: multipart/mixed; boundary=b{i}\r\n\r\n--b{i}\r\n"))
        .collect();
    read(format!("From: a@b.fr\r\n{parts}").into_bytes());
    read(
        "Content-Type: message/rfc822\r\n\r\n"
            .repeat(5_000)
            .into_bytes(),
    );
    let mut signed = String::new();
    for i in 0..500 {
        signed.push_str(&format!("Content-Type: multipart/signed; protocol=\"application/pgp-signature\"; boundary=b{i}\r\n\r\n--b{i}\r\n"));
    }
    read(signed.into_bytes());
}

#[test]
fn long_inputs_stay_fast() {
    for s in [
        "<".repeat(1 << 20),
        "&".repeat(1 << 20),
        "<a ".repeat(200_000),
        "<!--".repeat(200_000),
        "<style>".repeat(50_000),
        "url(http".repeat(100_000),
        format!("<p style=\"{}\">", "color:red;".repeat(100_000)),
        "<img src=cid:x>".repeat(50_000),
    ] {
        let t = read(html(&s));
        assert!(t < Duration::from_secs(20), "{} : {t:?}", &s[..12]);
    }
    let folded = format!(
        "From: a@b.fr\r\nSubject: {}\r\n\r\nx",
        "=?utf-8?q?a?= ".repeat(50_000)
    );
    assert!(read(folded.into_bytes()) < Duration::from_secs(10));
}

/// Mutations d'un message riche, à graine fixe.
#[test]
fn random_damage_is_survived() {
    let seed = "From: \"L\u{e9}a\" <a@b.fr>\r\nTo: x@y.fr, \"z\" <z@z.fr>\r\nSubject: =?UTF-8?B?w4l0w6k=?=\r\nAutocrypt: addr=a@b.fr; keydata=mDMEZ\r\nList-Unsubscribe: <mailto:u@x.fr>, <https://x.fr/u>\r\nAuthentication-Results: mx; dmarc=fail\r\nContent-Type: multipart/mixed; boundary=\"B\"\r\n\r\n--B\r\nContent-Type: multipart/alternative; boundary=C\r\n\r\n--C\r\nContent-Type: text/html; charset=iso-8859-1\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n<p style=3D\"color:red\">\u{e9}<img src=3D\"cid:i\"></p>\r\n--C\r\nContent-Type: text/calendar; charset=utf-8\r\n\r\nBEGIN:VEVENT\r\nDTSTART;TZID=Europe/Paris:20261228T100000\r\nSUMMARY:R\u{e9}union\\, \u{e9}t\u{e9}\r\nEND:VEVENT\r\n--C--\r\n--B\r\nContent-Type: application/pdf; name*=utf-8''f%C3%A9.pdf\r\nContent-Transfer-Encoding: base64\r\nContent-ID: <i>\r\n\r\naGVsbG8=\r\n--B--\r\n".as_bytes();
    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as usize
    };
    for _ in 0..6_000 {
        let mut m = seed.to_vec();
        for _ in 0..=next() % 6 {
            let at = next() % m.len();
            match next() % 4 {
                0 => m[at] = next() as u8,
                1 => {
                    m.remove(at);
                }
                2 => m.insert(at, b"\r\n;:=\"<>-\0\xff\xc3"[next() % 12]),
                _ => {
                    let end = (at + next() % 80).min(m.len());
                    let piece = m[at..end].to_vec();
                    m.splice(at..at, piece);
                }
            }
        }
        let text = String::from_utf8_lossy(&m).into_owned();
        let _ = invite::parse(&text, "p");
        if let Some(l) = mime::full(row(), m.clone()) {
            let _ = l.view(false);
            let _ = l.pack().map(|p| mime::Loaded::unpack(&p));
        }
        let _ = crypto::open(&m, &Keyring::default(), &[], &[]);
    }
}

/// Un nom de fichier, un nom d'expéditeur ou un identifiant repris d'un mail reçu ne doit pas
/// ajouter d'en-tête au message que l'on envoie.
#[test]
fn received_text_cannot_add_headers() {
    let evil = "a\r\nBcc: voleur@x.fr\r\nX: \"; filename=\"b";
    let d = Draft {
        account: "a".into(),
        to: vec![Person {
            name: evil.into(),
            email: "b@b.fr".into(),
        }],
        subject: evil.into(),
        html: "<p>x</p>".into(),
        in_reply_to: Some(evil.into()),
        references: vec![evil.into(), "\u{2028}Bcc: v@x.fr".into()],
        ..Draft::default()
    };
    let f = File {
        name: evil.into(),
        mime: format!("text/plain{evil}"),
        data: b"x".to_vec(),
    };
    let built = compose::build(&account(), &d, vec![f], true).unwrap();
    let text = String::from_utf8_lossy(&built.raw).into_owned();
    assert!(
        !text
            .lines()
            .any(|l| l.to_ascii_lowercase().starts_with("bcc:")),
        "{text}"
    );
    assert_eq!(built.envelope.unwrap().to().len(), 1);
    let m = mail_parser::MessageParser::default()
        .parse(&built.raw)
        .unwrap();
    assert_eq!(m.to().unwrap().iter().count(), 1, "{text}");
    assert!(m.bcc().is_none());
}

/// Ce qui passe le nettoyage ne contient ni script, ni formulaire, ni chargement caché.
#[test]
fn active_content_never_survives() {
    let attacks = [
        "<script>alert(1)</script>",
        "<img src=x onerror=alert(1)>",
        "<svg onload=alert(1)><script>1</script></svg>",
        "<math><mtext><table><mglyph><style><!--</style><img title=\"--&gt;&lt;img src=1 onerror=alert(1)&gt;\">",
        "<noscript><p title=\"</noscript><img src=x onerror=alert(1)>\">",
        "<style><!--</style><img src=x onerror=alert(1)>--></style>",
        "<style></style ><img src=x onerror=alert(1)>",
        "<a href=\"java\tscript:alert(1)\">x</a><a href=\"&#1;javascript:alert(1)\">y</a>",
        "<iframe srcdoc=\"<script>1</script>\"></iframe><object data=x></object><embed src=x>",
        "<form action=https://x.fr><input name=a></form><base href=https://x.fr>",
        "<meta http-equiv=refresh content=\"0;url=https://x.fr\"><link rel=stylesheet href=https://x.fr/a.css>",
        "<img src=\"data:image/svg+xml;base64,PHN2Zz4=\"><body onload=alert(1)>",
        "<video poster=https://x.fr/a><source src=https://x.fr/b></video><audio src=https://x.fr/c>",
        "<img srcset=\"https://x.fr/a 1x\"><a ping=https://x.fr href=https://y.fr>z</a>",
    ];
    for a in attacks {
        for out in [
            sanitize::for_reading(a, Default::default(), false).html,
            sanitize::for_compose(a),
        ] {
            // Relecture par un vrai analyseur : le texte échappé n'est pas une balise.
            let low = out.to_ascii_lowercase();
            for bad in [
                "<script",
                "<svg",
                "<iframe",
                "<object",
                "<embed",
                "<form",
                "<input",
                "<base",
                "<meta",
                "<link",
                "<video",
                "<audio",
                "<source",
                "srcset=",
                "ping=",
                "javascript:",
                "svg+xml",
            ] {
                assert!(!low.contains(bad), "{a}\n→ {out}");
            }
            let tags = regex_tags(&out);
            assert!(!tags.iter().any(|t| t.contains(" on")), "{a}\n→ {out}");
        }
    }
}

fn regex_tags(s: &str) -> Vec<String> {
    regex::Regex::new(r"<[a-zA-Z][^<>]*>")
        .unwrap()
        .find_iter(s)
        .map(|m| m.as_str().to_ascii_lowercase())
        .collect()
}

/// Messages S/MIME et OpenPGP abîmés au hasard.
#[test]
fn random_ciphertext_is_refused() {
    use base64::{Engine, prelude::BASE64_STANDARD};
    let mut x = 7u64;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as u8
    };
    // Début d'une enveloppe CMS de longueur indéfinie, puis n'importe quoi.
    let head =
        b"\x30\x80\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x07\x03\xa0\x80\x30\x80\x02\x01\x00\x31\x80";
    for i in 0..3_000usize {
        let mut body = head[..i % (head.len() + 1)].to_vec();
        body.extend((0..i % 300).map(|_| next()));
        let data = BASE64_STANDARD.encode(&body);
        for raw in [
            format!(
                "From: a@b.fr\r\nContent-Type: application/pkcs7-mime; smime-type=enveloped-data\r\nContent-Transfer-Encoding: base64\r\n\r\n{data}\r\n"
            ),
            format!(
                "From: a@b.fr\r\nContent-Type: text/plain\r\n\r\n-----BEGIN PGP MESSAGE-----\r\n\r\n{data}\r\n-----END PGP MESSAGE-----\r\n"
            ),
            format!(
                "From: a@b.fr\r\nAutocrypt: addr=a@b.fr; keydata={data}\r\nContent-Type: text/plain\r\n\r\nx"
            ),
        ] {
            let _ = crypto::offered(raw.as_bytes());
            if let Some(o) = crypto::open(raw.as_bytes(), &Keyring::default(), &[], &[]) {
                assert!(o.raw.is_none());
            }
        }
    }
}
