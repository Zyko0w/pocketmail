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
