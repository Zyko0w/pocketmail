//! Tests contre un vrai serveur IMAP. Lancés si `POCKETMAIL_LIVE=1` :
//!   core/tests/dovecot.sh start /tmp/dove && POCKETMAIL_LIVE=1 cargo test --test live
#![expect(clippy::unwrap_used, reason = "tests")]

use std::{sync::Arc, time::Duration};

use pocketmail_core::{
    Error, MailService,
    compose::{Draft, File},
    mcp::Mcp,
    model::*,
    rules::{Action, Condition, Field, Op, Rule},
    secrets::MemoryStore,
    watch::{Event, watch},
};
use rmcp::{ServiceExt, model::CallToolRequestParams};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::{Mutex, mpsc},
};

type Outbox = Arc<Mutex<Vec<(Vec<String>, String)>>>;

/// SMTP minimal : accepte tout et conserve les messages.
async fn smtp() -> (u16, Outbox) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let out: Outbox = Arc::default();
    let sink = out.clone();
    tokio::spawn(async move {
        loop {
            let (s, _) = l.accept().await.unwrap();
            let sink = sink.clone();
            tokio::spawn(async move {
                let mut s = BufReader::new(s);
                s.write_all(b"220 test\r\n").await.unwrap();
                let (mut rcpt, mut line) = (vec![], String::new());
                loop {
                    line.clear();
                    if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let up = line.to_uppercase();
                    let reply: &[u8] = if up.starts_with("EHLO") {
                        b"250-test\r\n250 AUTH PLAIN LOGIN\r\n"
                    } else if up.starts_with("AUTH") {
                        b"235 ok\r\n"
                    } else if up.starts_with("RCPT") {
                        rcpt.push(line.trim().to_string());
                        b"250 ok\r\n"
                    } else if up.starts_with("DATA") {
                        s.write_all(b"354 go\r\n").await.unwrap();
                        let mut body = String::new();
                        while !body.ends_with("\r\n.\r\n") {
                            s.read_line(&mut body).await.unwrap();
                        }
                        sink.lock().await.push((std::mem::take(&mut rcpt), body));
                        b"250 ok\r\n"
                    } else {
                        b"250 ok\r\n"
                    };
                    s.write_all(reply).await.unwrap();
                }
            });
        }
    });
    (port, out)
}

