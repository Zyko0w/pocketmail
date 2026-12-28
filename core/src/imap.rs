//! Couche IMAP : réserve de connexions par compte et opérations élémentaires.

use std::{
    pin::pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use async_imap::{
    imap_proto::{MailboxDatum, NameAttribute, Response, StatusAttribute},
    types::{Fetch, Mailbox},
};
use futures::TryStreamExt;
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    time::timeout,
};

use crate::{
    Error, Result,
    guard::{Guard, Wire},
    mime,
    model::{Account, Folder, Query, Role, Row, Source},
    tls,
    tls::BoxStream,
};

pub type Session = async_imap::Session<BoxStream>;

/// Gmail autorise 15 connexions simultanées ; d'autres serveurs, bien moins.
const MAX_CONNS: usize = 3;
/// Messages par commande : au-delà, des serveurs refusent la ligne, trop longue.
const BATCH: usize = 500;
const IDLE_CHECK: Duration = Duration::from_secs(45);
pub const OP: Duration = Duration::from_secs(60);
/// Un message de 25 Mo sur une connexion lente dépasse largement [`OP`].
const LONGEST: Duration = Duration::from_secs(20 * 60);

/// Attend tant que des octets arrivent : abandonne après `quiet` sans rien recevoir, et au bout
/// de `longest` dans tous les cas.
async fn patient<T>(
    received: &AtomicU64,
    quiet: Duration,
    longest: Duration,
    work: impl Future<Output = T>,
) -> Result<T> {
    let mut work = pin!(work);
    let start = Instant::now();
    let mut before = received.load(Ordering::Relaxed);
    loop {
        if let Ok(out) = timeout(quiet, &mut work).await {
            return Ok(out);
        }
        let now = received.load(Ordering::Relaxed);
        if now == before || start.elapsed() >= longest {
            return Err(Error::Timeout);
        }
        before = now;
    }
}

pub enum Credential {
    Password(String),
    Bearer(String),
}

#[derive(Clone, Copy, Default)]
pub struct Caps {
    pub mv: bool,
    pub idle: bool,
    pub list_status: bool,
    pub gmail: bool,
    pub uidplus: bool,
}

pub struct Conn {
    pub session: Session,
    pub caps: Caps,
    wire: Arc<Wire>,
    selected: Option<String>,
    used: Instant,
}

struct XOAuth2(Option<String>);

impl async_imap::Authenticator for XOAuth2 {
    type Response = String;
    fn process(&mut self, _: &[u8]) -> String {
        // Au second appel, le serveur décrit un refus : on répond vide pour conclure.
        self.0.take().unwrap_or_default()
    }
}

impl Conn {
    pub async fn open(account: &Account, cred: &Credential) -> Result<Self> {
        let stream = tls::connect_imap(&account.imap).await?;
        let wire = Arc::new(Wire::default());
        let guard = Guard::new(stream, wire.clone());
        let client = async_imap::Client::new(Box::new(guard) as BoxStream);
        let host = account.imap.host.clone();
        let refused = |e: async_imap::error::Error| {
            match e {
            // Panne passagère du serveur : à réessayer, le mot de passe n'est pas en cause.
            async_imap::error::Error::No(m)
                if ["unavailable", "temporar", "internal"]
                    .iter()
                    .any(|w| m.to_ascii_lowercase().contains(w)) =>
            {
                Error::Connect { host: host.clone(), reason: m }
            }
            async_imap::error::Error::No(_) | async_imap::error::Error::Bad(_) => match cred {
                Credential::Bearer(_) => Error::NeedsReauth,
                Credential::Password(_) => Error::Auth {
                    host: host.clone(),
                    hint: "Vérifiez l'identifiant et le mot de passe (souvent un mot de passe d'application).".into(),
                },
            },
            e => e.into(),
        }
        };
        let mut session = timeout(OP, async {
            match cred {
                Credential::Password(p) => client.login(&account.username, p).await,
                Credential::Bearer(t) => {
                    let sasl = format!("user={}\x01auth=Bearer {t}\x01\x01", account.username);
                    client.authenticate("XOAUTH2", XOAuth2(Some(sasl))).await
                }
            }
        })
        .await?
        .map_err(|(e, _)| refused(e))?;
        let c = timeout(OP, session.capabilities()).await??;
        let caps = Caps {
            mv: c.has_str("MOVE"),
            idle: c.has_str("IDLE"),
            list_status: c.has_str("LIST-STATUS"),
            gmail: c.has_str("X-GM-EXT-1"),
            uidplus: c.has_str("UIDPLUS"),
        };
        Ok(Self {
            session,
            caps,
            wire,
            selected: None,
            used: Instant::now(),
        })
    }

