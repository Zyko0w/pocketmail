//! Façade utilisée par l'interface et par le serveur MCP.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use futures::future::join_all;
use regex::RegexBuilder;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex as AsyncMutex;

use crate::{
    Error, Result, backup,
    cache::{Folders, Weighted},
    compose::{self, Draft, File},
    config::{Config, ConfigStore},
    crypto,
    imap::{self, Acquired, Conn, Credential, Lease, Pool},
    mime::{self, Loaded},
    model::*,
    oauth, privacy, provider,
    rules::{self, Action, Rule},
    sanitize,
    secrets::SecretStore,
    store::{Limits, Store},
    tls,
};

const BODY_CACHE: usize = 48 << 20;
/// Texte des messages chiffrés déjà ouverts, pour y chercher. En mémoire seulement.
const SEALED_CACHE: usize = 8 << 20;
/// Messages chiffrés examinés au plus par dossier, et leur taille.
const MAX_SEALED: usize = 100;
const MAX_SEALED_SIZE: u32 = 4 << 20;
const MAX_SEALED_TEXT: usize = 256 << 10;
/// En dessous, télécharger tout d'un coup est plus rapide que d'interroger la structure.
const SMALL: u32 = 384 << 10;
const FOLDERS_TTL: Duration = Duration::from_secs(300);
/// Messages examinés au plus par appel pour les filtres appliqués localement (regex…).
const MAX_SCAN: usize = 2_000;
const GOOGLE_SECRET: &str = "oauth:google";
/// Une signature part avec chaque message : logo compris, elle doit rester légère.
const MAX_SIGNATURE: usize = 400 << 10;

#[derive(Serialize, Deserialize, Default)]
struct Secret {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refresh: Option<String>,
}

#[derive(Default)]
struct Live {
    pool: Arc<Pool>,
    /// Jeton d'accès et expiration. Le verrou asynchrone évite deux renouvellements simultanés.
    token: AsyncMutex<Option<(String, Instant)>>,
    folders: Mutex<Option<(Instant, Vec<Folder>)>>,
}

/// Premiers messages d'un dossier, tels que vus la dernière fois.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Top {
    validity: u32,
    rows: Vec<Row>,
}

const TOP: usize = 100;
/// Messages récents téléchargés d'avance, pour les lire sans réseau.
const AHEAD: usize = 40;
const MAX_CONTACTS: usize = 2_000;

/// Messages traités par relève ; le reste suit dans la foulée.
const ARRIVALS: usize = 200;

/// Dernier message connu d'un dossier. Un numéro ne vaut que pour une version du dossier
/// (`UIDVALIDITY`, 0 si inconnue) : le serveur peut tout renuméroter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub validity: u32,
    pub uid: u32,
}

impl Mark {
    /// Vrai si ce repère désigne encore quelque chose dans le dossier tel qu'il est.
    fn holds(self, m: &async_imap::types::Mailbox) -> bool {
        match (self.validity, m.uid_validity.unwrap_or(0)) {
            // Repère d'une version précédente, sans `UIDVALIDITY` : un numéro trop grand le trahit.
            (0, _) => m.uid_next.is_none_or(|n| self.uid < n),
            (_, 0) => true,
            (known, now) => known == now,
        }
    }
}

/// Résultat d'une relève.
pub struct Arrivals {
    pub top: Mark,
    /// D'autres messages attendent : rappeler tout de suite avec `top`.
    pub more: bool,
    /// Messages restés en place.
    pub rows: Vec<Row>,
    /// Règles qui n'ont pas pu s'appliquer.
    pub problems: Vec<String>,
}

fn unreachable(e: &Error) -> bool {
    matches!(e, Error::Connect { .. } | Error::Timeout)
}

pub struct MailService {
    pub config: ConfigStore,
    pub(crate) secrets: Arc<dyn SecretStore>,
    pub(crate) http: reqwest::Client,
    live: Mutex<HashMap<String, Arc<Live>>>,
    folders: Mutex<Folders>,
    bodies: Mutex<Weighted<MsgRef, Arc<Loaded>>>,
    sealed: Mutex<Weighted<MsgRef, Arc<Sealed>>>,
    pub(crate) issuers: Option<Arc<dyn crypto::issuers::Issuers>>,
    store: Option<Store>,
    tops: Mutex<HashMap<Source, Top>>,
    contacts: Mutex<HashMap<String, Vec<Person>>>,
    /// Messages que nous venons de remettre en réception : ni nouveaux, ni à trier.
    placed: Mutex<HashSet<String>>,
    /// Dernier message relevé de chaque dossier surveillé. Aussi gardé dans la réserve, pour
    /// trier au démarrage les mails arrivés application fermée.
    marks: Mutex<HashMap<Source, Mark>>,
    /// Transferts automatiques déjà partis d'une relève à refaire.
    forwarded: Mutex<HashSet<(MsgRef, String)>>,
    pub(crate) due: AsyncMutex<()>,
    /// Client sans redirection, pour les adresses venues d'un mail.
    pub(crate) direct: reqwest::Client,
}

/// Message chiffré tel que la recherche le voit, en minuscules.
struct Sealed {
    subject: String,
    text: String,
}

impl Sealed {
    fn matches(&self, q: &Query) -> bool {
        let has = |hay: &str, words: &str| {
            words
                .to_lowercase()
                .split_whitespace()
                .all(|w| hay.contains(w))
        };
        has(&self.text, &q.text) && has(&self.text, &q.body) && has(&self.subject, &q.subject)
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn google_secret(client: &str) -> String {
    if client.is_empty() {
        GOOGLE_SECRET.into()
    } else {
        format!("{GOOGLE_SECRET}:{client}")
    }
}

fn secret_key(id: &str) -> String {
    format!("account:{id}")
}

pub fn new_id() -> Result<String> {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).map_err(|e| Error::invalid(e.to_string()))?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}

/// Page partielle d'une source, avant fusion.
struct Part {
    source: Source,
    rows: Vec<Row>,
    /// Plus petit UID examiné ; 0 si la source est épuisée.
    floor: u32,
}

fn trusted(account: &Account) -> Result<()> {
    let ok = |s: &Server| provider::trusted(account.auth, &s.host);
    if ok(&account.imap) && ok(&account.smtp) {
        return Ok(());
    }
    Err(Error::Denied(
        "la connexion Google ou Microsoft ne marche qu'avec leurs serveurs".into(),
    ))
}

/// Corps d'une réponse HTTP, dans la limite indiquée : un serveur ne doit pas remplir la mémoire.
pub(crate) async fn body(mut r: reqwest::Response, max: usize) -> Option<Vec<u8>> {
    let mut out = vec![];
    while let Some(chunk) = r.chunk().await.ok()? {
        out.extend_from_slice(&chunk);
        if out.len() > max {
            return None;
        }
    }
    Some(out)
}

impl MailService {
    pub fn open(config: impl Into<PathBuf>, secrets: Arc<dyn SecretStore>) -> Result<Self> {
        tls::init();
        let client = |policy| -> Result<reqwest::Client> {
            reqwest::Client::builder()
                .use_preconfigured_tls(tls::system()?)
                .https_only(true)
                .redirect(policy)
                .timeout(Duration::from_secs(20))
                .build()
                .map_err(|e| Error::invalid(e.to_string()))
        };
        let http = client(reqwest::redirect::Policy::default())?;
        Ok(Self {
            config: ConfigStore::open(config)?,
            secrets,
            http,
            live: Mutex::default(),
            folders: Mutex::default(),
            bodies: Mutex::new(Weighted::new(BODY_CACHE)),
            sealed: Mutex::new(Weighted::new(SEALED_CACHE)),
            issuers: None,
            store: None,
            tops: Mutex::default(),
            contacts: Mutex::default(),
            placed: Mutex::default(),
            marks: Mutex::default(),
            forwarded: Mutex::default(),
            due: AsyncMutex::default(),
            direct: client(reqwest::redirect::Policy::none())?,
        })
    }

    /// Garde les derniers mails, chiffrés, dans ce dossier. Sans cet appel (mode MCP), rien
    /// n'est écrit. Un coffre indisponible désactive la réserve sans empêcher de démarrer.
    #[must_use]
    pub fn with_store(mut self, dir: impl Into<PathBuf>) -> Self {
        let limits = Self::limits(&self.config.get().settings);
        self.store = Store::open(dir.into(), self.secrets.as_ref(), limits).ok();
        self.tidy();
        self
    }

    /// Liste des autorités de certification du système, pour S/MIME.
    #[must_use]
    pub fn with_issuers(mut self, issuers: Arc<dyn crypto::issuers::Issuers>) -> Self {
        self.issuers = Some(issuers);
        self
    }

    fn limits(s: &Settings) -> Limits {
        Limits {
            days: s.keep_days,
            bytes: u64::from(s.keep_mb) << 20,
        }
    }

    // ---- Réserve locale ----------------------------------------------------------------

    pub fn tidy(&self) {
        if let Some(s) = &self.store {
            s.tidy();
            // Un dossier calme garde son repère, même jamais réécrit depuis des jours.
            for (at, mark) in lock(&self.marks).iter() {
                s.put_json(&at.account, "mark", &at.folder, mark);
            }
        }
    }

    pub fn store_usage(&self) -> u64 {
        self.store.as_ref().map_or(0, Store::usage)
    }

    pub fn clear_store(&self) {
        lock(&self.tops).clear();
        if let Some(s) = &self.store {
            s.clear();
        }
    }

    fn top(&self, s: &Source) -> Option<Top> {
        if let Some(t) = lock(&self.tops).get(s) {
            return Some(t.clone());
        }
        let t: Top = self
            .store
            .as_ref()?
            .get_json(&s.account, "rows", &s.folder)?;
        lock(&self.tops).insert(s.clone(), t.clone());
        Some(t)
    }

    fn set_top(&self, s: &Source, t: Top) {
        if let Some(store) = &self.store {
            store.put_json(&s.account, "rows", &s.folder, &t);
        }
        lock(&self.tops).insert(s.clone(), t);
    }

    fn edit_top(&self, s: &Source, f: impl FnOnce(&mut Vec<Row>)) {
        if let Some(mut t) = self.top(s) {
            f(&mut t.rows);
            self.set_top(s, t);
        }
    }

    /// Derniers messages connus, sans toucher au réseau : de quoi afficher tout de suite.
    pub fn cached(&self, sources: &[Source]) -> Vec<Row> {
        let tops: Vec<Vec<Row>> = sources
            .iter()
            .filter_map(|s| self.top(s))
            .map(|t| t.rows)
            .collect();
        merge(tops.iter().map(Vec::as_slice).collect(), TOP).0
    }

    /// Un UID ne vaut que pour une version du dossier : elle fait partie de la clé.
    fn body_id(&self, m: &MsgRef) -> Option<String> {
        let s = Source {
            account: m.account.clone(),
            folder: m.folder.clone(),
        };
        let live = lock(&self.folders).peek(&s).map(|f| f.validity);
        let validity = live
            .filter(|v| *v > 0)
            .or_else(|| self.top(&s).map(|t| t.validity))
            .filter(|v| *v > 0)?;
        Some(format!("{}\n{validity}\n{}", m.folder, m.uid))
    }

