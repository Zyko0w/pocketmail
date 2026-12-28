//! Compatibilité du chiffrement avec les logiciels de référence : GnuPG et OpenSSL.
//! Lancement : `POCKETMAIL_LIVE=1 cargo test -p pocketmail-core --test crypto`.
#![expect(clippy::unwrap_used, reason = "tests")]

use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
};

#[cfg(unix)]
use pocketmail_core::{crypto::pgp, model::ContactKey};
use pocketmail_core::{
    crypto::{self, Keyring, Lock, Opened, contact, issuers::Roots, smime},
    model::{Authority, Protect, Scheme, Trust},
};

const PLAIN: &str = "From: Bob <bob@x.fr>\r\nTo: Alice <alice@x.fr>\r\nSubject: Secret\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nRendez-vous =C3=A0 midi\r\n";
const ENTITY: &str = "Content-Type: text/plain; charset=utf-8\r\n\r\nRendez-vous à midi\r\n";

fn live() -> bool {
    std::env::var_os("POCKETMAIL_LIVE").is_some()
}

/// Lance un outil ; renvoie (réussite, sortie, messages).
fn run(dir: &Path, cmd: &str, args: &[&str], input: &[u8]) -> (bool, Vec<u8>, String) {
    let mut c = Command::new(cmd)
        .args(args)
        .current_dir(dir)
        .env("GNUPGHOME", dir)
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = c.stdin.take().unwrap();
    let input = input.to_vec();
    let feed = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let out = c.wait_with_output().unwrap();
    feed.join().unwrap();
    (
        out.status.success(),
        out.stdout,
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn ok(dir: &Path, cmd: &str, args: &[&str], input: &[u8]) -> Vec<u8> {
    let (done, out, err) = run(dir, cmd, args, input);
    assert!(done, "{cmd} {args:?} : {err}");
    out
}

fn text(o: &Opened) -> String {
    assert!(o.security.error.is_none(), "{:?}", o.security);
    let raw = o.raw.as_ref().unwrap();
    let m = mail_parser::MessageParser::default().parse(raw).unwrap();
    m.body_text(0).unwrap().trim().to_string()
}

#[cfg(unix)]
fn subject(o: &Opened) -> String {
    let raw = o.raw.as_ref().unwrap();
    let m = mail_parser::MessageParser::default().parse(raw).unwrap();
    m.subject().unwrap().to_string()
}

/// Partie chiffrée ou signature, extraite d'un message produit par Pocket Mail.
#[cfg(unix)]
fn part(raw: &[u8], i: usize) -> Vec<u8> {
    let m = mail_parser::MessageParser::default().parse(raw).unwrap();
    m.parts[i].contents().to_vec()
}

#[cfg(unix)]
#[test]
fn openpgp_with_gnupg() {
    if !live() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let gpg = |args: &[&str], input: &[u8]| {
        let mut all = vec![
            "--batch",
            "--yes",
            "--trust-model",
            "always",
            "--pinentry-mode",
            "loopback",
            "--passphrase",
            "",
        ];
        all.extend(args);
        run(dir, "gpg", &all, input)
    };
    let good = |args: &[&str], input: &[u8]| {
        let (done, out, err) = gpg(args, input);
        assert!(done, "gpg {args:?} : {err}");
        (out, err)
    };
    // Bob utilise Pocket Mail ; Alice, GnuPG, avec une clé RSA classique.
    let bob = pgp::secret(&pgp::generate("Bob", "bob@x.fr").unwrap()).unwrap();
    let bob_public = pgp::public_text(&bob.to_public_key()).unwrap();
    good(&["--import"], bob_public.as_bytes());
    good(
        &[
            "--quick-gen-key",
            "Alice <alice@x.fr>",
            "rsa3072",
            "default",
            "1y",
        ],
        b"",
    );
    let list =
        String::from_utf8(good(&["--with-colons", "--list-keys", "alice@x.fr"], b"").0).unwrap();
    let print = list
        .lines()
        .find(|l| l.starts_with("fpr"))
        .unwrap()
        .split(':')
        .nth(9)
        .unwrap()
        .to_string();
    good(&["--quick-add-key", &print, "rsa3072", "encr", "1y"], b"");
    let alice = pgp::public(&good(&["--armor", "--export", "alice@x.fr"], b"").0).unwrap();
    let info = pgp::info(&alice);
    assert!(info.can_encrypt && info.expires.is_some() && info.emails == ["alice@x.fr"]);

    // Pocket Mail → GnuPG : chiffré et signé.
    let lock = Lock::Pgp {
        me: &bob,
        to: vec![alice.clone(), bob.to_public_key()],
    };
    let sealed = crypto::protect(PLAIN.as_bytes(), Protect::Encrypt, &lock, "abc").unwrap();
    let seen = String::from_utf8_lossy(&sealed);
    assert!(!seen.contains("Rendez-vous") && !seen.contains("Secret"));
    assert!(seen.contains("Subject: ...\r\n"));
    let (out, err) = good(&["--decrypt"], &part(&sealed, 2));
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("Rendez-vous") && out.contains("Subject: Secret"));
    assert!(out.contains("protected-headers=\"v1\""));
    assert!(err.contains("Good signature from \"Bob"), "{err}");

    // Pocket Mail → GnuPG : seulement signé.
    let signed = crypto::protect(PLAIN.as_bytes(), Protect::Sign, &lock, "abc").unwrap();
    let whole = String::from_utf8(signed.clone()).unwrap();
    let body = whole
        .split("--pm-abc\r\n")
        .nth(1)
        .unwrap()
        .strip_suffix("\r\n")
        .unwrap();
    std::fs::write(dir.join("corps"), body).unwrap();
    std::fs::write(dir.join("sig"), part(&signed, 2)).unwrap();
    good(&["--verify", "sig", "corps"], b"");

    // Relu par Pocket Mail : notre propre copie, puis une version falsifiée.
    let ring = |keys: Vec<_>| Keyring {
        pgp: vec![bob.clone()],
        pgp_known: keys,
        ..Default::default()
    };
    let own = vec![pgp::info(&bob.to_public_key()).fingerprint];
    let o = crypto::open(&sealed, &ring(vec![]), &[], &own).unwrap();
    assert_eq!(
        (text(&o).as_str(), o.security.encrypted, o.security.trust),
        ("Rendez-vous à midi", true, Trust::Known)
    );
    assert_eq!(subject(&o), "Secret");
    let o = crypto::open(
        whole.replace("midi", "minuit").as_bytes(),
        &ring(vec![]),
        &[],
        &own,
    )
    .unwrap();
    assert_eq!(o.security.trust, Trust::Invalid);

    // GnuPG → Pocket Mail, avec compression et les réglages par défaut.
    let armor = good(
        &[
            "--armor",
            "--sign",
            "--encrypt",
            "-r",
            "bob@x.fr",
            "-u",
            "alice@x.fr",
        ],
        ENTITY.as_bytes(),
    )
    .0;
    let wrap = |from: &str, armor: &[u8]| {
        let mut m = format!("From: {from}\r\nSubject: s\r\nContent-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=zz\r\n\r\n--zz\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\r\n--zz\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
        m.extend_from_slice(armor);
        m.extend_from_slice(b"\r\n--zz--\r\n");
        m
    };
    let known = |k: &ContactKey, verified| {
        vec![ContactKey {
            verified,
            ..k.clone()
        }]
    };
    let key = contact(&info, "alice@x.fr", String::new());
    let trust = |from: &str, keys: Vec<_>, known: &[ContactKey]| {
        let o = crypto::open(&wrap(from, &armor), &ring(keys), known, &own).unwrap();
        assert_eq!(text(&o), "Rendez-vous à midi");
        o.security.trust
    };
    assert_eq!(trust("alice@x.fr", vec![], &[]), Trust::Unknown);
    assert_eq!(trust("alice@x.fr", vec![alice.clone()], &[]), Trust::New);
    assert_eq!(
        trust("alice@x.fr", vec![alice.clone()], &known(&key, false)),
        Trust::Known
    );
    assert_eq!(
        trust("alice@x.fr", vec![alice.clone()], &known(&key, true)),
        Trust::Verified
    );
    assert_eq!(
        trust("patron@x.fr", vec![alice.clone()], &known(&key, true)),
        Trust::Mismatch
    );
    let other = ContactKey {
        fingerprint: "AUTRE".into(),
        ..key
    };
    assert_eq!(
        trust("alice@x.fr", vec![alice.clone()], &[other]),
        Trust::Changed
    );

    // Bloc chiffré directement dans le texte, à l'ancienne.
    let mut inline = b"From: alice@x.fr\r\nContent-Type: text/plain\r\n\r\n".to_vec();
    inline.extend(
        good(
            &["--armor", "--encrypt", "-r", "bob@x.fr"],
            "Salut à tous".as_bytes(),
        )
        .0,
    );
    let o = crypto::open(&inline, &ring(vec![]), &[], &[]).unwrap();
    assert_eq!(
        (text(&o).as_str(), o.security.trust),
        ("Salut à tous", Trust::None)
    );

    // Sans la bonne clé, ou abîmé : une explication, jamais de texte.
    let closed = crypto::open(&wrap("alice@x.fr", &armor), &Keyring::default(), &[], &[]).unwrap();
    assert!(closed.raw.is_none() && closed.security.encrypted && closed.security.error.is_some());
    let binary = good(&["--dearmor"], &armor).0;
    let mut hurt = binary.clone();
    let n = hurt.len() - 30;
    hurt[n] ^= 1;
    let hurt = String::from_utf8(good(&["--enarmor"], &hurt).0)
        .unwrap()
        .replace("ARMORED FILE", "MESSAGE");
    let o = crypto::open(
        &wrap("alice@x.fr", hurt.as_bytes()),
        &ring(vec![]),
        &[],
        &[],
    )
    .unwrap();
    assert!(
        o.raw.is_none() && o.security.error.is_some(),
        "{:?}",
        o.security
    );

    // La clé offerte par l'en-tête Autocrypt suffit pour vérifier et pour répondre.
    let mut offer = crypto::autocrypt_header("bob@x.fr", &bob.to_public_key()).unwrap();
    offer.extend_from_slice(&signed);
    let o = crypto::open(&offer, &Keyring::default(), &[], &[]).unwrap();
    assert_eq!(o.security.trust, Trust::New);
    assert_eq!(o.found.unwrap().0.emails, ["bob@x.fr"]);
    let forged = String::from_utf8(offer)
        .unwrap()
        .replace("From: Bob <bob@x.fr>", "From: Eve <eve@x.fr>");
    assert!(
        crypto::open(forged.as_bytes(), &Keyring::default(), &[], &[])
            .unwrap()
            .found
            .is_none()
    );

    // Clé privée : passage de GnuPG à Pocket Mail, et retour avec un mot de passe.
    let secret = ok(
        dir,
        "gpg",
        &[
            "--batch",
            "--pinentry-mode",
            "loopback",
            "--passphrase",
            "",
            "--armor",
            "--export-secret-keys",
            "alice@x.fr",
        ],
        b"",
    );
    let imported = pgp::import_secret(&secret, "").unwrap();
    let mail = Keyring {
        pgp: vec![pgp::secret(&imported).unwrap()],
        ..Default::default()
    };
    assert_eq!(
        text(&crypto::open(&sealed, &mail, &[], &[]).unwrap()),
        "Rendez-vous à midi"
    );
    let backup = pgp::export_secret(&imported, "phrase de passe").unwrap();
    assert!(pgp::import_secret(backup.as_bytes(), "mauvaise").is_err());
    assert!(pgp::import_secret(backup.as_bytes(), "phrase de passe").is_ok());
    let fresh = tempfile::tempdir().unwrap();
    ok(
        fresh.path(),
        "gpg",
        &[
            "--batch",
            "--pinentry-mode",
            "loopback",
            "--passphrase",
            "phrase de passe",
            "--import",
        ],
        backup.as_bytes(),
    );
    let _ = Command::new("gpgconf")
        .args(["--kill", "all"])
        .env("GNUPGHOME", dir)
        .status();
    let _ = Command::new("gpgconf")
        .args(["--kill", "all"])
        .env("GNUPGHOME", fresh.path())
        .status();
}

#[test]
fn smime_with_openssl() {
    if !live() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let ssl = |args: &[&str], input: &[u8]| ok(dir, "openssl", args, input);
    ssl(
        &[
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "30",
            "-subj",
            "/CN=Autorite",
            "-keyout",
            "ca.key",
            "-out",
            "ca.pem",
        ],
        b"",
    );
    let person = |name: &str, kind: &[&str]| {
        std::fs::write(dir.join("ext"), format!("subjectAltName=email:{name}@x.fr\nkeyUsage=digitalSignature,keyEncipherment\nsubjectKeyIdentifier=hash\n")).unwrap();
        let (key, csr, pem) = (
            format!("{name}.key"),
            format!("{name}.csr"),
            format!("{name}.pem"),
        );
        let mut req = vec![
            "req", "-new", "-nodes", "-subj", "/CN=x", "-keyout", &key, "-out", &csr, "-newkey",
        ];
        req.extend(kind);
        ssl(&req, b"");
        ssl(
            &[
                "x509",
                "-req",
                "-in",
                &csr,
                "-CA",
                "ca.pem",
                "-CAkey",
                "ca.key",
                "-CAcreateserial",
                "-days",
                "20",
                "-extfile",
                "ext",
                "-out",
                &pem,
            ],
            b"",
        );
    };
    person("bob", &["rsa:2048"]);
    person("alice", &["rsa:3072"]);
    person("eve", &["ec", "-pkeyopt", "ec_paramgen_curve:P-256"]);
    let p12 = |name: &str, extra: &[&str]| {
        let (key, pem) = (format!("{name}.key"), format!("{name}.pem"));
        let mut a = vec![
            "pkcs12",
            "-export",
            "-inkey",
            &key,
            "-in",
            &pem,
            "-certfile",
            "ca.pem",
            "-passout",
            "pass:secret",
        ];
        a.extend(extra);
        ssl(&a, b"")
    };
    let store = p12("bob", &[]);
    assert!(smime::Identity::import(&store, "faux").is_err());
    let bob = smime::Identity::import(&store, "secret").unwrap();
    // Ancien chiffrement des fichiers .p12, encore courant chez les autorités.
    let alice = smime::Identity::import(&p12("alice", &["-legacy"]), "secret").unwrap();
    let info = smime::info(&bob.certificate().unwrap()).unwrap();
    assert_eq!(
        (
            info.emails.as_slice(),
            info.issuer.as_str(),
            info.can_encrypt
        ),
        (&["bob@x.fr".to_string()][..], "Autorite", true)
    );

    let to = vec![alice.certificate().unwrap(), bob.certificate().unwrap()];
    let lock = Lock::Smime { me: &bob, to };
    let write = |name: &str, data: &[u8]| std::fs::write(dir.join(name), data).unwrap();

    // Pocket Mail → OpenSSL : signé, puis chiffré et signé.
    let signed = crypto::protect(PLAIN.as_bytes(), Protect::Sign, &lock, "abc").unwrap();
    write("signe.eml", &signed);
    let out = ssl(
        &[
            "cms",
            "-verify",
            "-in",
            "signe.eml",
            "-CAfile",
            "ca.pem",
            "-purpose",
            "any",
        ],
        b"",
    );
    assert!(String::from_utf8(out).unwrap().contains("Rendez-vous"));
    let sealed = crypto::protect(PLAIN.as_bytes(), Protect::Encrypt, &lock, "abc").unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains("Rendez-vous"));
    write("chiffre.eml", &sealed);
    let inner = ssl(
        &[
            "cms",
            "-decrypt",
            "-in",
            "chiffre.eml",
            "-recip",
            "alice.pem",
            "-inkey",
            "alice.key",
        ],
        b"",
    );
    write("dedans.eml", &inner);
    ssl(
        &[
            "cms",
            "-verify",
            "-in",
            "dedans.eml",
            "-CAfile",
            "ca.pem",
            "-purpose",
            "any",
        ],
        b"",
    );

    // Relu par Pocket Mail.
    let ring = Keyring {
        smime: vec![alice],
        ..Default::default()
    };
    let o = crypto::open(&sealed, &ring, &[], &[]).unwrap();
    assert_eq!(
        (text(&o).as_str(), o.security.encrypted, o.security.trust),
        ("Rendez-vous à midi", true, Trust::New)
    );
    assert_eq!(o.found.unwrap().0.fingerprint, info.fingerprint);
    let cert = contact(&info, "bob@x.fr", String::new());
    assert_eq!(cert.scheme, Scheme::Smime);
    let trust = |raw: &[u8]| {
        crypto::open(raw, &ring, std::slice::from_ref(&cert), &[])
            .unwrap()
            .security
            .trust
    };
    assert_eq!(trust(&signed), Trust::Known);
    let whole = String::from_utf8(signed).unwrap();
    assert_eq!(
        trust(whole.replace("midi", "minuit").as_bytes()),
        Trust::Invalid
    );
    assert_eq!(
        trust(whole.replace("bob@x.fr", "patron@x.fr").as_bytes()),
        Trust::Mismatch
    );

    // OpenSSL → Pocket Mail : signatures jointe et enveloppante, longueurs indéfinies, RSA-PSS, ECDSA.
    write("corps", ENTITY.as_bytes());
    let from = |name: &str, args: &[&str]| {
        let (key, pem) = (format!("{name}.key"), format!("{name}.pem"));
        let mut a = vec![
            "cms", "-sign", "-in", "corps", "-signer", &pem, "-inkey", &key, "-binary",
        ];
        a.extend(args);
        let mut m = format!("From: {name}@x.fr\n").into_bytes();
        m.extend(ssl(&a, b""));
        m
    };
    for (name, args) in [
        ("bob", &[][..]),
        ("bob", &["-stream", "-md", "sha512"]),
        ("bob", &["-nodetach"]),
        ("bob", &["-nodetach", "-stream"]),
        ("bob", &["-nodetach", "-noattr"]),
        ("bob", &["-keyid"]),
        ("bob", &["-keyopt", "rsa_padding_mode:pss"]),
        ("eve", &[]),
    ] {
        let o = crypto::open(&from(name, args), &ring, &[], &[]).unwrap();
        assert_eq!(
            (text(&o).as_str(), o.security.trust),
            ("Rendez-vous à midi", Trust::New),
            "{name} {args:?}"
        );
    }
    let weak = crypto::open(&from("bob", &["-md", "sha1"]), &ring, &[], &[]).unwrap();
    assert_eq!(weak.security.trust, Trust::Invalid);

    for args in [
        &["-aes256"][..],
        &["-aes128", "-stream"],
        &["-des3"],
        &["-aes256", "-keyid"],
        &["-aes256", "-keyopt", "rsa_padding_mode:oaep"],
        &[
            "-aes256",
            "-keyopt",
            "rsa_padding_mode:oaep",
            "-keyopt",
            "rsa_oaep_md:sha256",
        ],
    ] {
        let mut a = vec![
            "cms",
            "-encrypt",
            "-in",
            "corps",
            "-binary",
            "-recip",
            "alice.pem",
        ];
        a.extend(args);
        let mut m = b"From: bob@x.fr\n".to_vec();
        m.extend(ssl(&a, b""));
        let o = crypto::open(&m, &ring, &[], &[]).unwrap();
        assert_eq!(
            (text(&o).as_str(), o.security.trust),
            ("Rendez-vous à midi", Trust::None),
            "{args:?}"
        );
    }
    let closed = crypto::open(&sealed, &Keyring::default(), &[], &[]).unwrap();
    assert!(closed.raw.is_none() && closed.security.error.is_some());
}

/// Certificats à courbe elliptique, AES-GCM, usage prévu, dates et autorité.
#[test]
fn smime_certificates_with_openssl() {
    if !live() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let ssl = |args: &[&str], input: &[u8]| ok(dir, "openssl", args, input);
    let write = |name: &str, data: &[u8]| std::fs::write(dir.join(name), data).unwrap();
    for ca in ["ca", "autre"] {
        let (key, pem, der) = (
            format!("{ca}.key"),
            format!("{ca}.pem"),
            format!("{ca}.der"),
        );
        let subject = format!("/CN={ca}");
        ssl(
            &[
                "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "30", "-subj", &subject,
                "-keyout", &key, "-out", &pem,
            ],
            b"",
        );
        ssl(&["x509", "-in", &pem, "-outform", "DER", "-out", &der], b"");
    }
    write("ca.cnf", b"[ca]\ndefault_ca=c\n[c]\ndatabase=index.txt\nnew_certs_dir=.\nserial=serial\ndefault_md=sha256\npolicy=p\ncertificate=ca.pem\nprivate_key=ca.key\nunique_subject=no\n[p]\ncommonName=supplied\n");
    write("index.txt", b"");
    write("serial", b"1000\n");
    // `openssl ca` accepte une date de début, contrairement aux anciens `openssl x509`.
    let person = |name: &str, kind: &[&str], purpose: &str, start: &str| {
        write(
            "ext",
            format!("subjectAltName=email:{name}@x.fr\nkeyUsage=digitalSignature,keyEncipherment,keyAgreement\nextendedKeyUsage={purpose}\nsubjectKeyIdentifier=hash\n").as_bytes(),
        );
        let (key, csr, pem) = (
            format!("{name}.key"),
            format!("{name}.csr"),
            format!("{name}.pem"),
        );
        let mut req = vec![
            "req", "-new", "-nodes", "-subj", "/CN=x", "-keyout", &key, "-out", &csr, "-newkey",
        ];
        req.extend(kind);
        ssl(&req, b"");
        ssl(
            &[
                "ca",
                "-batch",
                "-notext",
                "-config",
                "ca.cnf",
                "-startdate",
                start,
                "-enddate",
                "20491231235959Z",
                "-in",
                &csr,
                "-out",
                &pem,
                "-extfile",
                "ext",
            ],
            b"",
        );
        let store = ssl(
            &[
                "pkcs12",
                "-export",
                "-inkey",
                &key,
                "-in",
                &pem,
                "-certfile",
                "ca.pem",
                "-passout",
                "pass:secret",
            ],
            b"",
        );
        smime::Identity::import(&store, "secret").unwrap()
    };
    let (past, mail) = ("20200101000000Z", "emailProtection");
    let p256 = &["ec", "-pkeyopt", "ec_paramgen_curve:P-256"];
    let p384 = &["ec", "-pkeyopt", "ec_paramgen_curve:P-384"];
    let rsa = person("rsa", &["rsa:2048"], mail, past);
    let small = person("p256", p256, mail, past);
    let large = person("p384", p384, mail, past);
    let web = person("web", p256, "serverAuth", past);
    let early = person("futur", p256, mail, "20400101000000Z");
    let der = |i: &smime::Identity| i.certificate().unwrap();
    for (i, expected) in [
        (&rsa, true),
        (&small, true),
        (&large, true),
        (&web, false),
        (&early, false),
    ] {
        assert_eq!(smime::info(&der(i)).unwrap().can_encrypt, expected);
    }

    let root = |name: &str| -> Option<Arc<dyn crypto::issuers::Issuers>> {
        let ca = std::fs::read(dir.join(format!("{name}.der"))).unwrap();
        Some(Arc::new(Roots::new(&[ca])))
    };
    let judge = |raw: &[u8], ca: &str| {
        let ring = Keyring {
            issuers: root(ca),
            ..Default::default()
        };
        let o = crypto::open(raw, &ring, &[], &[]).unwrap();
        let s = o.security;
        assert!(s.error.is_none(), "{s:?}");
        (s.trust, s.authority)
    };
    let everyone = || vec![der(&rsa), der(&small), der(&large)];
    let mut sealed = vec![];
    for (name, me) in [("rsa", &rsa), ("p256", &small), ("p384", &large)] {
        let plain = PLAIN.replace("bob@x.fr", &format!("{name}@x.fr"));
        let lock = Lock::Smime { me, to: everyone() };
        // Pocket Mail → OpenSSL, signature : usage « courrier » exigé, chaîne vérifiée.
        let signed = crypto::protect(plain.as_bytes(), Protect::Sign, &lock, "abc").unwrap();
        write("signe.eml", &signed);
        ssl(
            &[
                "cms",
                "-verify",
                "-in",
                "signe.eml",
                "-CAfile",
                "ca.pem",
                "-purpose",
                "smimesign",
            ],
            b"",
        );
        let shown = ssl(
            &["cms", "-cmsout", "-print", "-noout", "-in", "signe.eml"],
            b"",
        );
        let shown = String::from_utf8_lossy(&shown);
        assert!(shown.contains("S/MIME Capabilities") && shown.contains("aes-256-cbc"));
        assert_eq!(judge(&signed, "ca"), (Trust::New, Authority::Recognized));
        assert_eq!(judge(&signed, "autre"), (Trust::New, Authority::Unknown));
        let whole = String::from_utf8(signed).unwrap();
        assert_eq!(
            judge(whole.replace("midi", "minuit").as_bytes(), "ca"),
            (Trust::Invalid, Authority::Unchecked)
        );
        // Pocket Mail → OpenSSL, chiffré pour les trois.
        sealed = crypto::protect(plain.as_bytes(), Protect::Encrypt, &lock, "abc").unwrap();
        // Outlook ne lirait pas un objet chiffré.
        assert!(String::from_utf8_lossy(&sealed).contains("Subject: Secret"));
        write("chiffre.eml", &sealed);
        for to in ["rsa", "p256", "p384"] {
            let (pem, key) = (format!("{to}.pem"), format!("{to}.key"));
            let inner = ssl(
                &[
                    "cms",
                    "-decrypt",
                    "-in",
                    "chiffre.eml",
                    "-recip",
                    &pem,
                    "-inkey",
                    &key,
                ],
                b"",
            );
            assert!(String::from_utf8_lossy(&inner).contains("Rendez-vous"));
        }
    }
    for (me, trust) in [(&web, Trust::Purpose), (&early, Trust::Expired)] {
        let name = smime::info(&der(me)).unwrap().emails.remove(0);
        let plain = PLAIN.replace("bob@x.fr", &name);
        let lock = Lock::Smime { me, to: vec![] };
        let signed = crypto::protect(plain.as_bytes(), Protect::Sign, &lock, "abc").unwrap();
        assert_eq!(judge(&signed, "ca"), (trust, Authority::Unchecked));
        let lock = Lock::Smime {
            me: &rsa,
            to: vec![der(me)],
        };
        assert!(crypto::protect(plain.as_bytes(), Protect::Encrypt, &lock, "abc").is_err());
    }

    // OpenSSL → Pocket Mail : tous les chiffrements usuels, pour chaque sorte de clé.
    write("corps", ENTITY.as_bytes());
    for (name, me) in [("rsa", rsa), ("p256", small), ("p384", large)] {
        let ring = Keyring {
            smime: vec![me],
            ..Default::default()
        };
        assert_eq!(
            text(&crypto::open(&sealed, &ring, &[], &[]).unwrap()),
            "Rendez-vous à midi"
        );
        let pem = format!("{name}.pem");
        let mut all = vec![
            vec!["-aes256"],
            vec!["-aes128", "-keyid"],
            vec!["-aes-256-gcm"],
            vec!["-aes-128-gcm", "-stream"],
        ];
        if name != "rsa" {
            all.push(vec!["-aes256", "-keyopt", "ecdh_kdf_md:sha256"]);
            all.push(vec!["-aes192", "-keyopt", "ecdh_kdf_md:sha512"]);
        }
        for args in all {
            let mut a = vec![
                "cms", "-encrypt", "-in", "corps", "-binary", "-outform", "DER", "-recip", &pem,
            ];
            a.extend(&args);
            let der = ssl(&a, b"");
            let mail = |der: &[u8]| {
                use base64::Engine;
                let body = base64::prelude::BASE64_STANDARD.encode(der);
                format!(
                    "From: bob@x.fr\r\nContent-Type: application/pkcs7-mime; name=smime.p7m\r\nContent-Transfer-Encoding: base64\r\n\r\n{body}\r\n"
                )
            };
            let o = crypto::open(mail(&der).as_bytes(), &ring, &[], &[]).unwrap();
            assert_eq!(text(&o), "Rendez-vous à midi", "{name} {args:?}");
            // Avec GCM, un seul bit changé dans le texte chiffré ou le sceau suffit à tout refuser.
            if args[0].ends_with("gcm") {
                let n = der.len();
                for at in [n - 30, n - 8] {
                    let mut hurt = der.clone();
                    hurt[at] ^= 1;
                    let o = crypto::open(mail(&hurt).as_bytes(), &ring, &[], &[]).unwrap();
                    assert!(
                        o.raw.is_none() && o.security.error.is_some(),
                        "{args:?} {at}"
                    );
                }
            }
        }
    }
}
