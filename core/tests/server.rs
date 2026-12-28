//! Serveur IMAP hostile ou défaillant : la connexion échoue proprement, l'application continue.
#![expect(clippy::unwrap_used, reason = "tests")]

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering::SeqCst},
    },
    time::Duration,
};

use pocketmail_core::{MailService, model::*, secrets::MemoryStore, service::Mark};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

/// Répond correctement jusqu'à la commande `on`, à laquelle il envoie `poison`.
async fn server(on: &'static str, poison: Vec<u8>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (s, _) = l.accept().await.unwrap();
            let poison = poison.clone();
            tokio::spawn(async move {
                let mut s = BufReader::new(s);
                let _ = s.write_all(b"* OK pret\r\n").await;
                let mut line = String::new();
                loop {
                    line.clear();
                    if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let tag = line.split(' ').next().unwrap_or("x").to_string();
                    let up = line.to_uppercase();
                    if up.contains(on) {
                        let _ = s.write_all(&poison).await;
                    } else if up.contains("CAPABILITY") {
                        let _ = s
                            .write_all(b"* CAPABILITY IMAP4rev1 IDLE UIDPLUS\r\n")
                            .await;
                    } else if up.contains("SELECT") {
                        let _ = s
                            .write_all(
                                b"* 3 EXISTS\r\n* OK [UIDVALIDITY 1] x\r\n* OK [UIDNEXT 4] x\r\n",
                            )
                            .await;
                    }
                    if s.write_all(format!("{tag} OK fait\r\n").as_bytes())
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            });
        }
    });
    port
}

async fn attack(on: &'static str, poison: Vec<u8>) {
    let port = server(on, poison).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let config = serde_json::json!({ "accounts": [{
        "id": "a", "email": "a@x.fr", "username": "a", "auth": "password",
        "imap": {"host": "127.0.0.1", "port": port, "security": "none"},
        "smtp": {"host": "127.0.0.1", "port": 1, "security": "none"}
    }]});
    std::fs::write(&path, config.to_string()).unwrap();
    let vault = MemoryStore::default();
    use pocketmail_core::secrets::SecretStore;
    vault
        .set("account:a", r#"{"password":"x","refresh":null}"#)
        .unwrap();
    let s = MailService::open(path, Arc::new(vault)).unwrap();
    let source = Source {
        account: "a".into(),
        folder: "INBOX".into(),
    };
    let work = async {
        let _ = s.folders("a", true).await;
        let _ = s
            .list(vec![source.clone()], None, Query::default(), 20)
            .await;
        let at = MsgRef {
            account: "a".into(),
            folder: "INBOX".into(),
            uid: 1,
        };
        let _ = s.message(&at, false).await;
        let _ = s.arrivals(&source, Mark::default()).await;
    };
    tokio::time::timeout(Duration::from_secs(20), work)
        .await
        .unwrap_or_else(|_| panic!("bloqué : {on}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn poisoned_answers_only_fail_the_request() {
    let nested = |n: usize| {
        let (open, close) = ("(".repeat(n), " \"MIXED\")".repeat(n - 1));
        format!("* 1 FETCH (UID 1 BODYSTRUCTURE {open}\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1){close} RFC822.SIZE 99999999)\r\n").into_bytes()
    };
    for (on, poison) in [
        ("FETCH", nested(20_000)),
        // Juste sous la limite du filtre : l'analyseur doit tenir dans la pile.
        ("FETCH", nested(58)),
        ("FETCH", b"* 1 FETCH (UID 1 BODY[] {4294967290}\r\nx".to_vec()),
        ("FETCH", b"* 1 FETCH (UID 1 BODY[] {99999999999999999999999}\r\nx\r\n".to_vec()),
        ("LIST", [b"* LIST (".repeat(3_000), b"\r\n".to_vec()].concat()),
        ("LIST", b"* LIST () \"/\" \"\xff\xfe&AAA-&-&&&\"\r\n* LIST () \"\" \"\"\r\n* LIST () NIL {3}\r\na\r\n\r\n".to_vec()),
        ("SELECT", b"* 4294967295 EXISTS\r\n* OK [UIDNEXT 4294967295] x\r\n* OK [UIDVALIDITY 0] x\r\n".to_vec()),
        ("SELECT", b"* 18446744073709551616 EXISTS\r\n".to_vec()),
        ("SEARCH", b"* SEARCH 4294967295 0 1 1 1\r\n* ESEARCH\r\n".to_vec()),
        ("LOGIN", b"* BYE\r\n\0\0\0\xff\r\n".to_vec()),
    ] {
        attack(on, poison).await;
    }
}

/// Boîte de réception factice : version, dernier message, et coupure au prochain marquage.
#[derive(Default)]
struct Inbox {
    validity: AtomicU32,
    last: AtomicU32,
    cut: AtomicBool,
    /// Refuse la prochaine commande de ce type (1 : STORE, 2 : FETCH).
    refuse: AtomicU32,
    /// Messages remis au serveur d'envoi.
    sent: AtomicU32,
}

async fn imap(inbox: Arc<Inbox>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (s, _) = l.accept().await.unwrap();
            tokio::spawn(talk(s, inbox.clone()));
        }
    });
    port
}