    fn keep_body(&self, m: &MsgRef, l: &Loaded) {
        if let Some(s) = self.store.as_ref().filter(|s| s.enabled())
            && let Some(id) = self.body_id(m)
            && let Some(data) = l.pack()
        {
            s.put(&m.account, "body", &id, &data);
        }
    }

    /// Télécharge d'avance les derniers mails de la réception pour les lire sans réseau.
    pub async fn prefetch(&self, account: &str) -> Result<()> {
        let Some(store) = self.store.as_ref().filter(|s| s.enabled()) else {
            return Ok(());
        };
        let source = Source {
            account: account.into(),
            folder: "INBOX".into(),
        };
        self.list(vec![source.clone()], None, Query::default(), 60)
            .await?;
        let oldest = crate::later::now() - i64::from(self.config.get().settings.keep_days) * 86_400;
        let wanted: Vec<Row> = self
            .top(&source)
            .unwrap_or_default()
            .rows
            .into_iter()
            .take(AHEAD)
            .filter(|r| r.size <= SMALL && r.date > oldest)
            .filter(|r| {
                self.body_id(&at(r))
                    .is_some_and(|id| !store.has(account, "body", &id))
            })
            .collect();
        for part in wanted.chunks(8) {
            let mut lease = self.lease(account, Some("INBOX")).await?;
            let uids: Vec<u32> = part.iter().map(|r| r.uid).collect();
            let got = lease.conn.fetch(&uids, "(UID BODY.PEEK[])").await?;
            lease.done();
            for f in got {
                if let Some(row) = part.iter().find(|r| Some(r.uid) == f.uid)
                    && let Some(raw) = f.body()
                    && let Some(l) = mime::full(row.clone(), raw.to_vec())
                {
                    self.keep_body(&at(row), &l);
                }
            }
        }
        Ok(())
    }

    /// Oublie les messages ouverts : une clé ajoutée ou retirée change ce qu'ils montrent.
    pub(crate) fn forget_bodies(&self) {
        lock(&self.bodies).retain(|_| false);
        lock(&self.sealed).retain(|_| false);
    }

    // ---- Correspondants ----------------------------------------------------------------

    fn contacts_of(&self, account: &str) -> Vec<Person> {
        if let Some(c) = lock(&self.contacts).get(account) {
            return c.clone();
        }
        let known: Vec<Person> = self
            .store
            .as_ref()
            .and_then(|s| s.get_json(account, "contacts", ""))
            .unwrap_or_default();
        lock(&self.contacts).insert(account.into(), known.clone());
        known
    }

    fn all_contacts(&self) -> Vec<Person> {
        let accounts = self.config.get().accounts;
        accounts
            .iter()
            .flat_map(|a| self.contacts_of(&a.id))
            .collect()
    }

    /// Retient les personnes à qui l'on écrit, la plus récente en tête.
    fn learn<'a>(&self, account: &str, people: impl Iterator<Item = &'a Person>) {
        let mut known = self.contacts_of(account);
        for p in people.filter(|p| p.email.contains('@')) {
            let mut p = p.clone();
            if let Some(i) = known
                .iter()
                .position(|k| k.email.eq_ignore_ascii_case(&p.email))
            {
                let old = known.remove(i);
                if p.name.is_empty() {
                    p.name = old.name;
                }
            }
            known.insert(0, p);
        }
        known.truncate(MAX_CONTACTS);
        if let Some(s) = &self.store {
            s.put_json(account, "contacts", "", &known);
        }
        lock(&self.contacts).insert(account.into(), known);
    }

    /// Première fois : les destinataires des derniers messages envoyés.
    pub async fn seed_contacts(&self, account: &str) -> Result<()> {
        if !self.contacts_of(account).is_empty() {
            return Ok(());
        }
        let Some(folder) = self.role(account, Role::Sent).await? else {
            return Ok(());
        };
        let source = Source {
            account: account.into(),
            folder,
        };
        let page = self.list(vec![source], None, Query::default(), 200).await?;
        let people: Vec<&Person> = page
            .rows
            .iter()
            .rev()
            .flat_map(|r| r.to.iter().chain(&r.cc))
            .collect();
        self.learn(account, people.into_iter());
        Ok(())
    }

    // ---- Comptes -----------------------------------------------------------------------

    pub async fn discover(&self, email: &str) -> Result<provider::Provider> {
        let mut p = provider::discover(&self.http, email).await?;
        for &kind in &p.auth {
            if kind != AuthKind::Password && !self.oauth_client(kind, "")?.id.is_empty() {
                p.ready.push(kind);
            }
        }
        // Le bouton « Se connecter avec… » d'abord, s'il marche sans réglage.
        p.auth.sort_by_key(|k| !p.ready.contains(k));
        Ok(p)
    }

    /// Vérifie IMAP et SMTP, puis enregistre le compte.
    pub async fn add_password_account(
        &self,
        account: Account,
        password: String,
    ) -> Result<Account> {
        // Google affiche ses mots de passe d'application par groupes séparés d'espaces.
        let password = if account.imap.host == "imap.gmail.com" {
            password.replace(' ', "")
        } else {
            password
        };
        if password.is_empty() {
            return Err(Error::invalid("Saisissez le mot de passe."));
        }
        let account = Account {
            auth: AuthKind::Password,
            ..account
        };
        self.verify(&account, &Credential::Password(password.clone()))
            .await?;
        self.store_account(
            account,
            &Secret {
                password: Some(password),
                refresh: None,
            },
        )
    }

    /// Ouvre le navigateur, attend l'autorisation, vérifie puis enregistre.
    pub async fn add_oauth_account(
        &self,
        account: Account,
        open: impl FnOnce(&str) -> Result<()>,
    ) -> Result<Account> {
        trusted(&account)?;
        let client = self.oauth_client(account.auth, &account.client_id)?;
        let t = oauth::authorize(&self.http, &client, &account.email, open).await?;
        let refresh = t.refresh_token.ok_or_else(|| {
            Error::invalid("Le service n'a pas accordé d'accès durable. Réessayez.")
        })?;
        self.verify(&account, &Credential::Bearer(t.access_token))
            .await?;
        self.store_account(
            account,
            &Secret {
                password: None,
                refresh: Some(refresh),
            },
        )
    }

    async fn verify(&self, account: &Account, cred: &Credential) -> Result<()> {
        tls::check(&account.imap)?;
        tls::check(&account.smtp)?;
        let mut conn = Conn::open(account, cred).await?;
        let _ = conn.session.logout().await;
        let ok = compose::transport(account, cred)
            .await?
            .test_connection()
            .await;
        match ok {
            Ok(true) => Ok(()),
            Ok(false) => Err(Error::Smtp("le serveur d'envoi ne répond pas".into())),
            Err(e) => Err(Error::Smtp(e.to_string())),
        }
    }

    fn store_account(&self, mut account: Account, secret: &Secret) -> Result<Account> {
        let existing = self
            .config
            .get()
            .accounts
            .into_iter()
            .find(|a| a.id == account.id || a.email.eq_ignore_ascii_case(&account.email));
        account.id = match existing {
            Some(a) => a.id,
            None => new_id()?,
        };
        account.needs_auth = false;
        account.enabled = true;
        let raw = serde_json::to_string(secret).map_err(|e| Error::invalid(e.to_string()))?;
        self.secrets.set(&secret_key(&account.id), &raw)?;
        self.config.update(|c| {
            match c.accounts.iter_mut().find(|a| a.id == account.id) {
                Some(a) => *a = account.clone(),
                None => c.accounts.push(account.clone()),
            }
            Ok(())
        })?;
        self.forget(&account.id);
        Ok(account)
    }

    /// Met à jour nom, couleur, signature, alias… Changer de serveur impose une reconnexion.
    pub fn update_account(&self, mut account: Account) -> Result<()> {
        tls::check(&account.imap)?;
        tls::check(&account.smtp)?;
        if account.signature_html.len() > MAX_SIGNATURE {
            return Err(Error::invalid("Signature trop lourde : réduisez l'image."));
        }
        if !account.signature_html.is_empty() {
            account.signature_html = sanitize::for_compose(&account.signature_html);
            account.signature = sanitize::to_text(&account.signature_html);
        }
        let id = account.id.clone();
        if !account.enabled {
            // Mis en pause : à sa reprise, les mails reçus entre-temps ne seront pas « nouveaux ».
            let watched = self.config.get().settings.watched;
            for s in watched.iter().filter(|s| s.account == id) {
                self.drop_mark(s);
            }
            self.drop_mark(&Source {
                account: id.clone(),
                folder: "INBOX".into(),
            });
        }
        self.config.update(|c| {
            let a = c
                .accounts
                .iter_mut()
                .find(|a| a.id == account.id)
                .ok_or_else(|| Error::NotFound("compte".into()))?;
            // Sinon le mot de passe enregistré partirait vers un autre serveur.
            if a.imap != account.imap || a.smtp != account.smtp || a.username != account.username {
                return Err(Error::invalid(
                    "Pour changer de serveur, reconnectez le compte.",
                ));
            }
            *a = account;
            Ok(())
        })?;
        self.forget(&id);
        Ok(())
    }

    /// Range les comptes dans l'ordre donné ; ceux qui n'y figurent pas restent à la fin.
    pub fn order_accounts(&self, ids: &[String]) -> Result<()> {
        self.config.update(|c| {
            c.order(ids);
            Ok(())
        })
    }

    pub fn remove_account(&self, id: &str) -> Result<()> {
        self.secrets.delete(&secret_key(id))?;
        let client = self
            .config
            .account(id)
            .map_or_else(|_| String::new(), |a| a.client_id);
        let shared = |a: &Account| a.id != id && a.client_id == client;
        if !client.is_empty() && !self.config.get().accounts.iter().any(shared) {
            self.secrets.delete(&google_secret(&client))?;
        }
        self.config.update(|c| {
            c.accounts.retain(|a| a.id != id);
            c.rules.retain(|r| r.account.as_deref() != Some(id));
            c.later.retain(|l| l.account != id);
            c.settings.favorites.retain(|s| s.account != id);
            c.settings.watched.retain(|s| s.account != id);
            Ok(())
        })?;
        self.forget(id);
        lock(&self.marks).retain(|s, _| s.account != id);
        lock(&self.tops).retain(|s, _| s.account != id);
        lock(&self.contacts).remove(id);
        if let Some(s) = &self.store {
            s.forget_account(id);
        }
        Ok(())
    }

    fn forget(&self, id: &str) {
        lock(&self.live).remove(id);
        lock(&self.folders).forget_account(id);
        lock(&self.bodies).retain(|k| k.account != id);
    }

