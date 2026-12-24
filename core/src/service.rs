//! Façade utilisée par l'interface et par le serveur MCP.

use std::{
    collections::{BTreeMap, HashMap},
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
    imap::{self, Acquired, Conn, Credential, Lease, Pool},
    mime::{self, Loaded},
    model::*,
    oauth, provider,
    rules::{self, Action, Rule},
    secrets::SecretStore,
    tls,
};

const BODY_CACHE: usize = 48 << 20;
/// En dessous, télécharger tout d'un coup est plus rapide que d'interroger la structure.
const SMALL: u32 = 384 << 10;
const FOLDERS_TTL: Duration = Duration::from_secs(300);
/// Messages examinés au plus par appel pour les filtres appliqués localement (regex…).
const MAX_SCAN: usize = 2_000;
const GOOGLE_SECRET: &str = "oauth:google";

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

pub struct MailService {
    pub config: ConfigStore,
    secrets: Arc<dyn SecretStore>,
    http: reqwest::Client,
    live: Mutex<HashMap<String, Arc<Live>>>,
    folders: Mutex<Folders>,
    bodies: Mutex<Weighted<MsgRef, Arc<Loaded>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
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

impl MailService {
    pub fn open(config: impl Into<PathBuf>, secrets: Arc<dyn SecretStore>) -> Result<Self> {
        tls::init();
        let http = reqwest::Client::builder()
            .use_preconfigured_tls(tls::system()?)
            .https_only(true)
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| Error::invalid(e.to_string()))?;
        Ok(Self {
            config: ConfigStore::open(config)?,
            secrets,
            http,
            live: Mutex::default(),
            folders: Mutex::default(),
            bodies: Mutex::new(Weighted::new(BODY_CACHE)),
        })
    }

    // ---- Comptes -----------------------------------------------------------------------