/// Dépose un message directement par IMAP, comme le ferait un serveur de réception.
async fn deliver(user: &str, pass: &str, raw: &str) {
    let mut s = TcpStream::connect("127.0.0.1:11143").await.unwrap();
    let raw = raw.replace("\r\n", "\n").replace('\n', "\r\n");
    s.write_all(
        format!(
            "a LOGIN {user} {pass}\r\nb APPEND INBOX {{{}}}\r\n",
            raw.len()
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut buf = vec![0; 8192];
    let mut seen = String::new();
    while !seen.contains("\n+ ") {
        let n = s.read(&mut buf).await.unwrap();
        seen.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    s.write_all(raw.as_bytes()).await.unwrap();
    s.write_all(b"\r\n").await.unwrap();
    while !seen.contains("\nb OK") {
        let n = s.read(&mut buf).await.unwrap();
        assert!(n > 0, "{seen}");
        seen.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
}

fn mail(from: &str, subject: &str, minute: u32, body: &str) -> String {
    format!(
        "From: {from}\nTo: alice@test.fr\nSubject: {subject}\nDate: Thu, 24 Dec 2026 10:{minute:02}:00 +0000\nMessage-ID: <{subject}-{minute}@x>\nContent-Type: text/plain; charset=utf-8\n\n{body}\n"
    )
}

fn account(user: &str, smtp: u16, port: u16, security: Security) -> Account {
    serde_json::from_value(serde_json::json!({
        "id": "", "email": user, "name": "Test", "username": user, "auth": "password",
        "imap": {"host": "localhost", "port": port, "security": security},
        "smtp": {"host": "localhost", "port": smtp, "security": "none"},
    }))
    .unwrap()
}

async fn list(s: &MailService, sources: &[Source], q: Query, n: usize) -> Page {
    let p = s.list(sources.to_vec(), None, q, n).await.unwrap();
    assert!(p.errors.is_empty(), "{:?}", p.errors);
    p
}

fn subjects(p: &Page) -> Vec<&str> {
    p.rows.iter().map(|r| r.subject.as_str()).collect()
}

fn at(r: &Row) -> MsgRef {
    MsgRef {
        account: r.account.clone(),
        folder: r.folder.clone(),
        uid: r.uid,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn full_scenario() {
    if std::env::var_os("POCKETMAIL_LIVE").is_none() {
        eprintln!("ignoré : POCKETMAIL_LIVE absent");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("config.json");
    let s = Arc::new(MailService::open(&cfg, Arc::new(MemoryStore::default())).unwrap());
    let (port, outbox) = smtp().await;

    // Comptes : mauvais mot de passe refusé, puis TLS et STARTTLS.
    let bad = s
        .add_password_account(
            account("alice@test.fr", port, 11993, Security::Tls),
            "faux".into(),
        )
        .await;
    assert!(matches!(bad, Err(Error::Auth { .. })), "{bad:?}");
    let a = s
        .add_password_account(
            account("alice@test.fr", port, 11993, Security::Tls),
            "secret-a".into(),
        )
        .await
        .unwrap();
    let b = s
        .add_password_account(
            account("bob@test.fr", port, 11143, Security::Starttls),
            "secret-b".into(),
        )
        .await
        .unwrap();
    assert!(!std::fs::read_to_string(&cfg).unwrap().contains("secret-a"));

    // Boîtes : 7 messages chez Alice, 3 chez Bob, dates entrelacées.
    for i in 0..7 {
        deliver(
            "alice@test.fr",
            "secret-a",
            &mail("Zoé <zoe@x.fr>", &format!("A{i}"), i * 2, "corps été"),
        )
        .await;
    }
    for i in 0..3 {
        deliver(
            "bob@test.fr",
            "secret-b",
            &mail("Léo <leo@x.fr>", &format!("B{i}"), i * 4 + 1, "corps"),
        )
        .await;
    }
    let src = |a: &Account| Source {
        account: a.id.clone(),
        folder: "INBOX".into(),
    };
    let both = [src(&a), src(&b)];

    // Boîte unifiée paginée : ordre global, aucun doublon, aucun manque.
    let mut got = vec![];
    let mut page = list(&s, &both, Query::default(), 3).await;
    loop {
        got.extend(subjects(&page).into_iter().map(str::to_string));
        let Some(n) = page.next.clone() else { break };
        page = s.list(vec![], Some(n), Query::default(), 3).await.unwrap();
    }
    assert_eq!(
        got,
        ["A6", "A5", "B2", "A4", "A3", "B1", "A2", "A1", "B0", "A0"]
    );

    // Recherches : texte, accents (littéral UTF-8), expression régulière.
    let find = |q: Query| {
        let s = s.clone();
        let both = both.clone();
        async move { list(&s, &both, q, 50).await }
    };
    assert_eq!(
        find(Query {
            from: "leo".into(),
            ..Default::default()
        })
        .await
        .rows
        .len(),
        3
    );
    assert_eq!(
        find(Query {
            text: "été".into(),
            ..Default::default()
        })
        .await
        .rows
        .len(),
        7
    );
    assert_eq!(
        subjects(
            &find(Query {
                regex: "^[AB]2$".into(),
                ..Default::default()
            })
            .await
        ),
        ["B2", "A2"]
    );

    // Lire ne marque pas comme lu ; le marquage, si, et une étiquette tient.
    let first = list(&s, &both[..1], Query::default(), 1)
        .await
        .rows
        .remove(0);
    let view = s.message(&at(&first), false).await.unwrap();
    assert!(view.text.contains("corps été") && !view.row.seen);
    s.mark(&[at(&first)], "seen", true).await.unwrap();
    s.mark(&[at(&first)], "$label1", true).await.unwrap();
    let r = list(&s, &both[..1], Query::default(), 1)
        .await
        .rows
        .remove(0);
    assert!(r.seen && r.tags == ["$label1"]);
    assert_eq!(
        find(Query {
            unread: true,
            ..Default::default()
        })
        .await
        .rows
        .len(),
        9
    );

    // Dossiers accentués, déplacement, suppression protégée.
    let dossier = s.create_folder(&a.id, None, "Reçus & été").await.unwrap();
    s.move_messages(&[at(&first)], &dossier).await.unwrap();
    let folders = s.folders(&a.id, true).await.unwrap();
    let f = folders.iter().find(|f| f.path == dossier).unwrap();
    assert_eq!(
        (f.segments.join("/").as_str(), f.total, f.unread),
        ("Reçus & été", 1, 0)
    );
    assert_eq!(
        folders
            .iter()
            .find(|f| f.role == Some(Role::Inbox))
            .unwrap()
            .unread,
        6
    );
    assert!(
        s.delete_folder(&a.id, &dossier).await.is_err(),
        "dossier non vide"
    );
    assert!(
        s.message(&at(&first), false).await.is_err(),
        "l'ancien UID n'existe plus"
    );
    let top = list(&s, &both[..1], Query::default(), 1)
        .await
        .rows
        .remove(0);
    assert!(matches!(s.purge(&[at(&top)]).await, Err(Error::Denied(_))));
    s.move_to_role(&[at(&top)], Role::Trash).await.unwrap();
    assert_eq!(s.empty(&a.id, Role::Trash).await.unwrap(), 1);

    // « Tout marquer comme lu » : le dossier entier, et lui seul.
    let unread = |f: Vec<Folder>| {
        f.iter()
            .find(|f| f.role == Some(Role::Inbox))
            .unwrap()
            .unread
    };
    let before = unread(s.folders(&b.id, true).await.unwrap());
    let left = unread(s.folders(&a.id, true).await.unwrap());
    assert!(left > 1);
    assert_eq!(s.read_all(&both[..1]).await.unwrap(), left as usize);
    assert_eq!(unread(s.folders(&a.id, true).await.unwrap()), 0);
    assert_eq!(unread(s.folders(&b.id, true).await.unwrap()), before);
    assert_eq!(s.read_all(&both[..1]).await.unwrap(), 0);

    // Message lourd : seules les parties affichables sont chargées ; la pièce jointe suit à la demande.
    let blob = "QUJD".repeat(200_000);
    deliver("alice@test.fr", "secret-a", &format!(
        "From: z@x.fr\nSubject: lourd\nDate: Thu, 24 Dec 2026 11:00:00 +0000\nMIME-Version: 1.0\nContent-Type: multipart/mixed; boundary=B\n\n--B\nContent-Type: multipart/alternative; boundary=C\n\n--C\nContent-Type: text/plain; charset=utf-8\nContent-Transfer-Encoding: quoted-printable\n\nd=C3=A9but\n--C\nContent-Type: text/html; charset=utf-8\n\n<b>gras</b><script>x</script>\n--C--\n--B\nContent-Type: application/zip; name=\"=?UTF-8?Q?=C3=A9t=C3=A9.zip?=\"\nContent-Disposition: attachment\nContent-Transfer-Encoding: base64\n\n{blob}\n--B--\n")).await;
    let big = list(&s, &both[..1], Query::default(), 1)
        .await
        .rows
        .remove(0);
    let v = s.message(&at(&big), false).await.unwrap();
    assert_eq!(v.text.trim(), "début");
    assert_eq!(v.html.as_deref().map(str::trim), Some("<b>gras</b>"));
    assert_eq!(
        (
            v.attachments[0].name.as_str(),
            v.attachments[0].part.as_str()
        ),
        ("été.zip", "2")
    );
    assert_eq!(s.attachment(&at(&big), "2").await.unwrap().len(), 600_000);

    // Brouillon remplacé, puis envoi : copie dans Envoyés, brouillon effacé, copie cachée invisible.
    let who = |e: &str| {
        vec![Person {
            name: String::new(),
            email: e.into(),
        }]
    };
    let mut d = Draft {
        account: a.id.clone(),
        to: who("bob@test.fr"),
        bcc: who("cache@test.fr"),
        subject: "Réponse".into(),
        html: "<p>Bonjour</p>".into(),
        replied: Some(at(&big)),
        ..Default::default()
    };
    d.draft = Some(s.save_draft(&d, vec![]).await.unwrap());
    d.draft = Some(s.save_draft(&d, vec![]).await.unwrap());
    let in_role = |role| {
        let (s, id) = (s.clone(), a.id.clone());
        async move {
            let folder = s.role(&id, role).await.unwrap().unwrap();
            list(
                &s,
                &[Source {
                    account: id,
                    folder,
                }],
                Query::default(),
                50,
            )
            .await
            .rows
            .len()
        }
    };
    assert_eq!(in_role(Role::Drafts).await, 1);
    let file = File {
        name: "n.txt".into(),
        mime: "text/plain".into(),
        data: b"abc".to_vec(),
    };
    assert_eq!(s.send(&d, vec![file]).await.unwrap(), None);
    assert_eq!(
        (in_role(Role::Drafts).await, in_role(Role::Sent).await),
        (0, 1)
    );
    {
        let sent = outbox.lock().await;
        assert_eq!(sent[0].0.len(), 2);
        assert!(!sent[0].1.contains("cache@test.fr") && sent[0].1.contains("n.txt"));
    }
    assert!(list(&s, &both[..1], Query::default(), 1).await.rows[0].answered);

    // Temps réel et règles : la publicité est déplacée sans notification.
    let promo = s.create_folder(&b.id, None, "Pub").await.unwrap();
    s.set_rules(vec![Rule {
        id: "1".into(),
        name: "pub".into(),
        enabled: true,
        account: Some(b.id.clone()),
        all: true,
        conditions: vec![Condition {
            field: Field::Subject,
            op: Op::Contains,
            value: "promo".into(),
        }],
        actions: vec![Action::MarkRead, Action::Move(promo.clone())],
        stop: false,
    }])
    .unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(watch(s.clone(), b.id.clone(), tx));
    let wait = async |rx: &mut mpsc::UnboundedReceiver<Event>| {
        tokio::time::timeout(Duration::from_secs(20), rx.recv())
            .await
            .unwrap()
            .unwrap()
    };
    assert!(matches!(
        wait(&mut rx).await,
        Event::Status { online: true, .. }
    ));
    tokio::time::sleep(Duration::from_millis(500)).await;
    deliver(
        "bob@test.fr",
        "secret-b",
        &mail("x@x.fr", "PROMO folle", 50, "x"),
    )
    .await;
    deliver("bob@test.fr", "secret-b", &mail("x@x.fr", "vrai", 51, "x")).await;
    loop {
        if let Event::Arrived { rows, .. } = wait(&mut rx).await {
            assert_eq!(
                rows.iter().map(|r| r.subject.as_str()).collect::<Vec<_>>(),
                ["vrai"]
            );
            break;
        }
    }
    task.abort();
    let moved = list(
        &s,
        &[Source {
            account: b.id.clone(),
            folder: promo,
        }],
        Query::default(),
        5,
    )
    .await;
    assert!(moved.rows.len() == 1 && moved.rows[0].seen);

    mcp(&s, &a, &b).await;

    // Export envoyé à soi-même : la pièce jointe reçue est importable.
    assert_eq!(
        s.mail_export(&a.id, "mot de passe long").await.unwrap(),
        None
    );
    let raw = outbox.lock().await.last().unwrap().1.clone();
    assert!(raw.contains("mes-comptes.pocketmail") && !raw.contains("secret-a"));

    // Export vers un « autre PC ».
    let blob = s.export("mot de passe long").unwrap();
    let other = MailService::open(
        dir.path().join("autre.json"),
        Arc::new(MemoryStore::default()),
    )
    .unwrap();
    assert!(matches!(
        other.import(&blob, "mauvais mot"),
        Err(Error::BadBackup)
    ));
    assert_eq!(other.import(&blob, "mot de passe long").unwrap(), 2);
    assert_eq!(other.import(&blob, "mot de passe long").unwrap(), 0);
    assert!(!other.config.get().settings.mcp.enabled);
    assert!(
        !other.folders(&a.id, true).await.unwrap().is_empty(),
        "connexion avec le mot de passe importé"
    );
}

async fn mcp(s: &Arc<MailService>, a: &Account, b: &Account) {
    let (x, y) = tokio::io::duplex(1 << 20);
    let server = Mcp::new(s.clone());
    tokio::spawn(async move { server.serve(x).await.unwrap().waiting().await });
    let client = ().serve(y).await.unwrap();
    let call = async |name: &'static str, args: serde_json::Value| {
        let mut p = CallToolRequestParams::new(name);
        p.arguments = args.as_object().cloned();
        let r = serde_json::to_value(client.call_tool(p).await.unwrap()).unwrap();
        (
            r["isError"] == true,
            r["content"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        )
    };
    assert_eq!(client.list_all_tools().await.unwrap().len(), 9);
    let allow = |m: McpSettings| {
        let mut set = s.config.get().settings;
        set.mcp = m;
        s.set_settings(set).unwrap();
    };

    // Désactivé par défaut.
    assert!(call("mail_list_accounts", serde_json::json!({})).await.0);

    // Lecture seule, compte de Bob masqué.
    allow(McpSettings {
        enabled: true,
        hidden_accounts: vec![b.id.clone()],
        ..Default::default()
    });
    let (err, out) = call("mail_search", serde_json::json!({"limit": 2})).await;
    assert!(!err, "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["messages"].as_array().unwrap().len(), 2);
    let msg = &v["messages"][1];
    let target = serde_json::json!({"account": a.id, "folder": "INBOX", "uid": msg["uid"]});
    assert!(
        call("mail_read", target.clone())
            .await
            .1
            .contains("untrusted_body")
    );
    let hidden =
        serde_json::json!([{"source": {"account": b.id, "folder": "INBOX"}, "before": 99}])
            .to_string();
    assert!(
        call("mail_search", serde_json::json!({"cursor": hidden}))
            .await
            .0,
        "curseur forgé"
    );
    assert!(
        call("mail_list_folders", serde_json::json!({"account": b.id}))
            .await
            .0
    );
    let mv = serde_json::json!({"messages": [target], "destination": "archive"});
    assert!(call("mail_move", mv.clone()).await.0, "tri non autorisé");

    // Tri autorisé, envoi toujours refusé, brouillon seulement.
    allow(McpSettings {
        enabled: true,
        organize: true,
        send: McpSend::Drafts,
        ..Default::default()
    });
    let (err, out) = call("mail_move", mv).await;
    assert!(!err, "{out}");
    let w = serde_json::json!({"account": a.id, "to": ["bob@test.fr"], "subject": "x", "body": "<b>a</b>"});
    assert!(call("mail_send", w.clone()).await.0);
    assert!(!call("mail_create_draft", w).await.0);
}

/// Sans réseau : le bouton Google passe en premier dès qu'une inscription existe.
#[tokio::test]
async fn google_button_comes_first_once_registered() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::default());
    let s = MailService::open(dir.path().join("c.json"), store).unwrap();
    let mut settings = s.config.get().settings;
    settings.google_client_id = "id.apps.googleusercontent.com".into();
    s.set_settings(settings).unwrap();
    let p = s.discover("moi@gmail.com").await.unwrap();
    assert_eq!(p.auth, [AuthKind::Google, AuthKind::Password]);
    assert_eq!(p.ready, [AuthKind::Google]);
}

/// Relais que l'on peut couper, pour simuler une panne de réseau.
async fn relay() -> (u16, Arc<std::sync::atomic::AtomicBool>) {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let up = Arc::new(AtomicBool::new(true));
    let on = up.clone();
    tokio::spawn(async move {
        loop {
            let (mut a, _) = l.accept().await.unwrap();
            if !on.load(SeqCst) {
                continue;
            }
            let on = on.clone();
            tokio::spawn(async move {
                let mut b = TcpStream::connect("127.0.0.1:11993").await.unwrap();
                let cut = async {
                    while on.load(SeqCst) {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                };
                tokio::select! {
                    _ = tokio::io::copy_bidirectional(&mut a, &mut b) => {}
                    () = cut => {}
                }
            });
        }
    });
    (port, up)
}

/// Annuler, reporter, programmer, relire hors ligne : tout ce qui survit à un déplacement.
#[tokio::test(flavor = "multi_thread")]
async fn time_and_place() {
    use pocketmail_core::{later::now, rules::*};
    if std::env::var_os("POCKETMAIL_LIVE").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let open = || {
        Arc::new(
            MailService::open(dir.path().join("c.json"), secrets.clone())
                .unwrap()
                .with_store(dir.path().join("mails")),
        )
    };
    let s = open();
    let (smtp_port, outbox) = smtp().await;
    let (port, up) = relay().await;
    let add = async |user: &str, pass: &str, port| {
        let a = account(user, smtp_port, port, Security::Tls);
        s.add_password_account(a, pass.into()).await.unwrap()
    };
    let c = add("carole@test.fr", "secret-c", port).await;
    let d = add("david@test.fr", "secret-d", 11993).await;
    let put = async |subject: &str, minute| {
        let m = mail("Zoé Blin <zoe@x.fr>", subject, minute, "corps");
        deliver("carole@test.fr", "secret-c", &m).await;
    };
    let src = |a: &Account, folder: &str| Source {
        account: a.id.clone(),
        folder: folder.into(),
    };
    let inbox = src(&c, "INBOX");
    let names = async |x: &Source| {
        let p = list(&s, std::slice::from_ref(x), Query::default(), 60).await;
        subjects(&p)
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let first = async || {
        list(&s, std::slice::from_ref(&inbox), Query::default(), 60)
            .await
            .rows
            .remove(0)
    };
    for i in 0..3 {
        put(&format!("C{i}"), i).await;
    }

    // Annuler un déplacement : chaque message revient, et lui seul.
    let archive = s.create_folder(&c.id, None, "Factures").await.unwrap();
    let rows = list(&s, std::slice::from_ref(&inbox), Query::default(), 60)
        .await
        .rows;
    let old = s.move_messages(&[at(&rows[2])], &archive).await.unwrap();
    let moved = s
        .move_messages(&[at(&rows[0]), at(&rows[1])], &archive)
        .await
        .unwrap();
    assert!(names(&inbox).await.is_empty());
    assert_eq!(s.undo_move(&moved).await.unwrap(), 2);
    assert_eq!(names(&inbox).await, ["C2", "C1"]);
    assert_eq!(names(&src(&c, &archive)).await, ["C0"]);
    assert_eq!(s.undo_move(&old).await.unwrap(), 1);

    // Renommer un dossier : la règle suit. Une règle cassée n'arrête pas la réception.
    let rule = |id: &str, word: &str, to: &str| Rule {
        id: id.into(),
        name: id.into(),
        enabled: true,
        account: Some(c.id.clone()),
        all: true,
        conditions: vec![Condition {
            field: Field::Subject,
            op: Op::Contains,
            value: word.into(),
        }],
        actions: vec![Action::Move(to.into())],
        stop: false,
    };
    s.set_rules(vec![
        rule("bonne", "facture", &archive),
        rule("cassée", "perdu", "Disparu"),
    ])
    .unwrap();
    s.rename_folder(&c.id, &archive, "Compta").await.unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(watch(s.clone(), c.id.clone(), tx));
    let next = async |rx: &mut mpsc::UnboundedReceiver<Event>| {
        tokio::time::timeout(Duration::from_secs(15), rx.recv())
            .await
            .unwrap()
            .unwrap()
    };
    assert!(matches!(
        next(&mut rx).await,
        Event::Status { online: true, .. }
    ));
    tokio::time::sleep(Duration::from_millis(800)).await;
    put("facture", 10).await;
    put("perdu", 11).await;
    put("normal", 12).await;
    let (mut arrived, mut problem) = (vec![], String::new());
    while !arrived.contains(&"normal".to_string()) || problem.is_empty() {
        match next(&mut rx).await {
            Event::Arrived { rows, .. } => arrived.extend(rows.into_iter().map(|r| r.subject)),
            Event::Problem { message, .. } => problem = message,
            Event::Status {
                online, message, ..
            } => assert!(online, "{message:?}"),
            Event::Changed { .. } => {}
        }
    }
    assert!(problem.contains("Disparu"), "{problem}");
    arrived.sort();
    assert_eq!(arrived, ["normal", "perdu"]);
    assert_eq!(names(&src(&c, "Compta")).await, ["facture"]);

    // Remettre en réception un mail trié par une règle : la règle ne le reprend pas.
    let back = list(&s, &[src(&c, "Compta")], Query::default(), 5)
        .await
        .rows;
    s.move_messages(&[at(&back[0])], "INBOX").await.unwrap();
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(names(&inbox).await.contains(&"facture".to_string()));

    // Reporter : le mail quitte la réception, puis revient non lu.
    s.set_rules(vec![]).unwrap();
    let m = first().await;
    s.mark(&[at(&m)], "seen", true).await.unwrap();
    assert!(s.snooze(&[at(&m)], now() - 5).await.is_err());
    s.snooze(&[at(&m)], now() + 3600).await.unwrap();
    assert!(!names(&inbox).await.contains(&m.subject));
    assert!(s.run_due().await.is_empty());
    let id = s.config.get().later[0].id.clone();
    s.move_later(&id, now() - 1).unwrap();
    let due = s.run_due().await;
    let woken = due[0].row.clone().unwrap();
    assert!(woken.subject == m.subject && !woken.seen);
    assert!(s.config.get().later.is_empty() && s.run_due().await.is_empty());

    // Envoi programmé : parti une seule fois, copie cachée servie mais invisible.
    let who = |e: &str| {
        vec![Person {
            name: String::new(),
            email: e.into(),
        }]
    };
    let draft = |subject: &str| Draft {
        account: c.id.clone(),
        to: who("bob@test.fr"),
        bcc: who("cache@test.fr"),
        subject: subject.into(),
        html: "<p>À lundi</p>".into(),
        ..Default::default()
    };
    let item = s
        .schedule(&draft("Plus tard"), vec![], now() + 3600)
        .await
        .unwrap();
    let drafts = src(&c, &item.folder);
    let kept = list(&s, std::slice::from_ref(&drafts), Query::default(), 5)
        .await
        .rows;
    assert_eq!(
        s.message(&at(&kept[0]), false).await.unwrap().bcc[0].email,
        "cache@test.fr"
    );
    s.move_later(&item.id, now() - 1).unwrap();
    assert!(s.run_due().await[0].error.is_none());
    assert!(s.run_due().await.is_empty());
    {
        let sent = outbox.lock().await;
        assert_eq!((sent.len(), sent[0].0.len()), (1, 2));
        assert!(!sent[0].1.contains("cache@") && sent[0].1.contains("Subject: Plus tard"));
    }
    assert!(names(&drafts).await.is_empty());
    assert_eq!(names(&src(&c, "Sent")).await, ["Plus tard"]);

    // Modifier un brouillon programmé annule son départ.
    let item = s
        .schedule(&draft("Changé"), vec![], now() + 3600)
        .await
        .unwrap();
    let kept = list(&s, std::slice::from_ref(&drafts), Query::default(), 5)
        .await
        .rows;
    let mut edited = draft("Changé 2");
    edited.draft = Some(at(&kept[0]));
    s.save_draft(&edited, vec![]).await.unwrap();
    assert!(s.move_later(&item.id, now()).is_err());

    // Conversation complète : le mail reçu et notre réponse, rangée ailleurs.
    let m = first().await;
    let mut answer = draft("Re: suite");
    answer.in_reply_to = Some(m.message_id.clone());
    answer.references = vec![m.message_id.clone()];
    s.send(&answer, vec![]).await.unwrap();
    let all = s.conversation(&at(&m)).await.unwrap();
    assert_eq!(
        all.iter().map(|r| r.subject.as_str()).collect::<Vec<_>>(),
        [m.subject.as_str(), "Re: suite"]
    );

    // Vers un autre compte : copie complète, original à la corbeille.
    s.mark(&[at(&m)], "$label2", true).await.unwrap();
    s.transfer(&[at(&m)], &d.id, "INBOX").await.unwrap();
    let copy = list(&s, &[src(&d, "INBOX")], Query::default(), 5)
        .await
        .rows;
    assert_eq!(
        (copy[0].subject.clone(), copy[0].date),
        (m.subject.clone(), m.date)
    );
    assert_eq!(copy[0].tags, ["$label2"]);
    assert_eq!(names(&src(&c, "Trash")).await, [m.subject.as_str()]);

    // Ménage : l'expéditeur le plus présent en tête.
    let top = s.senders(std::slice::from_ref(&inbox)).await.unwrap();
    assert_eq!(top[0].from.email, "zoe@x.fr");
    assert_eq!(top[0].count, top[0].messages.len());
    assert!(s.suggest("bob").iter().any(|p| p.email == "bob@test.fr"));

    // Hors ligne, après redémarrage : la liste et les mails récents restent lisibles.
    tokio::time::sleep(Duration::from_millis(500)).await;
    s.prefetch(&c.id).await.unwrap();
    let online = names(&inbox).await;
    task.abort();
    up.store(false, std::sync::atomic::Ordering::SeqCst);
    let off = open();
    let cached = off.cached(std::slice::from_ref(&inbox));
    assert_eq!(
        cached.iter().map(|r| r.subject.clone()).collect::<Vec<_>>(),
        online
    );
    for r in &cached {
        assert!(
            off.message(&at(r), false)
                .await
                .unwrap()
                .text
                .contains("corps")
        );
    }
    let page = off
        .list(vec![inbox.clone()], None, Query::default(), 60)
        .await
        .unwrap();
    assert_eq!((page.rows.len(), page.errors.len()), (online.len(), 1));
    assert!(!off.folders(&c.id, true).await.unwrap().is_empty());
    assert!(off.store_usage() > 0);

    // Réserve coupée : plus rien sur le disque.
    let mut set = off.config.get().settings;
    set.keep_days = 0;
    off.set_settings(set).unwrap();
    assert_eq!(off.store_usage(), 0);
}

/// Deux Pocket Mail qui ne se connaissent pas : la clé circule, puis tout est chiffré.
#[tokio::test(flavor = "multi_thread")]
async fn encrypted_exchange() {
    use pocketmail_core::{later::now, model::*};
    if std::env::var_os("POCKETMAIL_LIVE").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (port, outbox) = smtp().await;
    let open = |n: &str| {
        let s = MailService::open(dir.path().join(n), Arc::new(MemoryStore::default())).unwrap();
        Arc::new(s.with_store(dir.path().join(format!("{n}-mails"))))
    };
    let (se, sf) = (open("erin.json"), open("fred.json"));
    let add = async |s: &MailService, user: &str, pass: &str| {
        let a = account(user, port, 11993, Security::Tls);
        s.add_password_account(a, pass.into()).await.unwrap()
    };
    let e = add(&se, "erin@test.fr", "secret-e").await;
    let f = add(&sf, "fred@test.fr", "secret-f").await;
    let who = |m: &str| {
        vec![Person {
            name: String::new(),
            email: m.into(),
        }]
    };
    let draft = |a: &Account, to: &str, text: &str, protect| Draft {
        account: a.id.clone(),
        to: who(to),
        subject: "Sujet".into(),
        html: format!("<p>{text}</p>"),
        protect,
        ..Default::default()
    };
    // Remet le dernier message envoyé dans la réception du destinataire, et l'ouvre.
    let receive = async |s: &MailService, a: &Account, pass: &str| {
        let raw = outbox.lock().await.last().unwrap().1.clone();
        let raw = raw.trim_end_matches(".\r\n").replace("\r\n..", "\r\n.");
        deliver(&a.email, pass, &raw).await;
        let inbox = Source {
            account: a.id.clone(),
            folder: "INBOX".into(),
        };
        let row = list(s, &[inbox], Query::default(), 5).await.rows.remove(0);
        (at(&row), s.message(&at(&row), false).await.unwrap(), raw)
    };
    let fail = se
        .send(&draft(&e, "fred@test.fr", "x", Protect::Encrypt), vec![])
        .await;
    assert!(
        fail.unwrap_err()
            .to_string()
            .contains("Aucune clé pour erin")
    );
    se.create_key("erin@test.fr").unwrap();
    assert!(se.create_key("erin@test.fr").is_err(), "jamais écrasée");
    let own = sf.create_key("fred@test.fr").unwrap();
    let fail = se
        .send(&draft(&e, "fred@test.fr", "x", Protect::Encrypt), vec![])
        .await;
    assert!(
        fail.unwrap_err()
            .to_string()
            .contains("pas de clé pour fred@test.fr")
    );

    // Un message ordinaire de Fred suffit à faire connaître sa clé.
    sf.send(&draft(&f, "erin@test.fr", "coucou", Protect::None), vec![])
        .await
        .unwrap();
    let (_, v, _) = receive(&se, &e, "secret-e").await;
    assert!(v.security.is_none() && v.text.contains("coucou"));
    let can = se
        .possible("erin@test.fr", &["fred@test.fr".into()])
        .unwrap();
    assert!(can.sign && can.encrypt);
    let keys = se.config.get().keys;
    assert_eq!(
        (keys.len(), keys[0].fingerprint.as_str()),
        (1, own.fingerprint.as_str())
    );

    // Chiffré, avec une pièce jointe ; lisible aussi dans nos envoyés.
    let file = || File {
        name: "plan.txt".into(),
        mime: "text/plain".into(),
        data: b"coffre au fond".to_vec(),
    };
    let secret = draft(&e, "fred@test.fr", "mot magique", Protect::Encrypt);
    let mut hidden = secret.clone();
    hidden.bcc = who("cache@test.fr");
    assert!(se.send(&hidden, vec![]).await.is_err());
    assert_eq!(se.send(&secret, vec![file()]).await.unwrap(), None);
    let (m, v, raw) = receive(&sf, &f, "secret-f").await;
    assert!(!raw.contains("magique") && !raw.contains("plan.txt"));
    let x = v.security.as_ref().unwrap();
    assert!(v.text.contains("mot magique") && x.encrypted, "{x:?}");
    assert_eq!(x.trust, Trust::New);
    let part = &v.attachments[0];
    assert_eq!(part.name, "plan.txt");
    assert_eq!(
        sf.attachment(&m, &part.part).await.unwrap(),
        b"coffre au fond"
    );
    let sent = Source {
        account: e.id.clone(),
        folder: "Sent".into(),
    };
    let mine = list(&se, &[sent], Query::default(), 5).await.rows.remove(0);
    let v = se.message(&at(&mine), false).await.unwrap();
    assert!(v.text.contains("mot magique") && v.security.unwrap().trust == Trust::Known);

    // Contrôle de vive voix : le prochain message l'affiche.
    sf.verify_contact_key("erin@test.fr", Scheme::Pgp, true)
        .unwrap();
    assert_eq!(
        sf.message(&m, false).await.unwrap().security.unwrap().trust,
        Trust::Verified
    );

    // Brouillon : chiffré sur le serveur, repris en clair, pièce jointe comprise.
    let kept = se.save_draft(&secret, vec![file()]).await.unwrap();
    let raw = String::from_utf8(se.raw(&kept).await.unwrap()).unwrap();
    assert!(!raw.contains("magique") && raw.contains("fred@test.fr"));
    let v = se.message(&kept, false).await.unwrap();
    assert!(v.text.contains("mot magique") && v.attachments[0].name == "plan.txt");

    // Programmé : le brouillon est déjà la version finale, lisible par le destinataire.
    let item = se.schedule(&secret, vec![], now() + 3600).await.unwrap();
    se.move_later(&item.id, now() - 1).unwrap();
    assert!(se.run_due().await[0].error.is_none());
    let (_, v, _) = receive(&sf, &f, "secret-f").await;
    assert!(v.text.contains("mot magique"));

    // Signé seulement : lisible par tous, vérifiable par Fred.
    se.send(&draft(&e, "fred@test.fr", "public", Protect::Sign), vec![])
        .await
        .unwrap();
    let (_, v, raw) = receive(&sf, &f, "secret-f").await;
    assert!(raw.contains("public") && !v.security.as_ref().unwrap().encrypted);
    assert_eq!(v.security.unwrap().trust, Trust::Verified);

    // Une nouvelle clé pour la même adresse est signalée, et ne remplace pas l'ancienne.
    se.remove_own_key("erin@test.fr", Scheme::Pgp).unwrap();
    let new = se.create_key("erin@test.fr").unwrap();
    se.send(
        &draft(&e, "fred@test.fr", "nouvelle", Protect::Sign),
        vec![],
    )
    .await
    .unwrap();
    let (m, v, _) = receive(&sf, &f, "secret-f").await;
    assert_eq!(v.security.unwrap().trust, Trust::Changed);
    assert_ne!(sf.config.get().keys[0].fingerprint, new.fingerprint);
    sf.accept_key(&m).await.unwrap();
    assert_eq!(sf.config.get().keys[0].fingerprint, new.fingerprint);
    assert_eq!(
        sf.message(&m, false).await.unwrap().security.unwrap().trust,
        Trust::Known
    );

    // Changer d'appareil emporte les clés.
    let blob = sf.export("mot de passe long").unwrap();
    let other = open("autre.json");
    other.import(&blob, "mot de passe long").unwrap();
    assert_eq!(other.own_keys().unwrap()[0].fingerprint, own.fingerprint);
    assert_eq!(other.config.get().keys.len(), 1);
}