    pub fn set_settings(&self, settings: Settings) -> Result<()> {
        if let Some(t) = settings.tags.iter().find(|t| imap::keyword(&t.id).is_err()) {
            return Err(Error::invalid(format!("Étiquette invalide : {}", t.name)));
        }
        if let Some(s) = &self.store {
            s.set_limits(Self::limits(&settings));
        }
        // Dossier plus surveillé : s'il l'est de nouveau un jour, son contenu ne sera pas « nouveau ».
        for s in &self.config.get().settings.watched {
            if !settings.watched.contains(s) && !s.folder.eq_ignore_ascii_case("INBOX") {
                self.drop_mark(s);
            }
        }
        // Les messages déjà ouverts ont été jugés avec l'ancien réglage.
        if self.config.get().settings.check_revocation != settings.check_revocation {
            self.forget_bodies();
        }
        self.config.update(|c| {
            c.settings = settings;
            Ok(())
        })
    }

    /// Code secret d'une application Google : celle des réglages (`client` vide) ou celle d'un
    /// compte, car une application « Personnel » de Google ne sert qu'à un seul compte.
    pub fn set_google_secret(&self, client: &str, secret: &str) -> Result<()> {
        self.secrets.set(&google_secret(client), secret.trim())
    }

    pub fn set_rules(&self, rules: Vec<Rule>) -> Result<()> {
        rules.iter().try_for_each(Rule::validate)?;
        self.config.update(|c| {
            c.rules = rules;
            Ok(())
        })
    }

    fn oauth_client(&self, kind: AuthKind, own: &str) -> Result<oauth::Client> {
        if kind == AuthKind::Google && !own.is_empty() {
            return Ok(oauth::Client {
                kind,
                id: own.into(),
                secret: self.secrets.get(&google_secret(own))?,
            });
        }
        let s = self.config.get().settings;
        // Sans identifiant personnel dans les réglages : celui intégré à la compilation.
        if let Some(c) = oauth::built_in(kind)
            && match kind {
                AuthKind::Google => s.google_client_id.is_empty(),
                _ => s.microsoft_client_id.is_empty(),
            }
        {
            return Ok(c);
        }
        Ok(match kind {
            AuthKind::Google => oauth::Client {
                kind,
                id: s.google_client_id,
                secret: self.secrets.get(GOOGLE_SECRET)?,
            },
            _ => oauth::Client {
                kind,
                id: s.microsoft_client_id,
                secret: None,
            },
        })
    }

    // ---- Connexions --------------------------------------------------------------------

    fn live(&self, id: &str) -> Arc<Live> {
        lock(&self.live).entry(id.into()).or_default().clone()
    }

    fn secret(&self, id: &str) -> Result<Secret> {
        let raw = self
            .secrets
            .get(&secret_key(id))?
            .ok_or(Error::NeedsReauth)?;
        serde_json::from_str(&raw).map_err(|_| Error::NeedsReauth)
    }

    pub(crate) async fn credential(&self, account: &Account) -> Result<Credential> {
        if account.needs_auth {
            return Err(Error::NeedsReauth);
        }
        if account.auth == AuthKind::Password {
            return self
                .secret(&account.id)?
                .password
                .map(Credential::Password)
                .ok_or(Error::NeedsReauth);
        }
        trusted(account)?;
        let live = self.live(&account.id);
        let mut token = live.token.lock().await;
        if let Some((t, until)) = token.as_ref()
            && *until > Instant::now()
        {
            return Ok(Credential::Bearer(t.clone()));
        }
        let refresh = self
            .secret(&account.id)?
            .refresh
            .ok_or(Error::NeedsReauth)?;
        let new = oauth::refresh(
            &self.http,
            &self.oauth_client(account.auth, &account.client_id)?,
            &refresh,
        )
        .await?;
        if let Some(rotated) = new.refresh_token.filter(|r| *r != refresh) {
            let raw = serde_json::to_string(&Secret {
                password: None,
                refresh: Some(rotated),
            })
            .map_err(|e| Error::invalid(e.to_string()))?;
            self.secrets.set(&secret_key(&account.id), &raw)?;
        }
        let life = Duration::from_secs(new.expires_in.saturating_sub(120).max(60));
        *token = Some((new.access_token.clone(), Instant::now() + life));
        Ok(Credential::Bearer(new.access_token))
    }

    pub(crate) async fn connect(&self, account: &Account) -> Result<Conn> {
        Conn::open(account, &self.credential(account).await?).await
    }

    pub(crate) async fn lease(&self, account: &str, folder: Option<&str>) -> Result<Lease> {
        let account = self.config.account(account)?;
        let pool = self.live(&account.id).pool.clone();
        match pool.acquire(folder).await? {
            Acquired::Ready(lease) => Ok(lease),
            Acquired::Empty(slot) => {
                let mut conn = self.connect(&account).await?;
                if let Some(f) = folder {
                    conn.select(f).await?;
                }
                Ok(slot.fill(conn))
            }
        }
    }

    // ---- Dossiers ----------------------------------------------------------------------

    pub async fn folders(&self, account: &str, fresh: bool) -> Result<Vec<Folder>> {
        match self.live_folders(account, fresh).await {
            Ok(list) => {
                if let Some(s) = &self.store {
                    s.put_json(account, "folders", "", &list);
                }
                Ok(list)
            }
            // Sans réseau, la dernière liste connue permet de naviguer dans la réserve.
            Err(e) if unreachable(&e) => self
                .store
                .as_ref()
                .and_then(|s| s.get_json(account, "folders", ""))
                .ok_or(e),
            Err(e) => Err(e),
        }
    }

    async fn live_folders(&self, account: &str, fresh: bool) -> Result<Vec<Folder>> {
        let live = self.live(account);
        if !fresh
            && let Some((at, f)) = lock(&live.folders).as_ref()
            && at.elapsed() < FOLDERS_TTL
        {
            return Ok(f.clone());
        }
        let mut lease = self.lease(account, None).await?;
        let mut list = tokio::time::timeout(imap::OP, lease.conn.folders()).await??;
        lease.done();
        for (role, path) in self.config.account(account)?.roles {
            let role: Option<Role> = serde_json::from_value(role.into()).ok();
            if role.is_some() && list.iter().any(|f| f.path == path) {
                for f in &mut list {
                    if f.path == path {
                        f.role = role;
                    } else if f.role == role {
                        f.role = None;
                    }
                }
            }
        }
        *lock(&live.folders) = Some((Instant::now(), list.clone()));
        Ok(list)
    }

    fn stale_folders(&self, account: &str) {
        *lock(&self.live(account).folders) = None;
    }

    pub async fn role(&self, account: &str, role: Role) -> Result<Option<String>> {
        Ok(self
            .folders(account, false)
            .await?
            .into_iter()
            .find(|f| f.role == Some(role))
            .map(|f| f.path))
    }

    async fn need_role(&self, account: &str, role: Role) -> Result<String> {
        if let Some(p) = self.role(account, role).await? {
            return Ok(p);
        }
        // Le dossier n'existe pas encore : on le crée plutôt que d'échouer.
        let name = match role {
            Role::Trash => "Trash",
            Role::Junk => "Junk",
            Role::Drafts => "Drafts",
            Role::Sent => "Sent",
            Role::Archive => {
                if let Some(all) = self.role(account, Role::All).await? {
                    return Ok(all);
                }
                "Archive"
            }
            _ => return Err(Error::NotFound("dossier spécial".into())),
        };
        self.create_folder(account, None, name).await
    }

    pub async fn create_folder(
        &self,
        account: &str,
        parent: Option<&str>,
        name: &str,
    ) -> Result<String> {
        let name = name.trim();
        let folders = self.folders(account, false).await?;
        let sep = folders
            .iter()
            .map(|f| f.delimiter.as_str())
            .find(|d| !d.is_empty())
            .unwrap_or("/");
        if name.is_empty() || name.contains(sep) || name.chars().any(char::is_control) {
            return Err(Error::invalid(format!(
                "Nom de dossier invalide (« {sep} » est réservé)."
            )));
        }
        let encoded = utf7_imap::encode_utf7_imap(name.into());
        // Certains serveurs rangent tout sous « INBOX. » : on suit la même convention.
        let nested = folders
            .iter()
            .filter(|f| f.role != Some(Role::Inbox))
            .all(|f| {
                f.path
                    .to_ascii_uppercase()
                    .starts_with(&format!("INBOX{sep}"))
            })
            && folders.len() > 1;
        let path = match parent {
            Some(p) => format!("{p}{sep}{encoded}"),
            None if nested => format!("INBOX{sep}{encoded}"),
            None => encoded,
        };
        let mut lease = self.lease(account, None).await?;
        lease.conn.session.create(&path).await?;
        // L'abonnement rend le dossier visible dans les autres logiciels ; il est facultatif.
        let _ = lease.conn.session.subscribe(&path).await;
        lease.done();
        self.stale_folders(account);
        Ok(path)
    }

    async fn ordinary(&self, account: &str, path: &str) -> Result<Folder> {
        let f = self
            .folders(account, false)
            .await?
            .into_iter()
            .find(|f| f.path == path)
            .ok_or_else(|| Error::NotFound("dossier".into()))?;
        if f.role.is_some() {
            return Err(Error::invalid(
                "Ce dossier spécial ne peut pas être modifié.",
            ));
        }
        Ok(f)
    }

    pub async fn rename_folder(&self, account: &str, path: &str, name: &str) -> Result<()> {
        let f = self.ordinary(account, path).await?;
        let name = name.trim();
        if name.is_empty() || (!f.delimiter.is_empty() && name.contains(&f.delimiter)) {
            return Err(Error::invalid("Nom de dossier invalide."));
        }
        let encoded = utf7_imap::encode_utf7_imap(name.into());
        let dest = match path
            .rsplit_once(&f.delimiter)
            .filter(|_| !f.delimiter.is_empty())
        {
            Some((parent, _)) => format!("{parent}{}{encoded}", f.delimiter),
            None => encoded,
        };
        let mut lease = self.lease(account, None).await?;
        lease.conn.session.rename(path, &dest).await?;
        lease.done();
        self.stale_folders(account);
        self.follow_rename(account, path, &dest, &f.delimiter)
    }

    /// Règles, favoris et dossiers surveillés suivent le nouveau nom, sous-dossiers compris.
    fn follow_rename(&self, account: &str, old: &str, new: &str, sep: &str) -> Result<()> {
        let below = format!("{old}{sep}");
        let fix = |p: &mut String| {
            if p == old {
                *p = new.into();
            } else if !sep.is_empty()
                && let Some(rest) = p.strip_prefix(&below)
            {
                *p = format!("{new}{sep}{rest}");
            }
        };
        self.config.update(|c| {
            for r in c
                .rules
                .iter_mut()
                .filter(|r| r.account.as_deref() == Some(account))
            {
                for a in &mut r.actions {
                    if let Action::Move(p) = a {
                        fix(p);
                    }
                }
            }
            let s = &mut c.settings;
            for x in s.favorites.iter_mut().chain(&mut s.watched) {
                if x.account == account {
                    fix(&mut x.folder);
                }
            }
            for l in c.later.iter_mut().filter(|l| l.account == account) {
                fix(&mut l.folder);
            }
            if let Some(a) = c.accounts.iter_mut().find(|a| a.id == account) {
                a.roles.values_mut().for_each(fix);
            }
            Ok(())
        })
    }