async fn talk(s: TcpStream, inbox: Arc<Inbox>) {
    let mut s = BufReader::new(s);
    let _ = s.write_all(b"* OK pret\r\n").await;
    let mut line = String::new();
    loop {
        line.clear();
        if s.read_line(&mut line).await.unwrap_or(0) == 0 {
            return;
        }
        let (tag, rest) = line.trim_end().split_once(' ').unwrap();
        let last = inbox.last.load(SeqCst);
        let mut out = String::new();
        let kind = match rest {
            r if r.starts_with("UID STORE") => 1,
            r if r.starts_with("UID FETCH") => 2,
            _ => 3,
        };
        if inbox
            .refuse
            .compare_exchange(kind, 0, SeqCst, SeqCst)
            .is_ok()
        {
            let answer = format!("{tag} NO [INUSE] occupé\r\n");
            let _ = s.write_all(answer.as_bytes()).await;
            continue;
        }
        if rest.starts_with("CAPABILITY") {
            out = "* CAPABILITY IMAP4rev1 IDLE UIDPLUS\r\n".into();
        } else if rest.starts_with("LIST") {
            out = "* LIST (\\Sent) \"/\" Sent\r\n* LIST () \"/\" INBOX\r\n".into();
        } else if rest.starts_with("SELECT") {
            let v = inbox.validity.load(SeqCst);
            out = format!(
                "* {last} EXISTS\r\n* OK [UIDVALIDITY {v}] x\r\n* OK [UIDNEXT {}] x\r\n",
                last + 1
            );
        } else if let Some(q) = rest.strip_prefix("UID SEARCH ") {
            // « n:* » renvoie au moins le dernier message, comme un vrai serveur.
            let from = q
                .strip_prefix("UID ")
                .and_then(|u| u.trim_end_matches(":*").parse().ok())
                .map_or(last, |n: u32| n.min(last));
            let found: Vec<String> = (from..=last).map(|u| u.to_string()).collect();
            out = format!("* SEARCH {}\r\n", found.join(" "));
        } else if let Some(q) = rest.strip_prefix("UID FETCH ") {
            let (set, what) = q.split_once(' ').unwrap();
            for part in set.split(',') {
                let (a, b) = part.split_once(':').unwrap_or((part, part));
                for uid in a.parse::<u32>().unwrap()..=b.parse().unwrap() {
                    let mail = format!(
                        "From: zoe@x.fr\r\nSubject: n{uid}\r\nMessage-ID: <{uid}@x>\r\n\r\nSalut\r\n"
                    );
                    let name = if what.contains("HEADER.FIELDS") {
                        "BODY[HEADER.FIELDS (FROM)]"
                    } else {
                        "BODY[]"
                    };
                    out += &format!(
                        "* {uid} FETCH (UID {uid} FLAGS () RFC822.SIZE 90 {name} {{{}}}\r\n{mail})\r\n",
                        mail.len()
                    );
                }
            }
        } else if rest.starts_with("UID STORE") && inbox.cut.swap(false, SeqCst) {
            return;
        } else if rest.starts_with("APPEND") {
            // Copie dans Envoyés : refusée, sans importance ici.
            let _ = s.write_all(format!("{tag} NO non\r\n").as_bytes()).await;
            continue;
        }
        if s.write_all(format!("{out}{tag} OK fait\r\n").as_bytes())
            .await
            .is_err()
        {
            return;
        }
    }
}

