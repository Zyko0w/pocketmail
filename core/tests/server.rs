//! Serveur IMAP hostile ou défaillant : la connexion échoue proprement, l'application continue.
#![expect(clippy::unwrap_used, reason = "tests")]

use std::{sync::Arc, time::Duration};

use pocketmail_core::{MailService, model::*, secrets::MemoryStore};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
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
        let _ = s.arrivals(&source, 0).await;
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