    pub async fn delete_folder(&self, account: &str, path: &str) -> Result<()> {
        self.ordinary(account, path).await?;
        // Le compteur en cache peut être périmé : on demande au serveur avant de détruire.
        let mut lease = self.lease(account, None).await?;
        let status = lease.conn.session.status(path, "(MESSAGES)").await?;
        if status.exists > 0 {
            lease.done();
            return Err(Error::invalid(
                "Ce dossier contient des messages. Videz-le d'abord.",
            ));
        }
        lease.conn.session.delete(path).await?;
        lease.done();
        self.stale_folders(account);
        self.config.update(|c| {
            // Une règle vers un dossier disparu échouerait à chaque mail.
            for r in &mut c.rules {
                if r.account.as_deref() == Some(account)
                    && r.actions
                        .iter()
                        .any(|a| matches!(a, Action::Move(p) if p == path))
                {
                    r.enabled = false;
                }
            }
            let gone = |s: &Source| s.account == account && s.folder == path;
            c.settings.favorites.retain(|s| !gone(s));
            c.settings.watched.retain(|s| !gone(s));
            Ok(())
        })
    }

    // ---- Listes et recherche -----------------------------------------------------------

    /// Page de messages fusionnée de toutes les sources, du plus récent au plus ancien.
    pub async fn list(
        &self,
        sources: Vec<Source>,
        cursors: Option<Vec<Cursor>>,
        query: Query,
        limit: usize,
    ) -> Result<Page> {
        let limit = limit.clamp(1, 200);
        let filter = Filter::new(&query)?;
        let starts: Vec<Cursor> = cursors.unwrap_or_else(|| {
            sources
                .into_iter()
                .map(|source| Cursor {
                    source,
                    before: u32::MAX,
                })
                .collect()
        });
        let plain = query == Query::default();
        let live: Vec<&Cursor> = starts.iter().filter(|c| c.before > 1).collect();
        let results = join_all(live.iter().map(|c| self.part(c, &query, &filter, limit))).await;
        let parts = live.into_iter().zip(results);
        let (mut ok, mut errors, mut next) = (vec![], vec![], vec![]);
        for (c, r) in parts {
            match r {
                Ok(p) => ok.push((c.before, p)),
                Err(e) => {
                    errors.push(SourceError {
                        account: c.source.account.clone(),
                        code: e.code().into(),
                        message: e.to_string(),
                    });
                    // Hors ligne : ce que l'on a déjà vu vaut mieux qu'une liste vide.
                    if plain
                        && c.before == u32::MAX
                        && unreachable(&e)
                        && let Some(t) = self.top(&c.source)
                    {
                        ok.push((
                            c.before,
                            Part {
                                source: c.source.clone(),
                                rows: t.rows,
                                floor: 0,
                            },
                        ));
                    }
                    // Conservé pour que la page suivante retente cette source.
                    if c.before != u32::MAX {
                        next.push(c.clone());
                    }
                }
            }
        }
        // Fusion : chaque source reste dans l'ordre de ses UID, donc aucun message n'est
        // sauté même si les dates sont incohérentes.
        let (rows, heads) = merge(ok.iter().map(|(_, p)| p.rows.as_slice()).collect(), limit);
        for (i, (before, p)) in ok.into_iter().enumerate() {
            let before = if heads[i] == p.rows.len() {
                p.floor
            } else if heads[i] == 0 {
                before
            } else {
                p.rows[heads[i] - 1].uid
            };
            if before > 1 {
                next.push(Cursor {
                    source: p.source,
                    before,
                });
            }
        }
        Ok(Page {
            rows,
            next: (!next.is_empty()).then_some(next),
            errors,
        })
    }

    /// Messages chiffrés qui correspondent : le serveur ne peut pas y chercher à notre place.
    async fn sealed(&self, source: &Source, q: &Query) -> Result<Vec<u32>> {
        let filled = [&q.text, &q.body, &q.subject]
            .iter()
            .any(|s| !s.trim().is_empty());
        if !q.sealed || !filled || !self.can_open() {
            return Ok(vec![]);
        }
        let others = Query {
            text: String::new(),
            body: String::new(),
            subject: String::new(),
            ..q.clone()
        };
        let mut lease = self.lease(&source.account, Some(&source.folder)).await?;
        let mut tokens = vec![imap::sealed()];
        tokens.extend(imap::criteria(&others, lease.conn.caps.gmail)?);
        let mut uids = lease.conn.search(&tokens).await?;
        uids.truncate(MAX_SEALED);
        let rows = self.rows_by_uid(&mut lease.conn, source, &uids).await?;
        lease.done();
        let mut out = vec![];
        // Peu à la fois : chacun peut demander un téléchargement et un calcul de clé.
        for group in rows.chunks(3) {
            let found = join_all(group.iter().map(async |r| {
                let m = at(r);
                let known = lock(&self.sealed).get(&m);
                let text = match known {
                    Some(t) => t,
                    None if r.size > MAX_SEALED_SIZE => return None,
                    None => self.reveal(&m).await?,
                };
                text.matches(q).then_some(r.uid)
            }))
            .await;
            out.extend(found.into_iter().flatten());
        }
        Ok(out)
    }

    /// Texte d'un message chiffré, retenu en mémoire pour les recherches suivantes.
    async fn reveal(&self, m: &MsgRef) -> Option<Arc<Sealed>> {
        let l = self.load(m).await.ok()?;
        if !l
            .security
            .as_ref()
            .is_some_and(|s| s.encrypted && s.error.is_none())
        {
            return None;
        }
        let people = std::iter::once(&l.row.from)
            .chain(&l.row.to)
            .chain(&l.row.cc);
        let people: String = people
            .map(|p| format!("{} {}\n", p.name, p.email))
            .collect();
        let mut text = format!("{}\n{people}{}", l.row.subject, l.plain()).to_lowercase();
        let mut end = text.len().min(MAX_SEALED_TEXT);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        let s = Arc::new(Sealed {
            subject: l.row.subject.to_lowercase(),
            text,
        });
        let weight = s.subject.len() + s.text.len() + 128;
        lock(&self.sealed).insert(m.clone(), s.clone(), weight);
        Some(s)
    }

    async fn part(&self, c: &Cursor, query: &Query, filter: &Filter, limit: usize) -> Result<Part> {
        let source = c.source.clone();
        // Avant de prendre une connexion : cette recherche en demande elle-même.
        let sealed = if c.before == u32::MAX {
            self.sealed(&source, query).await.unwrap_or_default()
        } else {
            vec![]
        };
        let mut lease = self.lease(&source.account, Some(&source.folder)).await?;
        let conn = &mut lease.conn;
        let first = c.before == u32::MAX;
        if first {
            let m = conn.select(&source.folder).await?;
            lock(&self.folders).entry(&source).sync(
                m.uid_validity.unwrap_or(0),
                m.uid_next.unwrap_or(0),
                m.exists,
            );
            if m.exists == 0 {
                lease.done();
                self.set_top(&source, Top::default());
                return Ok(Part {
                    source,
                    rows: vec![],
                    floor: 0,
                });
            }
        }
        let plain = *query == Query::default();
        // Ouverture d'un dossier : les derniers messages par numéro de séquence, sans demander
        // la liste complète des UID. Coût constant quelle que soit la taille de la boîte.
        if first && plain {
            let exists = lock(&self.folders).entry(&source).exists;
            let from = exists
                .saturating_sub(u32::try_from(limit).unwrap_or(200) - 1)
                .max(1);
            let rows = self.rows_by_seq(conn, &source, from, exists).await?;
            lease.done();
            // Une petite relève ne doit pas raccourcir la liste gardée.
            if limit >= 50 || from == 1 {
                let validity = lock(&self.folders).entry(&source).validity;
                let mut kept = rows.clone();
                kept.truncate(TOP);
                self.set_top(
                    &source,
                    Top {
                        validity,
                        rows: kept,
                    },
                );
            }
            let floor = if from == 1 {
                0
            } else {
                rows.last().map_or(0, |r| r.uid)
            };
            return Ok(Part {
                source,
                rows,
                floor,
            });
        }
        let tokens = imap::criteria(query, conn.caps.gmail)?;
        let key = format!("{tokens:?}{}", query.sealed);
        let cached = lock(&self.folders)
            .peek(&source)
            .and_then(|f| f.searches.get(&key).cloned());
        let uids = match cached {
            Some(u) if sealed.iter().all(|x| u.contains(x)) => u,
            _ => {
                let mut found = conn.search(&tokens).await?;
                found.extend(sealed);
                found.sort_unstable_by(|a, b| b.cmp(a));
                found.dedup();
                let found = Arc::new(found);
                let mut folders = lock(&self.folders);
                let state = folders.entry(&source);
                if state.searches.len() >= 8 {
                    state.searches.clear();
                }
                state.searches.insert(key, found.clone());
                found
            }
        };
        let start = uids.partition_point(|&u| u >= c.before);
        let (mut rows, mut pos) = (vec![], start);
        while rows.len() < limit && pos < uids.len() && pos - start < MAX_SCAN {
            let end = (pos + limit).min(uids.len());
            rows.extend(
                self.rows_by_uid(conn, &source, &uids[pos..end])
                    .await?
                    .into_iter()
                    .filter(|r| filter.keep(r)),
            );
            pos = end;
        }
        lease.done();
        let floor = if pos >= uids.len() { 0 } else { uids[pos - 1] };
        Ok(Part {
            source,
            rows,
            floor,
        })
    }

    async fn rows_by_seq(
        &self,
        conn: &mut Conn,
        s: &Source,
        from: u32,
        to: u32,
    ) -> Result<Vec<Row>> {
        if lock(&self.folders).entry(s).rows.is_empty() {
            let rows = imap::rows(&conn.fetch_seq(from, to, mime::ROW_QUERY).await?, s);
            return Ok(self.remember(s, rows));
        }
        // Dossier déjà vu : seuls les drapeaux ont pu changer pour les messages connus.
        let flags = conn.fetch_seq(from, to, "(UID FLAGS)").await?;
        self.refresh(conn, s, &flags).await
    }

    pub(crate) async fn rows_by_uid(
        &self,
        conn: &mut Conn,
        s: &Source,
        uids: &[u32],
    ) -> Result<Vec<Row>> {
        let known = {
            let mut folders = lock(&self.folders);
            let state = folders.entry(s);
            uids.iter().any(|u| state.rows.contains_key(u))
        };
        if !known {
            let rows = imap::rows(&conn.fetch(uids, mime::ROW_QUERY).await?, s);
            return Ok(self.remember(s, rows));
        }
        let flags = conn.fetch(uids, "(UID FLAGS)").await?;
        self.refresh(conn, s, &flags).await
    }