    pub async fn select(&mut self, folder: &str) -> Result<Mailbox> {
        self.selected = None;
        let m = timeout(OP, self.session.select(folder)).await??;
        self.selected = Some(folder.into());
        Ok(m)
    }

    /// Dossiers avec leurs compteurs, en un seul aller-retour si le serveur le permet.
    pub async fn folders(&mut self) -> Result<Vec<Folder>> {
        let cmd = if self.caps.list_status {
            r#"LIST "" "*" RETURN (STATUS (MESSAGES UNSEEN))"#
        } else {
            r#"LIST "" "*""#
        };
        let id = self.session.run_command(cmd).await?;
        let mut out: Vec<Folder> = vec![];
        let mut counts: Vec<(String, u32, u32)> = vec![];
        loop {
            let Some(resp) = self.session.read_response().await.map_err(io)? else {
                return Err(async_imap::error::Error::ConnectionLost.into());
            };
            match resp.parsed() {
                Response::MailboxData(MailboxDatum::List(l)) => {
                    out.push(folder(&l.name, l.delimiter.as_deref(), &l.name_attributes));
                }
                Response::MailboxData(MailboxDatum::Status { mailbox, status }) => {
                    let (total, unread) = counters(status);
                    counts.push((mailbox.to_string(), total, unread));
                }
                Response::Done {
                    tag,
                    status,
                    outcome,
                } if *tag == id => {
                    if *status != async_imap::imap_proto::Status::Ok {
                        let m = outcome.information.as_deref().unwrap_or("LIST refusé");
                        return Err(Error::Server(m.into()));
                    }
                    break;
                }
                _ => {}
            }
        }
        if !self.caps.list_status {
            for f in out.iter().filter(|f| f.selectable) {
                // Un dossier inaccessible ne doit pas masquer les autres.
                if let Ok(m) = self.session.status(&f.path, "(MESSAGES UNSEEN)").await {
                    counts.push((f.path.clone(), m.exists, m.unseen.unwrap_or(0)));
                }
            }
        }
        for (path, total, unread) in counts {
            if let Some(f) = out.iter_mut().find(|f| f.path == path) {
                (f.total, f.unread) = (total, unread);
            }
        }
        assign_roles(&mut out);
        Ok(out)
    }

    /// Ordre refusé par le serveur.
    fn accepted(&self) -> Result<()> {
        self.wire
            .refusal()
            .map_or(Ok(()), |why| Err(Error::Server(why)))
    }

    /// Lecture refusée : panne passagère, à refaire. Une réponse partielle est gardée, sinon un
    /// seul message abîmé sur le serveur cacherait tous les autres.
    fn answered(&self, got: Vec<Fetch>) -> Result<Vec<Fetch>> {
        match self.wire.refusal() {
            Some(reason) if got.is_empty() => Err(Error::Connect {
                host: "le serveur".into(),
                reason,
            }),
            _ => Ok(got),
        }
    }

