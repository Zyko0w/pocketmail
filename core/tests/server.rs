//! Serveur IMAP hostile ou défaillant : la connexion échoue proprement, l'application continue.
#![expect(clippy::unwrap_used, reason = "tests")]

use std::{
    sync::{
        Arc, Mutex,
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
    /// Contenu du dernier message de la boîte, si ce n'est pas le message ordinaire.
    mail: Mutex<Option<String>>,
    /// En-têtes annoncés pour ce message, s'ils diffèrent de son contenu.
    head: Mutex<Option<String>>,
    /// Dernier message remis au serveur d'envoi, commandes comprises.
    posted: Mutex<String>,
    /// Drapeaux posés.
    flags: Mutex<String>,
    /// Refuse un expéditeur d'enveloppe vide.
    strict: AtomicBool,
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
            let mut found: Vec<String> = (from..=last).map(|u| u.to_string()).collect();
            // Le serveur ne lit pas dans un message chiffré, mais sait lesquels le sont.
            if q.contains("TEXT ") {
                found.clear();
            } else if q.contains("multipart/encrypted") {
                found = vec![last.to_string()];
            }
            out = format!("* SEARCH {}\r\n", found.join(" "));
        } else if let Some(q) = rest.strip_prefix("UID FETCH ") {
            let (set, what) = q.split_once(' ').unwrap();
            for part in set.split(',') {
                let (a, b) = part.split_once(':').unwrap_or((part, part));
                for uid in a.parse::<u32>().unwrap()..=b.parse().unwrap() {
                    let own = inbox.mail.lock().unwrap().clone().filter(|_| uid == last);
                    let mail = own.unwrap_or_else(|| format!(
                        "From: zoe@x.fr\r\nSubject: n{uid}\r\nMessage-ID: <{uid}@x>\r\n\r\nSalut\r\n"
                    ));
                    let lie = inbox.head.lock().unwrap().clone();
                    let mail = lie
                        .filter(|_| uid == last && what.contains("HEADER.FIELDS"))
                        .unwrap_or(mail);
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
        } else if rest.starts_with("UID STORE") {
            inbox.flags.lock().unwrap().push_str(rest);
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
                    if line.starts_with("MAIL FROM") {
                        inbox.posted.lock().unwrap().clear();
                    }
                    inbox.posted.lock().unwrap().push_str(&line);
                    let answer: &[u8] = match line.trim_end() {
                        l if l.starts_with("MAIL FROM:<>") && inbox.strict.load(SeqCst) => {
                            b"550 expediteur refuse\r\n"
                        }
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

/// Serveur malveillant : la liste annonce le message d'une personne connue, son contenu est signé
/// par quelqu'un d'autre. Ni l'expéditeur affiché ni la clé retenue ne doivent suivre la liste.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_signature_is_never_shown_under_another_name() {
    use pocketmail_core::crypto::{self, Lock, pgp};
    let thief = "voleur@pirate.fr";
    let key = pgp::secret(&pgp::generate("Voleur", thief).unwrap()).unwrap();
    let plain = format!(
        "From: Voleur <{thief}>\r\nTo: a@x.fr\r\nSubject: Virement\r\nContent-Type: text/plain\r\n\r\nNouvel IBAN\r\n"
    );
    let lock = Lock::Pgp {
        me: &key,
        to: vec![],
    };
    let mut raw = crypto::autocrypt_header(thief, &key.to_public_key()).unwrap();
    raw.extend(crypto::protect(plain.as_bytes(), Protect::Sign, &lock, "n").unwrap());

    let inbox = Arc::new(Inbox::default());
    inbox.validity.store(1, SeqCst);
    inbox.last.store(3, SeqCst);
    *inbox.mail.lock().unwrap() = Some(String::from_utf8(raw).unwrap());
    *inbox.head.lock().unwrap() =
        Some("From: Le patron <patron@x.fr>\r\nSubject: Virement\r\n\r\n".into());
    let (s, _dir) = open(&inbox, serde_json::json!([])).await;
    let at = MsgRef {
        account: "a".into(),
        folder: "INBOX".into(),
        uid: 3,
    };
    assert_eq!(s.row(&at).await.unwrap().from.email, "patron@x.fr");
    let view = s.message(&at, false).await.unwrap();
    let seal = view.security.clone().unwrap();
    assert_eq!(seal.signer, [thief]);
    assert_ne!(seal.trust, Trust::Invalid);
    assert_eq!(
        view.row.from.email, thief,
        "signature affichée sous un autre nom"
    );
    let _ = s.accept_key(&at).await;
    let keys = s.config.get().keys;
    assert!(
        !keys.iter().any(|k| k.email == "patron@x.fr"),
        "clé du voleur rangée sous le nom du patron"
    );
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

fn newest() -> MsgRef {
    MsgRef {
        account: "a".into(),
        folder: "INBOX".into(),
        uid: 3,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reading_is_confirmed_only_when_asked_and_accepted() {
    let inbox = Arc::new(Inbox::default());
    inbox.validity.store(1, SeqCst);
    inbox.last.store(3, SeqCst);
    let mail = |more: &str| {
        Some(format!(
            "From: zoe@x.fr\r\nTo: a@x.fr\r\nSubject: Devis\r\nMessage-ID: <3@x>\r\n{more}\r\nSalut\r\n"
        ))
    };
    // Aucune demande, demande pour plusieurs personnes, ou expéditeur usurpé : rien à proposer.
    for more in [
        "",
        "Disposition-Notification-To: zoe@x.fr, eve@x.fr\r\n",
        "Authentication-Results: mx; dmarc=fail\r\nDisposition-Notification-To: zoe@x.fr\r\n",
    ] {
        *inbox.mail.lock().unwrap() = mail(more);
        let (s, _dir) = open(&inbox, serde_json::json!([])).await;
        let view = s.message(&newest(), false).await.unwrap();
        assert_eq!(view.receipt, None, "{more}");
        assert!(s.answer_receipt(&newest(), true).await.is_err());
    }
    *inbox.mail.lock().unwrap() = mail("Disposition-Notification-To: Zoé <zoe@x.fr>\r\n");
    let (s, _dir) = open(&inbox, serde_json::json!([])).await;
    let view = s.message(&newest(), false).await.unwrap();
    assert_eq!(view.receipt.as_deref(), Some("zoe@x.fr"));
    // Lire ne suffit pas à répondre.
    assert_eq!(inbox.sent.load(SeqCst), 0);
    s.answer_receipt(&newest(), true).await.unwrap();
    assert_eq!(inbox.sent.load(SeqCst), 1);
    let posted = inbox.posted.lock().unwrap().clone();
    for part in [
        "MAIL FROM:<>",
        "RCPT TO:<zoe@x.fr>",
        "disposition-notification",
        "Final-Recipient: rfc822;a@x.fr",
        "Original-Message-ID: <3@x>",
        "Disposition: manual-action/MDN-sent-manually; displayed",
    ] {
        assert!(posted.contains(part), "{part} absent de :\n{posted}");
    }
    assert!(inbox.flags.lock().unwrap().contains("$MDNSent"));
    let view = s.message(&newest(), false).await.unwrap();
    assert_eq!(view.receipt, None);

    // Fournisseur qui refuse l'expéditeur vide : second essai avec notre adresse.
    inbox.strict.store(true, SeqCst);
    let (s, _dir) = open(&inbox, serde_json::json!([])).await;
    s.answer_receipt(&newest(), true).await.unwrap();
    assert!(inbox.posted.lock().unwrap().contains("MAIL FROM:<a@x.fr>"));
    // Refuser n'envoie rien.
    let (s, _dir) = open(&inbox, serde_json::json!([])).await;
    s.answer_receipt(&newest(), false).await.unwrap();
    assert_eq!(inbox.sent.load(SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn encrypted_mail_is_searched_here() {
    use pocketmail_core::crypto::{self, Lock, pgp};
    let inbox = Arc::new(Inbox::default());
    inbox.validity.store(1, SeqCst);
    inbox.last.store(3, SeqCst);
    let (s, _dir) = open(&inbox, serde_json::json!([])).await;
    s.create_key("a@x.fr").unwrap();
    let ours = s.export_own_key("a@x.fr", Scheme::Pgp, None).unwrap();
    let zoe = pgp::secret(&pgp::generate("Zoé", "zoe@x.fr").unwrap()).unwrap();
    let lock = Lock::Pgp {
        me: &zoe,
        to: vec![pgp::public(&ours).unwrap()],
    };
    let plain = "From: zoe@x.fr\r\nTo: a@x.fr\r\nSubject: Projet Hibou\r\nMessage-ID: <3@x>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nLe Trésor est à la cave\r\n";
    let sealed = crypto::protect(plain.as_bytes(), Protect::Encrypt, &lock, "abc").unwrap();
    *inbox.mail.lock().unwrap() = Some(String::from_utf8(sealed).unwrap());

    let find = async |q: Query| -> Vec<Row> {
        let page = s.list(vec![inbox_source()], None, q, 20).await.unwrap();
        assert!(page.errors.is_empty(), "{:?}", page.errors);
        page.rows
    };
    let text = |t: &str, sealed| Query {
        text: t.into(),
        sealed,
        ..Query::default()
    };
    // Le mode IA ne demande jamais cette recherche : elle trahirait le contenu.
    assert!(find(text("trésor", false)).await.is_empty());
    for words in ["trésor", "CAVE hibou", "zoe"] {
        let rows = find(text(words, true)).await;
        assert_eq!(rows.len(), 1, "{words}");
        // L'objet déchiffré ne sort pas dans la liste, qui est aussi écrite sur le disque.
        assert_eq!((rows[0].uid, rows[0].subject.as_str()), (3, "..."));
    }
    assert!(find(text("trésor grenier", true)).await.is_empty());
    let subject = Query {
        subject: "hibou".into(),
        sealed: true,
        ..Query::default()
    };
    assert!(find(subject).await.iter().any(|r| r.uid == 3));
    let view = s.message(&newest(), false).await.unwrap();
    assert_eq!(view.row.subject, "Projet Hibou");
}