    async fn refresh(
        &self,
        conn: &mut Conn,
        s: &Source,
        flags: &[async_imap::types::Fetch],
    ) -> Result<Vec<Row>> {
        let (mut rows, mut missing) = (vec![], vec![]);
        {
            let mut folders = lock(&self.folders);
            let state = folders.entry(s);
            for f in flags {
                let Some(uid) = f.uid else { continue };
                if f.flags().any(|x| x == async_imap::types::Flag::Deleted) {
                    continue;
                }
                match state.rows.get_mut(&uid) {
                    Some(r) => {
                        mime::set_flags(r, f.flags());
                        rows.push(r.clone());
                    }
                    None => missing.push(uid),
                }
            }
        }
        rows.extend(self.remember(
            s,
            imap::rows(&conn.fetch(&missing, mime::ROW_QUERY).await?, s),
        ));
        rows.sort_unstable_by_key(|r| std::cmp::Reverse(r.uid));
        Ok(rows)
    }

    fn remember(&self, s: &Source, mut rows: Vec<Row>) -> Vec<Row> {
        rows.sort_unstable_by_key(|r| std::cmp::Reverse(r.uid));
        lock(&self.folders)
            .entry(s)
            .rows
            .extend(rows.iter().map(|r| (r.uid, r.clone())));
        rows
    }