    pub async fn fetch(&mut self, uids: &[u32], query: &str) -> Result<Vec<Fetch>> {
        if uids.is_empty() {
            return Ok(vec![]);
        }
        let set = uid_set(uids);
        let got = patient(&self.wire.received, OP, LONGEST, async {
            self.session
                .uid_fetch(set, query)
                .await?
                .try_collect()
                .await
        })
        .await??;
        self.answered(got)
    }

    pub async fn fetch_seq(&mut self, from: u32, to: u32, query: &str) -> Result<Vec<Fetch>> {
        let set = format!("{from}:{to}");
        let got = timeout(OP, async {
            self.session.fetch(set, query).await?.try_collect().await
        })
        .await??;
        self.answered(got)
    }

    /// Recherche côté serveur ; UID décroissants.
    pub async fn search(&mut self, criteria: &[Token]) -> Result<Vec<u32>> {
        let mut uids = timeout(OP, async {
            if criteria.iter().all(|t| !matches!(t, Token::Literal(_))) {
                let q: Vec<&str> = criteria
                    .iter()
                    .map(|t| match t {
                        Token::Raw(s) | Token::Literal(s) => s.as_str(),
                    })
                    .collect();
                return Ok::<_, Error>(
                    self.session
                        .uid_search(q.join(" "))
                        .await?
                        .into_iter()
                        .collect::<Vec<_>>(),
                );
            }
            self.search_utf8(criteria).await
        })
        .await??;
        self.accepted()?;
        uids.sort_unstable_by(|a, b| b.cmp(a));
        uids.dedup();
        Ok(uids)
    }

    /// Le texte accentué doit voyager en « littéral » : longueur, feu vert du serveur, octets.
    async fn search_utf8(&mut self, criteria: &[Token]) -> Result<Vec<u32>> {
        let mut lines = vec!["UID SEARCH CHARSET UTF-8".to_string()];
        for t in criteria {
            let line = lines
                .last_mut()
                .ok_or_else(|| Error::invalid("recherche vide"))?;
            match t {
                Token::Raw(s) => {
                    line.push(' ');
                    line.push_str(s);
                }
                Token::Literal(s) => {
                    line.push_str(&format!(" {{{}}}", s.len()));
                    lines.push(s.clone());
                }
            }
        }
        let mut lines = lines.into_iter();
        let id = self
            .session
            .run_command(lines.next().unwrap_or_default())
            .await?;
        let mut out = vec![];
        loop {
            let Some(resp) = self.session.read_response().await.map_err(io)? else {
                return Err(async_imap::error::Error::ConnectionLost.into());
            };
            match resp.parsed() {
                Response::Continue { .. } => {
                    let next = lines.next().unwrap_or_default();
                    self.session.run_command_untagged(next).await?;
                }
                Response::MailboxData(MailboxDatum::Search(ids)) => out.extend(ids),
                Response::Done {
                    tag,
                    status,
                    outcome,
                } if *tag == id => {
                    if *status != async_imap::imap_proto::Status::Ok {
                        let m = outcome
                            .information
                            .as_deref()
                            .unwrap_or("recherche refusée");
                        return Err(Error::Server(m.into()));
                    }
                    return Ok(out);
                }
                _ => {}
            }
        }
    }

    pub async fn store(&mut self, uids: &[u32], change: &str) -> Result<()> {
        for part in uids.chunks(BATCH) {
            timeout(OP, async {
                let s = self.session.uid_store(uid_set(part), change).await?;
                s.try_for_each(|_| async { Ok(()) }).await
            })
            .await??;
            self.accepted()?;
        }
        Ok(())
    }

    pub async fn move_to(&mut self, uids: &[u32], dest: &str) -> Result<()> {
        for part in uids.chunks(BATCH) {
            let set = uid_set(part);
            if self.caps.mv {
                timeout(OP, self.session.uid_mv(&set, dest)).await??;
            } else {
                timeout(OP, self.session.uid_copy(&set, dest)).await??;
                self.expunge(part).await?;
            }
        }
        Ok(())
    }