    pub async fn discover(&self, email: &str) -> Result<provider::Provider> {
        let mut p = provider::discover(&self.http, email).await?;
        for &kind in &p.auth {
            if kind != AuthKind::Password && !self.oauth_client(kind)?.id.is_empty() {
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
        let client = self.oauth_client(account.auth)?;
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
    pub fn update_account(&self, account: Account) -> Result<()> {
        tls::check(&account.imap)?;
        tls::check(&account.smtp)?;
        let id = account.id.clone();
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

    pub fn remove_account(&self, id: &str) -> Result<()> {
        self.secrets.delete(&secret_key(id))?;
        self.config.update(|c| {
            c.accounts.retain(|a| a.id != id);
            c.rules.retain(|r| r.account.as_deref() != Some(id));
            Ok(())
        })?;
        self.forget(id);
        Ok(())
    }

    fn forget(&self, id: &str) {
        lock(&self.live).remove(id);
        lock(&self.folders).forget_account(id);
        lock(&self.bodies).retain(|k| k.account != id);
    }

    pub fn set_settings(&self, settings: Settings) -> Result<()> {
        self.config.update(|c| {
            c.settings = settings;
            Ok(())
        })
    }

    pub fn set_google_secret(&self, secret: &str) -> Result<()> {
        self.secrets.set(GOOGLE_SECRET, secret.trim())
    }

    pub fn set_rules(&self, rules: Vec<Rule>) -> Result<()> {
        rules.iter().try_for_each(Rule::validate)?;
        self.config.update(|c| {
            c.rules = rules;
            Ok(())
        })
    }

    fn oauth_client(&self, kind: AuthKind) -> Result<oauth::Client> {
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

    async fn credential(&self, account: &Account) -> Result<Credential> {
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
        let new = oauth::refresh(&self.http, &self.oauth_client(account.auth)?, &refresh).await?;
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

    async fn lease(&self, account: &str, folder: Option<&str>) -> Result<Lease> {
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
        lease.conn.session.rename(path, dest).await?;
        lease.done();
        self.stale_folders(account);
        Ok(())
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
        Ok(())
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
                    // Conservé pour que la page suivante retente cette source.
                    if c.before != u32::MAX {
                        next.push(c.clone());
                    }
                }
            }
        }
        // Fusion : chaque source reste dans l'ordre de ses UID, donc aucun message n'est
        // sauté même si les dates sont incohérentes.
        let mut heads = vec![0usize; ok.len()];
        let mut rows = Vec::with_capacity(limit);
        while rows.len() < limit {
            let best = (0..ok.len())
                .filter_map(|i| ok[i].1.rows.get(heads[i]).map(|r| (r.date, i)))
                .max_by_key(|(d, _)| *d);
            let Some((_, i)) = best else { break };
            rows.push(ok[i].1.rows[heads[i]].clone());
            heads[i] += 1;
        }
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

    async fn part(&self, c: &Cursor, query: &Query, filter: &Filter, limit: usize) -> Result<Part> {
        let source = c.source.clone();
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
        let key = format!("{tokens:?}");
        let cached = lock(&self.folders)
            .peek(&source)
            .and_then(|f| f.searches.get(&key).cloned());
        let uids = match cached {
            Some(u) => u,
            None => {
                let found = Arc::new(conn.search(&tokens).await?);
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

    async fn rows_by_uid(&self, conn: &mut Conn, s: &Source, uids: &[u32]) -> Result<Vec<Row>> {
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
        let loaded = Arc::new(loaded);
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
        let mut view = loaded.view(show_images || s.remote_images || trusted);
        // Les drapeaux ont pu changer depuis la mise en cache du corps.
        let source = Source {
            account: m.account.clone(),
            folder: m.folder.clone(),
        };
        if let Some(r) = lock(&self.folders)
            .peek(&source)
            .and_then(|f| f.rows.get(&m.uid))
        {
            view.row = r.clone();
        }
        Ok(view)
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
        // Délai large : une pièce jointe peut peser des dizaines de Mo.
        let q = format!("(UID BODY.PEEK[{p}.MIME] BODY.PEEK[{p}])");
        let f: Vec<_> = tokio::time::timeout(Duration::from_secs(600), async {
            use futures::TryStreamExt;
            lease
                .conn
                .session
                .uid_fetch(m.uid.to_string(), q)
                .await?
                .try_collect()
                .await
        })
        .await??;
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
            let mut folders = lock(&self.folders);
            if let Some(state) = folders.peek(&Source { account, folder }) {
                state.searches.clear();
                for u in uids {
                    let Some(r) = state.rows.get_mut(&u) else {
                        continue;
                    };
                    match flag {
                        "seen" => r.seen = on,
                        "flagged" => r.flagged = on,
                        "answered" => r.answered = on,
                        tag => {
                            r.tags.retain(|t| t != tag);
                            if on {
                                r.tags.push(tag.into());
                            }
                        }
                    }
                }
            }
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
        if let Some(state) = lock(&self.folders).peek(&source) {
            state.remove(uids);
        }
        lock(&self.bodies)
            .retain(|k| k.account != account || k.folder != folder || !uids.contains(&k.uid));
    }

    /// Déplace vers un dossier du même compte.
    pub async fn move_messages(&self, messages: &[MsgRef], dest: &str) -> Result<()> {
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
            lease.conn.move_to(&uids, dest).await?;
            lease.done();
            self.dropped(&account, &folder, &uids);
        }
        Ok(())
    }

    /// Déplace vers le dossier spécial de chaque compte (archive, indésirables, corbeille…).
    pub async fn move_to_role(&self, messages: &[MsgRef], role: Role) -> Result<()> {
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
            self.move_messages(&refs, &dest).await?;
        }
        Ok(())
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
        compose::send(&account, &self.credential(&account).await?, &built).await?;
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
        if let Some(r) = &d.replied {
            let _ = self.mark(std::slice::from_ref(r), "answered", true).await;
        }
        if let Some(old) = &d.draft {
            let _ = self.purge(std::slice::from_ref(old)).await;
        }
        Ok(warning)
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

    /// Enregistre le brouillon sur le serveur et remplace la version précédente.
    pub async fn save_draft(&self, d: &Draft, files: Vec<File>) -> Result<MsgRef> {
        let account = self.config.account(&d.account)?;
        let built = compose::build(&account, d, self.files(d, files).await?, false)?;
        let saved = self
            .append(&account.id, Role::Drafts, "(\\Draft \\Seen)", &built.raw)
            .await?;
        if let Some(old) = &d.draft {
            let _ = self.purge(std::slice::from_ref(old)).await;
        }
        Ok(saved)
    }

    // ---- Règles ------------------------------------------------------------------------

    /// Applique les règles actives et renvoie les messages restés en place.
    pub async fn apply_rules(&self, rows: Vec<Row>) -> Result<Vec<Row>> {
        let rules = self.config.get().rules;
        let mut kept = vec![];
        for mut row in rows {
            let at = [MsgRef {
                account: row.account.clone(),
                folder: row.folder.clone(),
                uid: row.uid,
            }];
            let mut moved = false;
            for action in rules::evaluate(&rules, &row) {
                match action {
                    Action::MarkRead => {
                        self.mark(&at, "seen", true).await?;
                        row.seen = true;
                    }
                    Action::Flag => self.mark(&at, "flagged", true).await?,
                    Action::Tag(t) => self.mark(&at, &t, true).await?,
                    Action::Move(f) => {
                        moved = f != row.folder;
                        self.move_messages(&at, &f).await?;
                    }
                    Action::Archive | Action::Trash | Action::Junk => {
                        moved = true;
                        let role = match action {
                            Action::Archive => Role::Archive,
                            Action::Trash => Role::Trash,
                            _ => Role::Junk,
                        };
                        self.move_to_role(&at, role).await?;
                    }
                }
            }
            if !moved {
                kept.push(row);
            }
        }
        Ok(kept)
    }

    /// Nouveaux messages de la boîte de réception au-dessus de `after`, règles appliquées.
    pub async fn arrivals(&self, account: &str, after: u32) -> Result<(u32, Vec<Row>)> {
        let source = Source {
            account: account.into(),
            folder: "INBOX".into(),
        };
        let mut lease = self.lease(account, Some("INBOX")).await?;
        lease.conn.select("INBOX").await?;
        let q = imap::Token::Raw(format!("UID {}:*", after.saturating_add(1)));
        // « n:* » renvoie toujours au moins le dernier message, même plus ancien.
        let uids: Vec<u32> = lease
            .conn
            .search(&[q])
            .await?
            .into_iter()
            .filter(|u| *u > after)
            .take(200)
            .collect();
        let rows = imap::rows(&lease.conn.fetch(&uids, mime::ROW_QUERY).await?, &source);
        lease.done();
        let top = uids.first().copied().unwrap_or(after);
        let rows = self.remember(&source, rows);
        Ok((top, self.apply_rules(rows).await?))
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
            if key == GOOGLE_SECRET || fresh.iter().any(|a| secret_key(&a.id) == *key) {
                self.secrets.set(key, value)?;
            }
        }
        let count = fresh.len();
        self.config.update(|c| {
            if c.accounts.is_empty() {
                c.settings = settings;
            }
            c.accounts.extend(fresh);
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