    /// Correspondants déjà vus en mémoire, pour compléter les adresses.
    pub fn suggest(&self, text: &str) -> Vec<Person> {
        let needle = text.trim().to_lowercase();
        if needle.is_empty() {
            return vec![];
        }
        let mut found: HashMap<String, (Person, usize)> = HashMap::new();
        // Quelqu'un à qui l'on a déjà écrit passe avant un expéditeur de passage.
        for p in self.all_contacts() {
            let email = p.email.to_lowercase();
            if email.contains(&needle) || p.name.to_lowercase().contains(&needle) {
                found.insert(email, (p, 1_000));
            }
        }
        for r in lock(&self.folders).rows() {
            for p in std::iter::once(&r.from).chain(&r.to).chain(&r.cc) {
                let email = p.email.to_lowercase();
                if email.contains('@')
                    && (email.contains(&needle) || p.name.to_lowercase().contains(&needle))
                {
                    found.entry(email).or_insert_with(|| (p.clone(), 0)).1 += 1;
                }
            }
        }
        let mut v: Vec<_> = found.into_values().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.email.cmp(&b.0.email)));
        v.into_iter().take(8).map(|(p, _)| p).collect()
    }

    // ---- Messages ----------------------------------------------------------------------

    async fn load(&self, m: &MsgRef) -> Result<Arc<Loaded>> {
        if let Some(l) = lock(&self.bodies).get(m) {
            return Ok(l);
        }
        if let Some(s) = &self.store
            && let Some(id) = self.body_id(m)
            && let Some(l) = s
                .get(&m.account, "body", &id)
                .and_then(|d| Loaded::unpack(&d))
        {
            let l = Arc::new(self.unlock(l).await);
            lock(&self.bodies).insert(m.clone(), l.clone(), l.weight());
            return Ok(l);
        }
        let source = Source {
            account: m.account.clone(),
            folder: m.folder.clone(),
        };
        let gone = || Error::NotFound("ce message a été déplacé ou supprimé.".into());
        let mut lease = self.lease(&m.account, Some(&m.folder)).await?;
        let known = lock(&self.folders)
            .peek(&source)
            .and_then(|f| f.rows.get(&m.uid).cloned());
        let row = match known {
            Some(r) => r,
            None => self
                .rows_by_uid(&mut lease.conn, &source, &[m.uid])
                .await?
                .pop()
                .ok_or_else(gone)?,
        };
        let mut loaded = None;
        if row.size > SMALL {
            // Message lourd : on lit sa structure et on ne télécharge pas les pièces jointes.
            // Certains serveurs renvoient une structure invalide : on se rabat sur le tout.
            loaded = self
                .load_partial(&mut lease.conn, m.uid, &row)
                .await
                .ok()
                .flatten();
            if loaded.is_none() {
                drop(lease);
                lease = self.lease(&m.account, Some(&m.folder)).await?;
            }
        }
        let loaded = match loaded {
            Some(l) => l,
            None => {
                let f = lease.conn.fetch(&[m.uid], "(UID BODY.PEEK[])").await?;
                let raw = f.first().and_then(|f| f.body()).ok_or_else(gone)?.to_vec();
                mime::full(row, raw).ok_or_else(|| Error::invalid("Message illisible."))?
            }
        };
        lease.done();
        if let Some(r) = lock(&self.folders)
            .peek(&source)
            .and_then(|f| f.rows.get_mut(&m.uid))
        {
            r.has_attachments = loaded.row.has_attachments;
        }
        // La réserve garde le message tel que reçu : chiffré, il le reste sur le disque.
        self.keep_body(m, &loaded);
        let loaded = Arc::new(self.unlock(loaded).await);
        lock(&self.bodies).insert(m.clone(), loaded.clone(), loaded.weight());
        Ok(loaded)
    }

    async fn load_partial(&self, conn: &mut Conn, uid: u32, row: &Row) -> Result<Option<Loaded>> {
        let s = conn.fetch(&[uid], "(UID BODYSTRUCTURE)").await?;
        let Some(leaves) = s
            .first()
            .and_then(|f| f.bodystructure())
            .and_then(mime::leaves)
        else {
            return Ok(None);
        };
        // Une signature porte sur le message entier : il le faut au complet.
        if leaves.iter().any(|l| crypto::is_marker(&l.mime)) {
            return Ok(None);
        }
        let mut q = String::from("(UID BODY.PEEK[HEADER]");
        for l in leaves.iter().filter(|l| l.needed()) {
            let p = l.section();
            q.push_str(&format!(" BODY.PEEK[{p}.MIME] BODY.PEEK[{p}]"));
        }
        q.push(')');
        let f = conn.fetch(&[uid], &q).await?;
        Ok(f.first()
            .and_then(|f| mime::partial(row.clone(), f, leaves)))
    }

    pub async fn message(&self, m: &MsgRef, show_images: bool) -> Result<MessageView> {
        let loaded = self.load(m).await?;
        let s = self.config.get().settings;
        let trusted = s
            .trusted_senders
            .iter()
            .any(|t| t.eq_ignore_ascii_case(&loaded.row.from.email));
        // Message chiffré : une image distante pourrait en emporter des morceaux. Il faut un
        // accord à chaque fois, et S/MIME, qui n'a pas de contrôle d'intégrité, n'en a jamais.
        let images = match &loaded.security {
            Some(x) if x.encrypted => show_images && x.scheme == Scheme::Pgp,
            _ => show_images || s.remote_images || trusted,
        };
        let mut view = loaded.view(images);
        // Les drapeaux ont pu changer depuis la mise en cache du corps.
        let source = Source {
            account: m.account.clone(),
            folder: m.folder.clone(),
        };
        let live = lock(&self.folders)
            .peek(&source)
            .and_then(|f| f.rows.get(&m.uid).cloned());
        let known = live.or_else(|| self.top(&source)?.rows.into_iter().find(|r| r.uid == m.uid));
        if let Some(r) = known {
            // Objet chiffré : celui de la liste n'est qu'un remplaçant. Le vrai reste hors du cache.
            let sealed = view.security.as_ref().is_some_and(|s| s.encrypted);
            let subject = if sealed {
                view.row.subject
            } else {
                r.subject.clone()
            };
            // L'expéditeur est celui du message lu, le seul comparé à la signature : un serveur
            // malveillant pourrait en annoncer un autre dans la liste.
            let from = if view.row.from.email.is_empty() && view.security.is_none() {
                r.from.clone()
            } else {
                view.row.from
            };
            view.row = Row {
                has_attachments: view.row.has_attachments,
                subject,
                from,
                ..r
            };
        }
        let own = self.config.get().accounts.iter().any(|a| {
            std::iter::once(&a.email)
                .chain(&a.aliases)
                .any(|e| e.eq_ignore_ascii_case(&view.row.from.email))
        });
        if !own {
            view.lookalike = privacy::lookalike(&view.row.from, &self.all_contacts());
        }
        // Dans un brouillon, la demande est la nôtre. Un expéditeur usurpé n'aura pas de réponse.
        let refused = own || view.row.receipt_sent || view.row.is_list || loaded.forged();
        if refused && !view.row.draft {
            view.receipt = None;
        }
        Ok(view)
    }

    /// Répond à une demande de confirmation de lecture, ou l'écarte pour de bon.
    pub async fn answer_receipt(&self, m: &MsgRef, send: bool) -> Result<()> {
        if send {
            let view = self.message(m, false).await?;
            let to = view
                .receipt
                .filter(|_| !view.row.draft)
                .ok_or_else(|| Error::NotFound("cette demande de confirmation".into()))?;
            let account = self.config.account(&m.account)?;
            let ours = |e: &str| {
                std::iter::once(&account.email)
                    .chain(&account.aliases)
                    .any(|a| a.eq_ignore_ascii_case(e))
            };
            let row = self.row(m).await?;
            let from = row.to.iter().chain(&row.cc).find(|p| ours(&p.email));
            let from = from.map_or(account.email.clone(), |p| p.email.clone());
            let mut built = compose::receipt(&account, &from, &to, &row)?;
            let cred = self.credential(&account).await?;
            let sent = compose::send(&account, &cred, &built).await;
            // La norme veut un expéditeur vide ; des fournisseurs le refusent.
            if matches!(sent, Err(Error::Smtp(_))) {
                built.name_sender(&from)?;
                compose::send(&account, &cred, &built).await?;
            } else {
                sent?;
            }
        }
        // Un serveur sans mots-clés ne retient pas la réponse : ce n'est pas un échec d'envoi.
        let kept = self
            .mark(std::slice::from_ref(m), mime::RECEIPT_SENT, true)
            .await;
        if send { Ok(()) } else { kept }
    }

    /// Ligne d'un message, relue au serveur si elle n'est pas connue.
    pub async fn row(&self, m: &MsgRef) -> Result<Row> {
        let source = Source {
            account: m.account.clone(),
            folder: m.folder.clone(),
        };
        let known = lock(&self.folders)
            .peek(&source)
            .and_then(|f| f.rows.get(&m.uid).cloned());
        if let Some(r) = known {
            return Ok(r);
        }
        let mut lease = self.lease(&m.account, Some(&m.folder)).await?;
        let row = self
            .rows_by_uid(&mut lease.conn, &source, &[m.uid])
            .await?
            .pop();
        lease.done();
        row.ok_or_else(|| Error::NotFound("ce message a été déplacé ou supprimé.".into()))
    }

    /// Retrouve un message par son identifiant, qui survit aux déplacements.
    pub async fn find(&self, account: &str, folder: &str, id: &str) -> Result<Option<MsgRef>> {
        if id.is_empty() {
            return Ok(None);
        }
        let mut lease = self.lease(account, Some(folder)).await?;
        // Une connexion en réserve peut ignorer les derniers arrivés.
        lease.conn.select(folder).await?;
        let uids = lease.conn.search(&[imap::header("MESSAGE-ID", id)]).await?;
        lease.done();
        Ok(uids.first().map(|&uid| MsgRef {
            account: account.into(),
            folder: folder.into(),
            uid,
        }))
    }

    /// Toute la conversation, nos réponses comprises, du plus ancien au plus récent.
    pub async fn conversation(&self, m: &MsgRef) -> Result<Vec<Row>> {
        let row = self.row(m).await?;
        let mut ids: Vec<String> = row.references.iter().rev().take(12).cloned().collect();
        ids.push(row.message_id.clone());
        ids.retain(|i| !i.is_empty());
        if ids.is_empty() {
            return Ok(vec![row]);
        }
        let folders = self.folders(&m.account, false).await?;
        let has = |r: Role| {
            folders
                .iter()
                .find(|f| f.role == Some(r))
                .map(|f| f.path.clone())
        };
        // Gmail : « Tous les messages » contient tout, sans doublon.
        let mut places: Vec<String> = match has(Role::All) {
            Some(all) => vec![all],
            None => [Role::Inbox, Role::Sent, Role::Archive]
                .into_iter()
                .filter_map(has)
                .collect(),
        };
        if !places.contains(&m.folder) && has(Role::All).is_none() {
            places.push(m.folder.clone());
        }
        let query = imap::related(&ids);
        let search = async |folder: String| -> Result<Vec<Row>> {
            let source = Source {
                account: m.account.clone(),
                folder,
            };
            let mut lease = self.lease(&m.account, Some(&source.folder)).await?;
            let mut uids = lease.conn.search(&query).await?;
            uids.truncate(100);
            let rows = self.rows_by_uid(&mut lease.conn, &source, &uids).await?;
            lease.done();
            Ok(rows)
        };
        let found = join_all(places.into_iter().map(search)).await;
        let mut out: Vec<Row> = vec![row];
        for r in found.into_iter().flatten().flatten() {
            // Le même message peut exister dans deux dossiers.
            if !out.iter().any(|o| o.message_id == r.message_id) {
                out.push(r);
            }
        }
        out.sort_by_key(|r| r.date);
        Ok(out)
    }

    /// Source brute du message (affichage du code source, export `.eml`).
    pub async fn raw(&self, m: &MsgRef) -> Result<Vec<u8>> {
        let mut lease = self.lease(&m.account, Some(&m.folder)).await?;
        let f = lease.conn.fetch(&[m.uid], "(UID BODY.PEEK[])").await?;
        let raw = f.first().and_then(|f| f.body()).map(<[u8]>::to_vec);
        lease.done();
        raw.ok_or_else(|| Error::NotFound("ce message a été déplacé ou supprimé.".into()))
    }

    pub async fn attachment(&self, m: &MsgRef, part: &str) -> Result<Vec<u8>> {
        let missing = || Error::NotFound("pièce jointe".into());
        if part.starts_with('p') {
            return self.load(m).await?.local_part(part).ok_or_else(missing);
        }
        let path: Vec<u32> = part
            .split('.')
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(|_| missing())?;
        let p = mime::section(&path);
        let mut lease = self.lease(&m.account, Some(&m.folder)).await?;
        let q = format!("(UID BODY.PEEK[{p}.MIME] BODY.PEEK[{p}])");
        let f = lease.conn.fetch(&[m.uid], &q).await?;
        let data = f.first().and_then(|f| mime::part(f, &path));
        lease.done();
        data.ok_or_else(missing)
    }

    // ---- Actions -----------------------------------------------------------------------

    fn group(messages: &[MsgRef]) -> BTreeMap<(String, String), Vec<u32>> {
        let mut out: BTreeMap<_, Vec<u32>> = BTreeMap::new();
        for m in messages {
            out.entry((m.account.clone(), m.folder.clone()))
                .or_default()
                .push(m.uid);
        }
        out
    }

    /// Ajoute ou retire des drapeaux : `seen`, `flagged`, `answered` ou une étiquette.
    pub async fn mark(&self, messages: &[MsgRef], flag: &str, on: bool) -> Result<()> {
        let name = match flag {
            "seen" => "\\Seen",
            "flagged" => "\\Flagged",
            "answered" => "\\Answered",
            mime::RECEIPT_SENT => mime::RECEIPT_SENT,
            tag => imap::keyword(tag)?,
        };
        let sign = if on { '+' } else { '-' };
        for ((account, folder), uids) in Self::group(messages) {
            let mut lease = self.lease(&account, Some(&folder)).await?;
            lease
                .conn
                .store(&uids, &format!("{sign}FLAGS.SILENT ({name})"))
                .await?;
            lease.done();
            let set = |r: &mut Row| match flag {
                "seen" => r.seen = on,
                "flagged" => r.flagged = on,
                "answered" => r.answered = on,
                mime::RECEIPT_SENT => r.receipt_sent = on,
                tag => {
                    r.tags.retain(|t| t != tag);
                    if on {
                        r.tags.push(tag.into());
                    }
                }
            };
            let source = Source { account, folder };
            if let Some(state) = lock(&self.folders).peek(&source) {
                state.searches.clear();
                for u in &uids {
                    if let Some(r) = state.rows.get_mut(u) {
                        set(r);
                    }
                }
            }
            let uids: HashSet<u32> = uids.into_iter().collect();
            self.edit_top(&source, |rows| {
                rows.iter_mut()
                    .filter(|r| uids.contains(&r.uid))
                    .for_each(set);
            });
        }
        Ok(())
    }

    /// Marque comme lu tout le contenu de ces dossiers, même ce qui n'est pas affiché.
    pub async fn read_all(&self, sources: &[Source]) -> Result<usize> {
        let mut total = 0;
        for Source { account, folder } in sources {
            let mut lease = self.lease(account, Some(folder)).await?;
            let uids = lease
                .conn
                .search(&[imap::Token::Raw("UNSEEN".into())])
                .await?;
            lease.done();
            let messages: Vec<MsgRef> = uids
                .into_iter()
                .map(|uid| MsgRef {
                    account: account.clone(),
                    folder: folder.clone(),
                    uid,
                })
                .collect();
            self.mark(&messages, "seen", true).await?;
            total += messages.len();
        }
        Ok(total)
    }

    fn dropped(&self, account: &str, folder: &str, uids: &[u32]) {
        let source = Source {
            account: account.into(),
            folder: folder.into(),
        };
        if let Some(s) = &self.store {
            for &uid in uids {
                let m = MsgRef {
                    account: account.into(),
                    folder: folder.into(),
                    uid,
                };
                if let Some(id) = self.body_id(&m) {
                    s.remove(account, "body", &id);
                }
            }
        }
        if let Some(state) = lock(&self.folders).peek(&source) {
            state.remove(uids);
        }
        let gone: HashSet<u32> = uids.iter().copied().collect();
        self.edit_top(&source, |rows| rows.retain(|r| !gone.contains(&r.uid)));
        let kept =
            |k: &MsgRef| k.account != account || k.folder != folder || !uids.contains(&k.uid);
        lock(&self.bodies).retain(kept);
        lock(&self.sealed).retain(kept);
    }

    /// Déplace vers un dossier du même compte.
    pub async fn move_messages(&self, messages: &[MsgRef], dest: &str) -> Result<Vec<Moved>> {
        let mut moved = vec![];
        for ((account, folder), uids) in Self::group(messages) {
            if folder == dest {
                continue;
            }
            if !self
                .folders(&account, false)
                .await?
                .iter()
                .any(|f| f.path == dest && f.selectable)
            {
                return Err(Error::NotFound(format!(
                    "dossier « {dest} » dans ce compte"
                )));
            }
            let mut lease = self.lease(&account, Some(&folder)).await?;
            let source = Source {
                account: account.clone(),
                folder: folder.clone(),
            };
            // Les UID changent à l'arrivée : de quoi retrouver ces messages pour annuler.
            let ids: Vec<String> = {
                let mut folders = lock(&self.folders);
                let state = folders.entry(&source);
                uids.iter()
                    .filter_map(|u| state.rows.get(u))
                    .map(|r| r.message_id.clone())
                    .filter(|i| !i.is_empty())
                    .collect()
            };
            let first = lease
                .conn
                .session
                .status(dest, "(UIDNEXT)")
                .await
                .ok()
                .and_then(|m| m.uid_next)
                .unwrap_or(u32::MAX);
            if dest.eq_ignore_ascii_case("INBOX") {
                let mut placed = lock(&self.placed);
                if placed.len() > 10_000 {
                    placed.clear();
                }
                placed.extend(ids.iter().cloned());
            }
            lease.conn.move_to(&uids, dest).await?;
            lease.done();
            self.dropped(&account, &folder, &uids);
            moved.push(Moved {
                account,
                from: folder,
                to: dest.into(),
                first,
                ids,
            });
        }
        Ok(moved)
    }

    /// Annule des déplacements. Renvoie le nombre de messages remis à leur place.
    pub async fn undo_move(&self, moved: &[Moved]) -> Result<usize> {
        let mut total = 0;
        for m in moved {
            let mut left: HashSet<&str> = m.ids.iter().map(String::as_str).collect();
            let mut uids = vec![];
            let source = Source {
                account: m.account.clone(),
                folder: m.to.clone(),
            };
            let mut lease = self.lease(&m.account, Some(&m.to)).await?;
            lease.conn.select(&m.to).await?;
            if m.first < u32::MAX {
                let q = imap::Token::Raw(format!("UID {}:*", m.first));
                let recent = lease.conn.search(&[q]).await?;
                for r in self.rows_by_uid(&mut lease.conn, &source, &recent).await? {
                    if left.remove(r.message_id.as_str()) {
                        uids.push(r.uid);
                    }
                }
            }
            // Gmail archive sans créer de nouvel exemplaire : recherche une à une, bornée.
            for id in left.into_iter().take(100) {
                let found = lease.conn.search(&[imap::header("MESSAGE-ID", id)]).await?;
                uids.extend(found.first());
            }
            lease.done();
            let refs: Vec<MsgRef> = uids
                .into_iter()
                .map(|uid| MsgRef {
                    account: m.account.clone(),
                    folder: m.to.clone(),
                    uid,
                })
                .collect();
            total += refs.len();
            self.move_messages(&refs, &m.from).await?;
        }
        Ok(total)
    }

    /// Déplace vers un autre compte : copie d'abord, puis met l'original à la corbeille.
    pub async fn transfer(&self, messages: &[MsgRef], account: &str, folder: &str) -> Result<()> {
        for m in messages {
            if m.account == account {
                self.move_messages(std::slice::from_ref(m), folder).await?;
                continue;
            }
            let row = self.row(m).await?;
            let raw = self.raw(m).await?;
            let mut flags: Vec<&str> = vec![];
            for (on, name) in [
                (row.seen, "\\Seen"),
                (row.flagged, "\\Flagged"),
                (row.answered, "\\Answered"),
            ] {
                if on {
                    flags.push(name);
                }
            }
            flags.extend(row.tags.iter().filter_map(|t| imap::keyword(t).ok()));
            let date = imap::internal_date(row.date);
            let mut lease = self.lease(account, None).await?;
            let flags = format!("({})", flags.join(" "));
            tokio::time::timeout(
                Duration::from_secs(600),
                lease
                    .conn
                    .session
                    .append(folder, Some(&flags), Some(&date), raw),
            )
            .await??;
            lease.done();
            self.move_to_role(std::slice::from_ref(m), Role::Trash)
                .await?;
        }
        Ok(())
    }

    /// Déplace vers le dossier spécial de chaque compte (archive, indésirables, corbeille…).
    pub async fn move_to_role(&self, messages: &[MsgRef], role: Role) -> Result<Vec<Moved>> {
        let mut moved = vec![];
        for ((account, folder), uids) in Self::group(messages) {
            let dest = self.need_role(&account, role).await?;
            let refs: Vec<MsgRef> = uids
                .into_iter()
                .map(|uid| MsgRef {
                    account: account.clone(),
                    folder: folder.clone(),
                    uid,
                })
                .collect();
            moved.extend(self.move_messages(&refs, &dest).await?);
        }
        Ok(moved)
    }

    /// Suppression définitive. Refusée hors corbeille et indésirables : ailleurs, on passe par
    /// la corbeille, donc toute suppression reste réversible.
    pub async fn purge(&self, messages: &[MsgRef]) -> Result<()> {
        for ((account, folder), uids) in Self::group(messages) {
            let role = self
                .folders(&account, false)
                .await?
                .into_iter()
                .find(|f| f.path == folder)
                .and_then(|f| f.role);
            if !matches!(role, Some(Role::Trash | Role::Junk | Role::Drafts)) {
                return Err(Error::Denied(
                    "placez d'abord ces messages dans la corbeille.".into(),
                ));
            }
            let mut lease = self.lease(&account, Some(&folder)).await?;
            lease.conn.expunge(&uids).await?;
            lease.done();
            self.dropped(&account, &folder, &uids);
        }
        Ok(())
    }

    /// Vide la corbeille ou les indésirables d'un compte.
    pub async fn empty(&self, account: &str, role: Role) -> Result<usize> {
        if !matches!(role, Role::Trash | Role::Junk) {
            return Err(Error::Denied(
                "seuls la corbeille et les indésirables se vident.".into(),
            ));
        }
        let Some(folder) = self.role(account, role).await? else {
            return Ok(0);
        };
        let mut lease = self.lease(account, Some(&folder)).await?;
        let uids = lease.conn.search(&[imap::Token::Raw("ALL".into())]).await?;
        if !uids.is_empty() {
            lease.conn.expunge(&uids).await?;
        }
        lease.done();
        self.dropped(account, &folder, &uids);
        Ok(uids.len())
    }

    // ---- Envoi -------------------------------------------------------------------------

    async fn files(&self, d: &Draft, mut files: Vec<File>) -> Result<Vec<File>> {
        for f in &d.forwarded {
            files.push(File {
                name: f.name.clone(),
                mime: f.mime.clone(),
                data: self.attachment(&f.message, &f.part).await?,
            });
        }
        Ok(files)
    }

    /// Envoie, puis range la copie. `Ok(Some(message))` : parti, mais une étape annexe a échoué.
    /// Ne jamais renvoyer d'erreur après l'envoi : l'utilisateur enverrait deux fois.
    pub async fn send(&self, d: &Draft, files: Vec<File>) -> Result<Option<String>> {
        let account = self.config.account(&d.account)?;
        let built = compose::build(&account, d, self.files(d, files).await?, true)?;
        let built = self.secure(&account, d, built, false)?;
        compose::send(&account, &self.credential(&account).await?, &built).await?;
        self.learn(&account.id, d.to.iter().chain(&d.cc).chain(&d.bcc));
        Ok(self
            .after_sending(&account, &built, d.replied.as_ref(), d.draft.as_ref())
            .await)
    }

    /// Copie dans Envoyés, marque « répondu », efface le brouillon.
    pub(crate) async fn after_sending(
        &self,
        account: &Account,
        built: &compose::Built,
        replied: Option<&MsgRef>,
        draft: Option<&MsgRef>,
    ) -> Option<String> {
        let mut warning = None;
        // Gmail et Outlook rangent eux-mêmes la copie envoyée.
        let automatic =
            account.imap.host == "imap.gmail.com" || account.imap.host.ends_with("office365.com");
        if !automatic
            && let Err(e) = self
                .append(&account.id, Role::Sent, "(\\Seen)", &built.raw)
                .await
        {
            warning = Some(format!("Message envoyé, mais non copié dans Envoyés : {e}"));
        }
        if let Some(r) = replied {
            let _ = self.mark(std::slice::from_ref(r), "answered", true).await;
        }
        if let Some(old) = draft {
            self.replace_draft(old).await;
        }
        warning
    }

    /// Efface une version dépassée d'un brouillon, et l'envoi programmé qui la visait.
    async fn replace_draft(&self, old: &MsgRef) {
        if self
            .config
            .get()
            .later
            .iter()
            .any(|l| l.kind == LaterKind::Send)
            && let Ok(row) = self.row(old).await
        {
            let _ = self.config.update(|c| {
                c.later.retain(|l| {
                    l.kind != LaterKind::Send
                        || l.account != old.account
                        || l.message_id != row.message_id
                });
                Ok(())
            });
        }
        let _ = self.purge(std::slice::from_ref(old)).await;
    }

    async fn append(&self, account: &str, role: Role, flags: &str, raw: &[u8]) -> Result<MsgRef> {
        let folder = self.need_role(account, role).await?;
        let mut lease = self.lease(account, Some(&folder)).await?;
        tokio::time::timeout(
            Duration::from_secs(600),
            lease.conn.session.append(&folder, Some(flags), None, raw),
        )
        .await??;
        // Retrouve l'UID par le Message-ID que nous venons de générer.
        let id = mail_parser::MessageParser::default()
            .parse_headers(raw)
            .and_then(|m| m.message_id().map(str::to_string))
            .unwrap_or_default();
        lease.conn.select(&folder).await?;
        let q = imap::Token::Raw(format!(
            "HEADER MESSAGE-ID \"{}\"",
            id.replace(['"', '\\'], "")
        ));
        let uid = lease.conn.search(&[q]).await?.first().copied().unwrap_or(0);
        lease.done();
        Ok(MsgRef {
            account: account.into(),
            folder,
            uid,
        })
    }

    /// Enregistre le brouillon sur le serveur et remplace la version précédente. Destiné à être
    /// chiffré, il l'est déjà, pour nous seuls.
    pub async fn save_draft(&self, d: &Draft, files: Vec<File>) -> Result<MsgRef> {
        self.store_draft(d, files, true).await
    }

    /// Message prêt à partir tel quel, pour un envoi programmé.
    pub(crate) async fn save_final(&self, d: &Draft, files: Vec<File>) -> Result<MsgRef> {
        self.store_draft(d, files, false).await
    }

    async fn store_draft(&self, d: &Draft, files: Vec<File>, only_me: bool) -> Result<MsgRef> {
        let account = self.config.account(&d.account)?;
        let built = compose::build(&account, d, self.files(d, files).await?, false)?;
        let built = self.secure(&account, d, built, only_me)?;
        let saved = self
            .append(&account.id, Role::Drafts, "(\\Draft \\Seen)", &built.raw)
            .await?;
        if let Some(old) = &d.draft {
            self.replace_draft(old).await;
        }
        Ok(saved)
    }

    // ---- Règles ------------------------------------------------------------------------

    /// Applique les règles actives. Renvoie les messages restés en place et les règles en échec.
    pub async fn apply_rules(&self, rows: Vec<Row>) -> Result<(Vec<Row>, Vec<String>)> {
        let rules = self.config.get().rules;
        let read = rules.iter().any(Rule::needs_body);
        let (mut kept, mut problems) = (vec![], vec![]);
        let all: HashSet<MsgRef> = rows.iter().map(at).collect();
        for mut row in rows {
            let body = if read {
                self.load(&at(&row))
                    .await
                    .map(|l| l.plain())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let mut moved = false;
            for action in rules::evaluate(&rules, &row, &body) {
                match self.act(&action, &mut row).await {
                    Ok(gone) => moved |= gone,
                    // Panne de réseau : toute la relève sera refaite, sauf les transferts partis.
                    Err(e) if unreachable(&e) => return Err(e),
                    // Une règle défectueuse ne doit pas empêcher de recevoir les mails.
                    Err(e) => {
                        let text = format!("Une règle n'a pas pu s'appliquer. {e}");
                        if !problems.contains(&text) {
                            problems.push(text);
                        }
                    }
                }
            }
            if !moved {
                kept.push(row);
            }
        }
        lock(&self.forwarded).retain(|(m, _)| !all.contains(m));
        Ok((kept, problems))
    }

    /// Exécute une action ; vrai si le message a quitté le dossier.
    async fn act(&self, action: &Action, row: &mut Row) -> Result<bool> {
        let m = [at(row)];
        let role = match action {
            Action::MarkRead => {
                self.mark(&m, "seen", true).await?;
                row.seen = true;
                return Ok(false);
            }
            Action::Flag => {
                self.mark(&m, "flagged", true).await?;
                return Ok(false);
            }
            Action::Tag(t) => {
                self.mark(&m, t, true).await?;
                return Ok(false);
            }
            Action::Forward(to) => {
                let done = (at(row), to.clone());
                if !lock(&self.forwarded).contains(&done) {
                    self.auto_forward(row, to).await?;
                    lock(&self.forwarded).insert(done);
                }
                return Ok(false);
            }
            Action::Move(f) => {
                self.move_messages(&m, f).await?;
                return Ok(*f != row.folder);
            }
            Action::Archive => Role::Archive,
            Action::Trash => Role::Trash,
            Action::Junk => Role::Junk,
        };
        self.move_to_role(&m, role).await?;
        Ok(true)
    }

    async fn auto_forward(&self, row: &Row, to: &str) -> Result<()> {
        let same = |a: &str| a.trim().eq_ignore_ascii_case(&row.from.email);
        // Nos propres messages et ceux du destinataire ne repartent pas : sinon, boucle sans fin.
        if same(to) || self.config.get().accounts.iter().any(|a| same(&a.email)) {
            return Ok(());
        }
        let m = at(row);
        let view = self.message(&m, true).await?;
        if view.security.as_ref().is_some_and(|x| x.encrypted) {
            return Err(Error::Denied(
                "un message chiffré ne se transfère pas automatiquement.".into(),
            ));
        }
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;");
        let body = view
            .html
            .unwrap_or_else(|| format!("<p>{}</p>", esc(&view.text).replace('\n', "<br>")));
        let d = Draft {
            account: row.account.clone(),
            to: vec![Person {
                name: String::new(),
                email: to.trim().into(),
            }],
            subject: format!("Tr: {}", row.subject),
            html: format!(
                "<p>Transféré automatiquement. De : {} &lt;{}&gt;</p>{body}",
                esc(&row.from.name),
                esc(&row.from.email)
            ),
            forwarded: view
                .attachments
                .into_iter()
                .filter(|a| !a.inline)
                .map(|a| compose::Forwarded {
                    message: m.clone(),
                    part: a.part,
                    name: a.name,
                    mime: a.mime,
                })
                .collect(),
            ..Draft::default()
        };
        self.send(&d, vec![]).await.map(drop)
    }

    /// Parmi les derniers mails reçus, ceux que la règle attraperait. Ne modifie rien.
    pub async fn try_rule(&self, rule: &Rule) -> Result<Vec<Row>> {
        rule.validate()?;
        let accounts = self.config.get().accounts;
        let sources = accounts
            .into_iter()
            .filter(|a| a.enabled && rule.account.as_ref().is_none_or(|r| *r == a.id))
            .map(|a| Source {
                account: a.id,
                folder: "INBOX".into(),
            })
            .collect();
        let rule = Rule {
            enabled: true,
            ..rule.clone()
        };
        // Lire le texte coûte un téléchargement par mail : essai plus court.
        let limit = if rule.needs_body() { 40 } else { 200 };
        let page = self.list(sources, None, Query::default(), limit).await?;
        let mut out = vec![];
        for row in page.rows {
            let body = if rule.needs_body() {
                self.load(&at(&row)).await?.plain()
            } else {
                String::new()
            };
            if rule.matches(&row, &body) {
                out.push(row);
            }
        }
        Ok(out)
    }

    pub(crate) fn mark_of(&self, s: &Source) -> Option<Mark> {
        let known = lock(&self.marks).get(s).copied();
        known.or_else(|| self.store.as_ref()?.get_json(&s.account, "mark", &s.folder))
    }

    fn drop_mark(&self, s: &Source) {
        lock(&self.marks).remove(s);
        if let Some(store) = &self.store {
            store.remove(&s.account, "mark", &s.folder);
        }
    }

    /// Avance le repère ; il ne recule que si le dossier a été renuméroté.
    pub(crate) fn set_mark(&self, s: &Source, new: Mark) {
        let mut marks = lock(&self.marks);
        let old = marks.entry(s.clone()).or_insert(new);
        if old.validity != new.validity || new.uid > old.uid {
            *old = new;
        }
        if let Some(store) = &self.store {
            store.put_json(&s.account, "mark", &s.folder, old);
        }
    }

    /// Nouveaux messages au-dessus de `after`, les plus anciens d'abord s'ils sont nombreux. Les
    /// règles ne trient que la réception.
    pub async fn arrivals(&self, source: &Source, after: Mark) -> Result<Arrivals> {
        let mut lease = self.lease(&source.account, Some(&source.folder)).await?;
        let m = lease.conn.select(&source.folder).await?;
        let validity = m.uid_validity.unwrap_or(0);
        if !after.holds(&m) {
            // Dossier renuméroté : impossible de dire ce qui est nouveau. On repart du dernier
            // message, sinon plus aucun n'arriverait.
            let last = if m.exists > 0 {
                let q = imap::Token::Raw("UID *".into());
                lease.conn.search(&[q]).await?.first().copied()
            } else {
                None
            };
            lease.done();
            let next = m.uid_next.unwrap_or(0);
            lock(&self.folders)
                .entry(source)
                .sync(validity, next, m.exists);
            lock(&self.bodies).retain(|k| k.account != source.account || k.folder != source.folder);
            let top = Mark {
                validity,
                uid: last.unwrap_or(0).max(next.saturating_sub(1)),
            };
            self.set_mark(source, top);
            return Ok(Arrivals {
                top,
                more: false,
                rows: vec![],
                problems: vec![],
            });
        }
        let q = imap::Token::Raw(format!("UID {}:*", after.uid.saturating_add(1)));
        // « n:* » renvoie toujours au moins le dernier message, même plus ancien.
        let mut uids: Vec<u32> = lease
            .conn
            .search(&[q])
            .await?
            .into_iter()
            .filter(|u| *u > after.uid)
            .collect();
        let waiting = uids.len().saturating_sub(ARRIVALS);
        let uids = uids.split_off(waiting);
        let rows = imap::rows(&lease.conn.fetch(&uids, mime::ROW_QUERY).await?, source);
        lease.done();
        let top = Mark {
            validity,
            uid: uids.first().copied().unwrap_or(after.uid),
        };
        let mut rows = self.remember(source, rows);
        {
            let mut placed = lock(&self.placed);
            rows.retain(|r| !placed.remove(&r.message_id));
        }
        let (rows, problems) = if source.folder.eq_ignore_ascii_case("INBOX") {
            self.apply_rules(rows).await?
        } else {
            (rows, vec![])
        };
        self.set_mark(source, top);
        Ok(Arrivals {
            top,
            more: waiting > 0,
            rows,
            problems,
        })
    }

    // ---- Export ------------------------------------------------------------------------

    /// Envoie l'export à sa propre adresse. Le fichier est chiffré avant de partir : le serveur
    /// de messagerie n'en voit pas le contenu.
    pub async fn mail_export(&self, account: &str, password: &str) -> Result<Option<String>> {
        let data = self.export(password)?;
        let a = self.config.account(account)?;
        let draft = Draft {
            account: a.id.clone(),
            from: a.email.clone(),
            to: vec![Person {
                name: a.name,
                email: a.email,
            }],
            subject: "Mes comptes Pocket Mail".into(),
            html: "<p>Enregistrez la pièce jointe sur le nouvel appareil, puis importez-la dans \
                   Pocket Mail avec le mot de passe choisi à l'export.</p>\
                   <p>Supprimez ce message ensuite.</p>"
                .into(),
            ..Default::default()
        };
        let file = File {
            name: "mes-comptes.pocketmail".into(),
            mime: "application/octet-stream".into(),
            data,
        };
        self.send(&draft, vec![file]).await
    }

    pub fn export(&self, password: &str) -> Result<Vec<u8>> {
        let mut config = self.config.get();
        // Deux appareils enverraient le même message programmé.
        config.later.clear();
        let mut secrets = BTreeMap::new();
        for a in &mut config.accounts {
            if a.auth == AuthKind::Password {
                if let Some(s) = self.secrets.get(&secret_key(&a.id))? {
                    secrets.insert(secret_key(&a.id), s);
                }
            } else {
                a.needs_auth = true;
            }
        }
        if let Some(s) = self.secrets.get(GOOGLE_SECRET)? {
            secrets.insert(GOOGLE_SECRET.into(), s);
        }
        for a in config.accounts.iter().filter(|a| !a.client_id.is_empty()) {
            let key = google_secret(&a.client_id);
            if let Some(s) = self.secrets.get(&key)? {
                secrets.insert(key, s);
            }
        }
        // Sans ses clés, le nouvel appareil ne pourrait pas lire les messages chiffrés.
        for name in self.own_key_names() {
            if let Some(s) = self.secrets.get(&name)? {
                secrets.insert(name, s);
            }
        }
        backup::seal(&backup::Bundle { config, secrets }, password)
    }

    /// Ajoute les comptes de l'export ; ceux déjà présents sur ce PC sont conservés tels quels.
    /// Renvoie le nombre de comptes ajoutés.
    pub fn import(&self, data: &[u8], password: &str) -> Result<usize> {
        let bundle = backup::open(data, password)?;
        let Config {
            accounts,
            mut settings,
            rules,
            later: _,
            keys,
        } = bundle.config;
        // L'accès d'une IA se redonne explicitement sur chaque PC.
        settings.mcp = McpSettings::default();
        for a in &accounts {
            tls::check(&a.imap)?;
            tls::check(&a.smtp)?;
        }
        rules.iter().try_for_each(Rule::validate)?;
        let present: Vec<String> = self
            .config
            .get()
            .accounts
            .iter()
            .map(|a| a.email.to_lowercase())
            .collect();
        let fresh: Vec<Account> = accounts
            .into_iter()
            .filter(|a| !present.contains(&a.email.to_lowercase()))
            .collect();
        for (key, value) in &bundle.secrets {
            let wanted = |a: &Account| {
                secret_key(&a.id) == *key
                    || (!a.client_id.is_empty() && google_secret(&a.client_id) == *key)
            };
            if key == GOOGLE_SECRET || fresh.iter().any(wanted) {
                self.secrets.set(key, value)?;
            }
        }
        for (key, value) in &bundle.secrets {
            // Une clé déjà présente ici n'est jamais remplacée.
            if crate::keys::is_own_key(key) && self.secrets.get(key)?.is_none() {
                self.secrets.set(key, value)?;
            }
        }
        let count = fresh.len();
        self.config.update(|c| {
            if c.accounts.is_empty() {
                c.settings = settings;
            }
            c.accounts.extend(fresh);
            for k in keys {
                if !c
                    .keys
                    .iter()
                    .any(|x| x.email == k.email && x.scheme == k.scheme)
                {
                    c.keys.push(k);
                }
            }
            for r in rules {
                if !c.rules.iter().any(|x| x.id == r.id) {
                    c.rules.push(r);
                }
            }
            Ok(())
        })?;
        Ok(count)
    }

    /// Ferme les connexions en réserve, par exemple au retour de veille.
    pub fn reset_connections(&self) {
        for live in lock(&self.live).values() {
            live.pool.clear();
        }
    }
}