    /// Suppression définitive de ces UID, et d'eux seuls.
    pub async fn expunge(&mut self, uids: &[u32]) -> Result<()> {
        self.store(uids, "+FLAGS.SILENT (\\Deleted)").await?;
        if self.caps.uidplus {
            for part in uids.chunks(BATCH) {
                timeout(OP, async {
                    self.session
                        .uid_expunge(uid_set(part))
                        .await?
                        .try_for_each(|_| async { Ok(()) })
                        .await
                })
                .await??;
            }
        }
        // Sans UIDPLUS, EXPUNGE viderait aussi les messages marqués par un autre logiciel :
        // on laisse le serveur purger le marquage à sa façon.
        Ok(())
    }
}

fn io(e: std::io::Error) -> Error {
    Error::Connect {
        host: "le serveur".into(),
        reason: e.to_string(),
    }
}

fn counters(status: &[StatusAttribute]) -> (u32, u32) {
    status.iter().fold((0, 0), |(t, u), s| match s {
        StatusAttribute::Messages(n) => (*n, u),
        StatusAttribute::Unseen(n) => (t, *n),
        _ => (t, u),
    })
}

fn folder(path: &str, delimiter: Option<&str>, attrs: &[NameAttribute<'_>]) -> Folder {
    let delimiter = delimiter.unwrap_or_default().to_string();
    let has = |n: &str| {
        attrs
            .iter()
            .any(|a| matches!(a, NameAttribute::Extension(x) if x.eq_ignore_ascii_case(n)))
    };
    let role = attrs.iter().find_map(|a| match a {
        NameAttribute::All => Some(Role::All),
        NameAttribute::Archive => Some(Role::Archive),
        NameAttribute::Drafts => Some(Role::Drafts),
        NameAttribute::Flagged => Some(Role::Flagged),
        NameAttribute::Junk => Some(Role::Junk),
        NameAttribute::Sent => Some(Role::Sent),
        NameAttribute::Trash => Some(Role::Trash),
        _ => None,
    });
    let split = |p: &str| -> Vec<String> {
        if delimiter.is_empty() {
            vec![p.into()]
        } else {
            p.split(&delimiter).map(Into::into).collect()
        }
    };
    Folder {
        path: path.into(),
        segments: split(path)
            .into_iter()
            .map(utf7_imap::decode_utf7_imap)
            .collect(),
        role: if path.eq_ignore_ascii_case("INBOX") {
            Some(Role::Inbox)
        } else {
            role
        },
        selectable: !attrs.contains(&NameAttribute::NoSelect) && !has("\\NonExistent"),
        delimiter,
        unread: 0,
        total: 0,
    }
}

/// Complète les rôles non annoncés par le serveur à partir des noms usuels.
fn assign_roles(folders: &mut [Folder]) {
    const NAMES: &[(Role, &[&str])] = &[
        (
            Role::Sent,
            &[
                "sent",
                "sent items",
                "sent messages",
                "sent mail",
                "envoyés",
                "messages envoyés",
                "éléments envoyés",
                "objets envoyés",
                "courrier envoyé",
                "outbox",
            ],
        ),
        (
            Role::Drafts,
            &["drafts", "draft", "brouillons", "brouillon"],
        ),
        (
            Role::Trash,
            &[
                "trash",
                "deleted",
                "deleted items",
                "deleted messages",
                "corbeille",
                "éléments supprimés",
                "messages supprimés",
                "quarantaine",
            ],
        ),
        (
            Role::Junk,
            &[
                "junk",
                "junk e-mail",
                "junk email",
                "spam",
                "bulk mail",
                "indésirables",
                "courrier indésirable",
                "pourriel",
            ],
        ),
        (Role::Archive, &["archive", "archives"]),
    ];
    for (role, names) in NAMES {
        if folders.iter().any(|f| f.role == Some(*role)) {
            continue;
        }
        let found = folders.iter_mut().find(|f| {
            f.role.is_none()
                && f.selectable
                && f.segments.len() <= 2
                && f.segments
                    .last()
                    .is_some_and(|s| names.contains(&s.to_lowercase().as_str()))
        });
        if let Some(f) = found {
            f.role = Some(*role);
        }
    }
}

/// `[9,8,7,3]` → `3,7:9`.
pub fn uid_set(uids: &[u32]) -> String {
    let mut v = uids.to_vec();
    v.sort_unstable();
    v.dedup();
    let mut out: Vec<String> = vec![];
    let mut i = 0;
    while i < v.len() {
        let start = i;
        while i + 1 < v.len() && v[i + 1] == v[i] + 1 {
            i += 1;
        }
        out.push(if start == i {
            v[i].to_string()
        } else {
            format!("{}:{}", v[start], v[i])
        });
        i += 1;
    }
    out.join(",")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Raw(String),
    /// Texte non ASCII.
    Literal(String),
}

fn string(v: &str) -> Token {
    let v: String = v.trim().chars().filter(|c| !c.is_control()).collect();
    if v.is_ascii() {
        Token::Raw(format!(
            "\"{}\"",
            v.replace('\\', "\\\\").replace('"', "\\\"")
        ))
    } else {
        Token::Literal(v)
    }
}

/// `2026-12-24` → `24-Dec-2026`.
fn imap_date(v: &str) -> Result<String> {
    const M: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let bad = || Error::invalid(format!("Date invalide : {v}. Format attendu : AAAA-MM-JJ."));
    let n: Vec<u16> = v
        .split('-')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .map_err(|_| bad())?;
    match n[..] {
        [y @ 1970..=9999, m @ 1..=12, d @ 1..=31] => {
            Ok(format!("{d}-{}-{y}", M[usize::from(m) - 1]))
        }
        _ => Err(bad()),
    }
}

/// Traduit une recherche en critères IMAP. Sur Gmail, le texte libre utilise sa propre syntaxe.
pub fn criteria(q: &Query, gmail: bool) -> Result<Vec<Token>> {
    let mut out = vec![];
    let raw = |s: &str| Token::Raw(s.into());
    let filled = |s: &str| !s.trim().is_empty();
    if filled(&q.text) {
        if gmail {
            out.extend([raw("X-GM-RAW"), string(&q.text)]);
        } else {
            // TEXT couvre en-têtes et corps ; un critère par mot, comme on s'y attend.
            for word in q.text.split_whitespace() {
                out.extend([raw("TEXT"), string(word)]);
            }
        }
    }
    for (key, value) in [
        ("FROM", &q.from),
        ("TO", &q.to),
        ("SUBJECT", &q.subject),
        ("BODY", &q.body),
    ] {
        if filled(value) {
            out.extend([raw(key), string(value)]);
        }
    }
    if filled(&q.since) {
        out.push(Token::Raw(format!("SINCE {}", imap_date(&q.since)?)));
    }
    if filled(&q.before) {
        out.push(Token::Raw(format!("BEFORE {}", imap_date(&q.before)?)));
    }
    if q.unread {
        out.push(raw("UNSEEN"));
    }
    if q.flagged {
        out.push(raw("FLAGGED"));
    }
    if filled(&q.tag) {
        out.push(Token::Raw(format!("KEYWORD {}", keyword(&q.tag)?)));
    }
    if out.is_empty() {
        out.push(raw("ALL"));
    }
    Ok(out)
}

pub fn header(name: &str, value: &str) -> Token {
    let v = match string(value) {
        Token::Raw(s) => s,
        // Un identifiant de message est en ASCII ; sinon, on cherche ce qui l'est.
        Token::Literal(s) => format!(
            "\"{}\"",
            s.replace(['"', '\\'], "")
                .replace(|c: char| !c.is_ascii(), "")
        ),
    };
    Token::Raw(format!("HEADER {name} {v}"))
}

/// Messages chiffrés en entier.
pub fn sealed() -> Token {
    Token::Raw(
        "OR HEADER CONTENT-TYPE \"multipart/encrypted\" HEADER CONTENT-TYPE \"pkcs7-mime\"".into(),
    )
}

/// Messages qui sont l'un de ceux-ci, ou qui y répondent.
pub fn related(ids: &[String]) -> Vec<Token> {
    let mut keys: Vec<String> = vec![];
    for id in ids {
        for name in ["MESSAGE-ID", "REFERENCES"] {
            if let Token::Raw(s) = header(name, id) {
                keys.push(s);
            }
        }
    }
    // OR est binaire : « OR a OR b c ».
    let last = keys.len().saturating_sub(1);
    let text: Vec<String> = keys
        .into_iter()
        .enumerate()
        .map(|(i, k)| if i < last { format!("OR {k}") } else { k })
        .collect();
    vec![Token::Raw(text.join(" "))]
}

/// Date d'arrivée au format IMAP, guillemets compris.
pub fn internal_date(secs: i64) -> String {
    const M: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let d = mail_parser::DateTime::from_timestamp(secs.max(0));
    format!(
        "\"{:02}-{}-{} {:02}:{:02}:{:02} +0000\"",
        d.day,
        M[usize::from(d.month.clamp(1, 12)) - 1],
        d.year,
        d.hour,
        d.minute,
        d.second
    )
}

/// Valide un mot-clé IMAP (il est inséré tel quel dans la commande).
pub fn keyword(tag: &str) -> Result<&str> {
    let ok = !tag.is_empty()
        && tag.len() <= 64
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "$_-.".contains(c));
    ok.then_some(tag).ok_or_else(|| {
        Error::invalid("Une étiquette n'accepte que lettres sans accent, chiffres, « - » et « _ ».")
    })
}