/// Serveur d'envoi factice, qui compte les messages acceptés.
async fn smtp(inbox: Arc<Inbox>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (s, _) = l.accept().await.unwrap();
            let inbox = inbox.clone();
            tokio::spawn(async move {
                let mut s = BufReader::new(s);
                let _ = s.write_all(b"220 pret\r\n").await;
                let (mut line, mut data) = (String::new(), false);
                loop {
                    line.clear();
                    if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let answer: &[u8] = match line.trim_end() {
                        "." if data => {
                            data = false;
                            inbox.sent.fetch_add(1, SeqCst);
                            b"250 ok\r\n"
                        }
                        _ if data => continue,
                        "DATA" => {
                            data = true;
                            b"354 allez\r\n"
                        }
                        l if l.starts_with("EHLO") => b"250-moi\r\n250 AUTH PLAIN\r\n",
                        l if l.starts_with("AUTH") => b"235 ok\r\n",
                        "QUIT" => b"221 au revoir\r\n",
                        _ => b"250 ok\r\n",
                    };
                    let _ = s.write_all(answer).await;
                }
            });
        }
    });
    port
}

async fn open(inbox: &Arc<Inbox>, rules: serde_json::Value) -> (MailService, tempfile::TempDir) {
    use pocketmail_core::secrets::SecretStore;
    let (imap, smtp) = (imap(inbox.clone()).await, smtp(inbox.clone()).await);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let config = serde_json::json!({ "accounts": [{
        "id": "a", "email": "a@x.fr", "username": "a", "auth": "password",
        "imap": {"host": "127.0.0.1", "port": imap, "security": "none"},
        "smtp": {"host": "127.0.0.1", "port": smtp, "security": "none"}
    }], "rules": rules });
    std::fs::write(&path, config.to_string()).unwrap();
    let vault = MemoryStore::default();
    vault
        .set("account:a", r#"{"password":"x","refresh":null}"#)
        .unwrap();
    (MailService::open(path, Arc::new(vault)).unwrap(), dir)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_order_is_reported() {
    let inbox = Arc::new(Inbox::default());
    inbox.validity.store(1, SeqCst);
    inbox.last.store(3, SeqCst);
    let (s, _dir) = open(&inbox, serde_json::json!([])).await;
    let one = [MsgRef {
        account: "a".into(),
        folder: "INBOX".into(),
        uid: 3,
    }];
    inbox.refuse.store(1, SeqCst);
    let e = s.mark(&one, "seen", true).await.unwrap_err();
    assert!(e.to_string().contains("occupé"), "{e}");
    s.mark(&one, "seen", true).await.unwrap();

    // Relève refusée : les mails restent à relever, au lieu d'être sautés.
    let start = Mark {
        validity: 1,
        uid: 1,
    };
    inbox.refuse.store(2, SeqCst);
    assert!(s.arrivals(&inbox_source(), start).await.is_err());
    let new = s.arrivals(&inbox_source(), start).await.unwrap();
    assert_eq!(new.rows.len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mail_received_while_closed_is_sorted_at_startup() {
    use pocketmail_core::{secrets::SecretStore, watch};
    let inbox = Arc::new(Inbox::default());
    inbox.validity.store(1, SeqCst);
    inbox.last.store(5, SeqCst);
    let (first, dir) = open(&inbox, serde_json::json!([])).await;
    drop(first);
    let vault = Arc::new(MemoryStore::default());
    vault
        .set("account:a", r#"{"password":"x","refresh":null}"#)
        .unwrap();
    let start = || {
        MailService::open(dir.path().join("config.json"), vault.clone())
            .unwrap()
            .with_store(dir.path().join("mails"))
    };
    /// Numéros annoncés comme nouveaux dans les premiers instants.
    async fn announced(s: MailService) -> Vec<u32> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(watch::watch(Arc::new(s), "a".into(), tx));
        let mut uids = vec![];
        while let Ok(Some(e)) = tokio::time::timeout(Duration::from_secs(1), rx.recv()).await {
            if let watch::Event::Arrived { rows, .. } = e {
                uids.extend(rows.iter().map(|r| r.uid));
            }
        }
        task.abort();
        let _ = task.await;
        uids.sort_unstable();
        uids
    }
    // Tout premier lancement : l'existant n'est pas nouveau.
    assert!(announced(start()).await.is_empty());
    inbox.last.store(8, SeqCst);
    assert_eq!(announced(start()).await, [6, 7, 8]);
    assert!(announced(start()).await.is_empty());

    // Compte mis en pause : à sa reprise, rien n'est rejoué.
    let s = start();
    let mut account = s.config.account("a").unwrap();
    account.enabled = false;
    s.update_account(account.clone()).unwrap();
    inbox.last.store(9, SeqCst);
    account.enabled = true;
    s.update_account(account).unwrap();
    assert!(announced(s).await.is_empty());
}

fn inbox_source() -> Source {
    Source {
        account: "a".into(),
        folder: "INBOX".into(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mail_keeps_arriving_after_the_server_renumbers_the_folder() {
    let inbox = Arc::new(Inbox::default());
    inbox.validity.store(1, SeqCst);
    inbox.last.store(500, SeqCst);
    let (s, _dir) = open(&inbox, serde_json::json!([])).await;
    let source = inbox_source();
    // Repère enregistré par une version précédente, sans version de dossier.
    let old = Mark {
        validity: 0,
        uid: 499,
    };
    let new = s.arrivals(&source, old).await.unwrap();
    assert_eq!((new.rows.len(), new.top.uid), (1, 500));

    // Boîte restaurée : mêmes messages, numéros repartis de 1.
    inbox.validity.store(2, SeqCst);
    inbox.last.store(10, SeqCst);
    let new = s.arrivals(&source, new.top).await.unwrap();
    assert!(new.rows.is_empty(), "l'existant n'est pas nouveau");
    let expected = Mark {
        validity: 2,
        uid: 10,
    };
    assert_eq!(new.top, expected);
    inbox.last.store(11, SeqCst);
    let new = s.arrivals(&source, new.top).await.unwrap();
    assert_eq!(new.rows[0].subject, "n11");

    // Même chose pour un repère sans version, trahi par son numéro trop grand.
    let stale = Mark {
        validity: 0,
        uid: 500,
    };
    assert_eq!(s.arrivals(&source, stale).await.unwrap().top.uid, 11);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_large_burst_is_handled_in_full_oldest_first() {
    let inbox = Arc::new(Inbox::default());
    inbox.validity.store(1, SeqCst);
    inbox.last.store(450, SeqCst);
    let (s, _dir) = open(&inbox, serde_json::json!([])).await;
    let (mut after, mut seen, mut rounds) = (
        Mark {
            validity: 1,
            uid: 0,
        },
        vec![],
        0,
    );
    loop {
        let new = s.arrivals(&inbox_source(), after).await.unwrap();
        seen.extend(new.rows.iter().map(|r| r.uid));
        (after, rounds) = (new.top, rounds + 1);
        if !new.more {
            break;
        }
    }
    seen.sort_unstable();
    assert_eq!(seen, (1..=450).collect::<Vec<_>>());
    assert_eq!((after.uid, rounds), (450, 3));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_network_failure_does_not_forward_twice() {
    let inbox = Arc::new(Inbox::default());
    inbox.validity.store(1, SeqCst);
    inbox.last.store(1, SeqCst);
    inbox.cut.store(true, SeqCst);
    let rules = serde_json::json!([{
        "id": "r", "name": "r", "enabled": true, "account": null, "all": true,
        "conditions": [{ "field": "from", "op": "contains", "value": "zoe" }],
        "actions": [{ "type": "forward", "value": "b@y.fr" }, { "type": "mark_read" }]
    }]);
    let (s, _dir) = open(&inbox, rules).await;
    let start = Mark {
        validity: 1,
        uid: 0,
    };
    // Transféré, puis coupure au moment de marquer le message comme lu.
    assert!(s.arrivals(&inbox_source(), start).await.is_err());
    assert_eq!(inbox.sent.load(SeqCst), 1);
    let new = s.arrivals(&inbox_source(), start).await.unwrap();
    assert_eq!((new.rows.len(), new.problems.len()), (1, 0));
    assert_eq!(inbox.sent.load(SeqCst), 1, "transféré deux fois");
}