/// Fusionne des listes par date sans changer l'ordre de chacune. Renvoie aussi le nombre de
/// lignes prises dans chaque liste.
fn merge(lists: Vec<&[Row]>, limit: usize) -> (Vec<Row>, Vec<usize>) {
    let mut heads = vec![0usize; lists.len()];
    let mut rows = Vec::with_capacity(limit);
    while rows.len() < limit {
        let best = (0..lists.len())
            .filter_map(|i| lists[i].get(heads[i]).map(|r| (r.date, i)))
            .max_by_key(|(d, _)| *d);
        let Some((_, i)) = best else { break };
        rows.push(lists[i][heads[i]].clone());
        heads[i] += 1;
    }
    (rows, heads)
}

pub(crate) fn at(r: &Row) -> MsgRef {
    MsgRef {
        account: r.account.clone(),
        folder: r.folder.clone(),
        uid: r.uid,
    }
}

/// Critères impossibles à exprimer au serveur, appliqués aux lignes reçues.
struct Filter {
    regex: Option<regex::Regex>,
    attachments: bool,
}

impl Filter {
    fn new(q: &Query) -> Result<Self> {
        let regex = match q.regex.trim() {
            "" => None,
            p => Some(
                RegexBuilder::new(p)
                    .case_insensitive(true)
                    .size_limit(1 << 20)
                    .build()
                    .map_err(|_| Error::invalid("Expression régulière invalide."))?,
            ),
        };
        Ok(Self {
            regex,
            attachments: q.attachments,
        })
    }

    fn keep(&self, r: &Row) -> bool {
        (!self.attachments || r.has_attachments)
            && self.regex.as_ref().is_none_or(|re| {
                re.is_match(&r.subject) || re.is_match(&r.from.name) || re.is_match(&r.from.email)
            })
    }
}