pub fn rows(fetches: &[Fetch], source: &Source) -> Vec<Row> {
    fetches
        .iter()
        .filter_map(|f| mime::row(f, source))
        .collect()
}

/// Réserve de connexions d'un compte.
pub struct Pool {
    idle: Mutex<Vec<Conn>>,
    permits: Arc<Semaphore>,
}

impl Default for Pool {
    fn default() -> Self {
        Self {
            idle: Mutex::default(),
            permits: Arc::new(Semaphore::new(MAX_CONNS)),
        }
    }
}

/// Connexion empruntée. Elle n'est rendue que par [`Lease::done`] : en cas d'erreur ou
/// d'annulation en plein échange, elle est fermée au lieu d'être réutilisée désynchronisée.
pub struct Lease {
    pub conn: Conn,
    pool: Arc<Pool>,
    _permit: OwnedSemaphorePermit,
}

impl Lease {
    pub fn done(self) {
        let Self { mut conn, pool, .. } = self;
        conn.used = Instant::now();
        pool.idle
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(conn);
    }
}

impl Pool {
    fn take(&self, folder: Option<&str>) -> Option<Conn> {
        let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
        let i = idle
            .iter()
            .position(|c| folder.is_some() && c.selected.as_deref() == folder)
            .or_else(|| idle.len().checked_sub(1))?;
        Some(idle.swap_remove(i))
    }

    pub fn clear(&self) {
        self.idle.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// Attend une place, puis renvoie si possible une connexion en réserve encore vivante, avec
    /// `folder` sélectionné. Sinon, l'appelant en ouvre une et la confie à [`Slot::fill`].
    pub async fn acquire(self: &Arc<Self>, folder: Option<&str>) -> Result<Acquired> {
        let permit = timeout(OP, self.permits.clone().acquire_owned())
            .await?
            .map_err(|_| Error::Timeout)?;
        let slot = Slot {
            pool: self.clone(),
            permit,
        };
        while let Some(mut conn) = self.take(folder) {
            // Une connexion restée inactive peut avoir été coupée par le serveur ou la veille.
            if conn.used.elapsed() > IDLE_CHECK
                && !matches!(
                    timeout(Duration::from_secs(4), conn.session.noop()).await,
                    Ok(Ok(()))
                )
            {
                continue;
            }
            if let Some(f) = folder.filter(|f| conn.selected.as_deref() != Some(f)) {
                match conn.select(f).await {
                    Ok(_) => {}
                    Err(e @ Error::Server(_)) => return Err(e),
                    Err(_) => continue,
                }
            }
            return Ok(Acquired::Ready(slot.fill(conn)));
        }
        Ok(Acquired::Empty(slot))
    }
}

/// Place réservée dans la limite de connexions du compte.
pub struct Slot {
    pool: Arc<Pool>,
    permit: OwnedSemaphorePermit,
}

impl Slot {
    pub fn fill(self, conn: Conn) -> Lease {
        Lease {
            conn,
            pool: self.pool,
            _permit: self.permit,
        }
    }
}

pub enum Acquired {
    Ready(Lease),
    Empty(Slot),
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests")]
mod tests {
    use super::*;

    #[tokio::test]
    async fn slow_downloads_finish_and_silent_servers_do_not_hang() {
        let ms = Duration::from_millis;
        let received = AtomicU64::new(0);
        let drip = |rounds: u32| {
            let received = &received;
            async move {
                for _ in 0..rounds {
                    tokio::time::sleep(ms(50)).await;
                    received.fetch_add(1, Ordering::Relaxed);
                }
            }
        };
        // Plus long que le délai de silence, mais jamais silencieux.
        assert!(
            patient(&received, ms(200), ms(60_000), drip(12))
                .await
                .is_ok()
        );
        // Goutte à goutte sans fin : borné.
        let endless = patient(&received, ms(200), ms(300), drip(u32::MAX)).await;
        assert!(matches!(endless, Err(Error::Timeout)));
        let silent = patient(&received, ms(100), ms(60_000), std::future::pending::<()>());
        assert!(matches!(silent.await, Err(Error::Timeout)));
    }

    #[test]
    fn uid_set_compacts_ranges() {
        assert_eq!(uid_set(&[9, 8, 7, 3, 3, 1]), "1,3,7:9");
    }

    #[test]
    fn quotes_cannot_escape_the_search_string() {
        let q = Query {
            from: "a\" DELETED \"\r\nx".into(),
            ..Default::default()
        };
        assert_eq!(
            criteria(&q, false).unwrap()[1],
            Token::Raw(r#""a\" DELETED \"x""#.into())
        );
    }

    #[test]
    fn accents_use_a_literal() {
        let q = Query {
            subject: "été".into(),
            ..Default::default()
        };
        assert_eq!(
            criteria(&q, false).unwrap()[1],
            Token::Literal("été".into())
        );
    }

    #[test]
    fn keyword_injection_is_refused() {
        assert!(keyword("a) \\Deleted").is_err());
        assert!(keyword("$label1").is_ok());
    }

    #[test]
    fn conversation_search_nests_or() {
        assert_eq!(
            related(&["a@x".into()]),
            [Token::Raw(
                r#"OR HEADER MESSAGE-ID "a@x" HEADER REFERENCES "a@x""#.into()
            )]
        );
        assert_eq!(internal_date(0), "\"01-Jan-1970 00:00:00 +0000\"");
    }

    #[test]
    fn invalid_dates_are_refused() {
        assert!(imap_date("24/12/2026").is_err());
        assert_eq!(imap_date("2026-12-24").unwrap(), "24-Dec-2026");
    }

    #[test]
    fn roles_are_guessed_from_french_names() {
        let mut f = vec![
            folder("INBOX", Some("/"), &[]),
            folder("Corbeille", Some("/"), &[]),
        ];
        assign_roles(&mut f);
        assert_eq!(
            (f[0].role, f[1].role),
            (Some(Role::Inbox), Some(Role::Trash))
        );
    }
}
