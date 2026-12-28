//! Commandes appelées par l'interface. Aucune logique métier : tout est dans `pocketmail-core`.

use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering},
};

use pocketmail_core::{
    Error, MailService, Result,
    compose::{self, Draft},
    config::Config,
    model::*,
    privacy,
    provider::Provider,
    rules::Rule,
    service::new_id,
    tidy::Unsubscribed,
};
use serde::Serialize;
use tauri::{AppHandle, Manager, State, ipc::Request};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use url::Url;

use crate::{
    desktop::{self, Desktop, Pending},
    files::{self, Files, Picked},
    outbox::Outbox,
};

pub type Service = Arc<MailService>;
type Mail<'a> = State<'a, Service>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Bootstrap {
    #[serde(flatten)]
    config: Config,
    version: &'static str,
    executable: String,
    autostart: bool,
}

#[tauri::command]
fn bootstrap(app: AppHandle, mail: Mail<'_>) -> Bootstrap {
    let mut config = mail.config.get();
    // Les clés, volumineuses, ne servent que dans leur page de réglages.
    config.keys.clear();
    Bootstrap {
        config,
        version: env!("CARGO_PKG_VERSION"),
        executable: std::env::current_exe()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        autostart: app.autolaunch().is_enabled().unwrap_or(false),
    }
}

/// La page est prête : la fenêtre s'affiche sans éclair blanc.
#[tauri::command]
fn ready(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.set_focus();
    }
}

#[tauri::command]
fn set_busy(desktop: State<'_, Desktop>, busy: bool) {
    desktop.busy.store(busy, Ordering::SeqCst);
}

#[tauri::command]
fn set_unread(app: AppHandle, count: u32) {
    let title = if count > 0 {
        format!("({count}) Pocket Mail")
    } else {
        "Pocket Mail".into()
    };
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_title(&title);
    }
    if let Some(t) = app.tray_by_id("main") {
        let tip = if count > 0 {
            format!("Pocket Mail : {count} non lus")
        } else {
            "Pocket Mail".into()
        };
        let _ = t.set_tooltip(Some(tip));
    }
    desktop::badge(&app, count > 0);
}

#[tauri::command]
fn set_autostart(app: AppHandle, on: bool) -> Result<()> {
    let auto = app.autolaunch();
    if on { auto.enable() } else { auto.disable() }.map_err(|e| Error::Invalid(e.to_string()))
}

// ---- Comptes ---------------------------------------------------------------------------

#[tauri::command]
async fn discover(mail: Mail<'_>, email: String) -> Result<Provider> {
    mail.discover(&email).await
}

#[tauri::command]
async fn add_password_account(
    app: AppHandle,
    mail: Mail<'_>,
    account: Account,
    password: String,
) -> Result<Account> {
    let a = mail.add_password_account(account, password).await?;
    desktop::watch_account(&app, &a.id);
    Ok(a)
}

#[tauri::command]
async fn add_oauth_account(app: AppHandle, mail: Mail<'_>, account: Account) -> Result<Account> {
    let open = |u: &str| open_external(&app, u);
    let a = mail.add_oauth_account(account, open).await?;
    desktop::watch_account(&app, &a.id);
    desktop::show(&app);
    Ok(a)
}

#[tauri::command]
fn update_account(app: AppHandle, mail: Mail<'_>, account: Account) -> Result<()> {
    let id = account.id.clone();
    mail.update_account(account)?;
    desktop::watch_account(&app, &id);
    Ok(())
}

#[tauri::command]
fn order_accounts(mail: Mail<'_>, ids: Vec<String>) -> Result<()> {
    mail.order_accounts(&ids)
}

#[tauri::command(async)]
fn remove_account(app: AppHandle, mail: Mail<'_>, id: String) -> Result<()> {
    desktop::unwatch(&app, &id);
    mail.remove_account(&id)
}

#[tauri::command]
fn set_settings(app: AppHandle, mail: Mail<'_>, settings: Settings) -> Result<()> {
    let watched = mail.config.get().settings.watched;
    let changed = watched != settings.watched;
    mail.set_settings(settings)?;
    if changed {
        desktop::watch_all(&app);
    }
    Ok(())
}

#[tauri::command]
fn take_pending(app: AppHandle) -> Vec<Pending> {
    desktop::take_pending(&app)
}

/// Ouvre le réglage Windows où choisir son client mail.
#[tauri::command]
fn default_apps(app: AppHandle) -> Result<()> {
    app.opener()
        .open_url("ms-settings:defaultapps", None::<&str>)
        .map_err(|e| Error::Invalid(e.to_string()))
}

#[tauri::command(async)]
fn store_usage(mail: Mail<'_>) -> u64 {
    mail.store_usage()
}

#[tauri::command(async)]
fn clear_store(mail: Mail<'_>) {
    mail.clear_store();
}

#[tauri::command]
async fn try_rule(mail: Mail<'_>, rule: Rule) -> Result<Vec<Row>> {
    mail.try_rule(&rule).await
}

#[tauri::command]
fn set_google_secret(mail: Mail<'_>, client: String, secret: String) -> Result<()> {
    mail.set_google_secret(&client, &secret)
}

#[tauri::command]
fn set_rules(mail: Mail<'_>, rules: Vec<Rule>) -> Result<()> {
    mail.set_rules(rules)
}

#[derive(Serialize)]
struct RulesRun {
    moved: usize,
    problems: Vec<String>,
}

/// Applique les règles à des messages déjà reçus.
#[tauri::command]
async fn run_rules(mail: Mail<'_>, sources: Vec<Source>) -> Result<RulesRun> {
    let page = mail.list(sources, None, Query::default(), 200).await?;
    let before = page.rows.len();
    let (kept, problems) = mail.apply_rules(page.rows).await?;
    Ok(RulesRun {
        moved: before - kept.len(),
        problems,
    })
}

// ---- Dossiers --------------------------------------------------------------------------

#[tauri::command]
async fn folders(mail: Mail<'_>, account: String, fresh: bool) -> Result<Vec<Folder>> {
    mail.folders(&account, fresh).await
}

#[tauri::command]
async fn create_folder(
    mail: Mail<'_>,
    account: String,
    parent: Option<String>,
    name: String,
) -> Result<String> {
    mail.create_folder(&account, parent.as_deref(), &name).await
}

#[tauri::command]
async fn rename_folder(mail: Mail<'_>, account: String, path: String, name: String) -> Result<()> {
    mail.rename_folder(&account, &path, &name).await
}

#[tauri::command]
async fn delete_folder(mail: Mail<'_>, account: String, path: String) -> Result<()> {
    mail.delete_folder(&account, &path).await
}

// ---- Messages --------------------------------------------------------------------------

#[tauri::command]
async fn list(
    mail: Mail<'_>,
    sources: Vec<Source>,
    cursors: Option<Vec<Cursor>>,
    query: Query,
    limit: usize,
) -> Result<Page> {
    mail.list(sources, cursors, query, limit).await
}

#[tauri::command]
async fn message(mail: Mail<'_>, message: MsgRef, show_images: bool) -> Result<MessageView> {
    mail.message(&message, show_images).await
}

#[tauri::command]
async fn source(mail: Mail<'_>, message: MsgRef) -> Result<String> {
    let raw = mail.raw(&message).await?;
    Ok(String::from_utf8_lossy(&raw[..raw.len().min(512 << 10)]).into_owned())
}

#[tauri::command]
async fn mark(mail: Mail<'_>, messages: Vec<MsgRef>, flag: String, on: bool) -> Result<()> {
    mail.mark(&messages, &flag, on).await
}

#[tauri::command]
async fn read_all(mail: Mail<'_>, sources: Vec<Source>) -> Result<usize> {
    mail.read_all(&sources).await
}

#[tauri::command]
async fn move_messages(
    mail: Mail<'_>,
    messages: Vec<MsgRef>,
    folder: String,
) -> Result<Vec<Moved>> {
    mail.move_messages(&messages, &folder).await
}

#[tauri::command]
async fn move_to_role(mail: Mail<'_>, messages: Vec<MsgRef>, role: Role) -> Result<Vec<Moved>> {
    mail.move_to_role(&messages, role).await
}

#[tauri::command]
async fn undo_move(mail: Mail<'_>, moved: Vec<Moved>) -> Result<usize> {
    mail.undo_move(&moved).await
}

#[tauri::command]
async fn transfer(
    mail: Mail<'_>,
    messages: Vec<MsgRef>,
    account: String,
    folder: String,
) -> Result<()> {
    mail.transfer(&messages, &account, &folder).await
}

/// Derniers messages connus, affichés en attendant le serveur.
#[tauri::command(async)]
fn cached(mail: Mail<'_>, sources: Vec<Source>) -> Vec<Row> {
    mail.cached(&sources)
}

#[tauri::command]
async fn conversation(mail: Mail<'_>, message: MsgRef) -> Result<Vec<Row>> {
    mail.conversation(&message).await
}

#[tauri::command]
async fn row(mail: Mail<'_>, message: MsgRef) -> Result<Row> {
    mail.row(&message).await
}

#[tauri::command]
async fn senders(mail: Mail<'_>, sources: Vec<Source>) -> Result<Vec<Sender>> {
    mail.senders(&sources).await
}

#[tauri::command]
async fn unsubscribe(mail: Mail<'_>, message: MsgRef) -> Result<Unsubscribed> {
    mail.unsubscribe(&message).await
}

// ---- Plus tard -------------------------------------------------------------------------

#[tauri::command]
fn later(mail: Mail<'_>) -> Vec<Later> {
    mail.config.get().later
}

#[tauri::command]
async fn snooze(mail: Mail<'_>, messages: Vec<MsgRef>, at: i64) -> Result<()> {
    mail.snooze(&messages, at).await
}

#[tauri::command]
async fn schedule(
    mail: Mail<'_>,
    files: State<'_, Files>,
    draft: Draft,
    attachments: Vec<String>,
    at: i64,
) -> Result<Later> {
    let data = files.read(&attachments).await?;
    mail.schedule(&draft, data, at).await
}

#[tauri::command]
async fn cancel_later(mail: Mail<'_>, id: String) -> Result<()> {
    mail.cancel_later(&id).await
}

#[tauri::command]
async fn purge(mail: Mail<'_>, messages: Vec<MsgRef>) -> Result<()> {
    mail.purge(&messages).await
}

#[tauri::command]
async fn empty(mail: Mail<'_>, account: String, role: Role) -> Result<usize> {
    mail.empty(&account, role).await
}

/// Nettoie un HTML cité ou collé avant son entrée dans l'éditeur, donc dans la page.
#[tauri::command(async)]
fn clean_html(html: String) -> String {
    pocketmail_core::sanitize::for_compose(&html)
}

#[tauri::command(async)]
fn suggest(mail: Mail<'_>, text: String) -> Vec<Person> {
    mail.suggest(&text)
}

// ---- Chiffrement -----------------------------------------------------------------------

#[tauri::command(async)]
fn own_keys(mail: Mail<'_>) -> Result<Vec<OwnKey>> {
    mail.own_keys()
}

#[tauri::command]
fn contact_keys(mail: Mail<'_>) -> Vec<ContactKey> {
    mail.config.get().keys
}

#[tauri::command]
async fn create_key(mail: Mail<'_>, email: String) -> Result<OwnKey> {
    mail.create_key(&email)
}

async fn pick_key(app: &AppHandle, types: &[&str]) -> Result<Option<Vec<u8>>> {
    let picked = app
        .dialog()
        .file()
        .add_filter("Clés et certificats", types)
        .blocking_pick_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    if tokio::fs::metadata(&path).await?.len() > 1 << 20 {
        return Err(Error::Invalid(
            "Ce fichier est trop gros pour une clé.".into(),
        ));
    }
    Ok(Some(tokio::fs::read(path).await?))
}

#[tauri::command]
async fn import_own_key(
    app: AppHandle,
    mail: Mail<'_>,
    email: String,
    password: String,
) -> Result<Option<OwnKey>> {
    match pick_key(&app, &["p12", "pfx", "asc", "gpg", "key", "txt"]).await? {
        Some(data) => mail.import_own_key(&email, &data, &password).map(Some),
        None => Ok(None),
    }
}

/// Sans mot de passe : clé publique. Avec : sauvegarde de la clé privée.
#[tauri::command]
async fn export_own_key(
    app: AppHandle,
    mail: Mail<'_>,
    email: String,
    scheme: Scheme,
    password: Option<String>,
) -> Result<bool> {
    let data = mail.export_own_key(&email, scheme, password.as_deref())?;
    let end = match (scheme, &password) {
        (Scheme::Pgp, None) => "publique.asc",
        (Scheme::Pgp, Some(_)) => "PRIVEE.asc",
        (Scheme::Smime, _) => "certificat.cer",
    };
    let Some(path) = ask_save(&app, &format!("{email}-{end}")) else {
        return Ok(false);
    };
    tokio::fs::write(path, data).await?;
    Ok(true)
}

#[tauri::command]
fn remove_own_key(mail: Mail<'_>, email: String, scheme: Scheme) -> Result<()> {
    mail.remove_own_key(&email, scheme)
}

#[tauri::command]
async fn import_contact_key(app: AppHandle, mail: Mail<'_>) -> Result<Vec<String>> {
    match pick_key(&app, &["asc", "gpg", "pgp", "cer", "crt", "pem", "txt"]).await? {
        Some(data) => mail.import_contact_key(&data),
        None => Ok(vec![]),
    }
}

#[tauri::command]
async fn import_attached_key(mail: Mail<'_>, message: MsgRef, part: String) -> Result<Vec<String>> {
    mail.import_contact_key(&mail.attachment(&message, &part).await?)
}

#[tauri::command]
async fn answer_receipt(mail: Mail<'_>, message: MsgRef, send: bool) -> Result<()> {
    mail.answer_receipt(&message, send).await
}

#[tauri::command]
async fn accept_key(mail: Mail<'_>, message: MsgRef) -> Result<()> {
    mail.accept_key(&message).await
}

#[tauri::command]
fn verify_contact_key(mail: Mail<'_>, email: String, scheme: Scheme, on: bool) -> Result<()> {
    mail.verify_contact_key(&email, scheme, on)
}

#[tauri::command]
fn remove_contact_key(mail: Mail<'_>, email: String, scheme: Scheme) -> Result<()> {
    mail.remove_contact_key(&email, scheme)
}

#[tauri::command]
async fn possible(mail: Mail<'_>, from: String, to: Vec<String>) -> Result<Possible> {
    mail.possible(&from, &to)
}

// ---- Fichiers --------------------------------------------------------------------------

fn ask_save(app: &AppHandle, name: &str) -> Option<PathBuf> {
    app.dialog()
        .file()
        .set_file_name(files::safe_name(name))
        .blocking_save_file()
        .and_then(|p| p.into_path().ok())
}

/// `false` si l'utilisateur a annulé.
#[tauri::command]
async fn save_attachment(
    app: AppHandle,
    mail: Mail<'_>,
    message: MsgRef,
    part: String,
    name: String,
) -> Result<bool> {
    let Some(path) = ask_save(&app, &name) else {
        return Ok(false);
    };
    files::save_received(&path, &mail.attachment(&message, &part).await?).await?;
    Ok(true)
}

/// Image affichée dans l'application, sans fichier temporaire.
#[tauri::command]
async fn preview(mail: Mail<'_>, message: MsgRef, part: String) -> Result<tauri::ipc::Response> {
    mail.attachment(&message, &part)
        .await
        .map(tauri::ipc::Response::new)
}

#[tauri::command]
async fn open_attachment(
    app: AppHandle,
    mail: Mail<'_>,
    message: MsgRef,
    part: String,
    name: String,
) -> Result<()> {
    if !files::openable(&files::safe_name(&name)) {
        return files::to_open(&name, &[]).await.map(drop);
    }
    let path = files::to_open(&name, &mail.attachment(&message, &part).await?).await?;
    app.opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|e| Error::Invalid(e.to_string()))
}

/// Enregistre toutes les pièces jointes dans un dossier ; renvoie leur nombre.
#[tauri::command]
async fn save_all(app: AppHandle, mail: Mail<'_>, message: MsgRef) -> Result<usize> {
    let picked = app.dialog().file().blocking_pick_folder();
    let Some(dir) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(0);
    };
    let list = mail.message(&message, false).await?.attachments;
    let mut count = 0;
    for a in list.iter().filter(|a| !a.inline) {
        let data = mail.attachment(&message, &a.part).await?;
        files::save_received(&files::free_path(&dir, &a.name), &data).await?;
        count += 1;
    }
    Ok(count)
}

#[tauri::command]
async fn save_message(
    app: AppHandle,
    mail: Mail<'_>,
    message: MsgRef,
    name: String,
) -> Result<bool> {
    let Some(path) = ask_save(&app, &format!("{name}.eml")) else {
        return Ok(false);
    };
    files::save_received(&path, &mail.raw(&message).await?).await?;
    Ok(true)
}

#[tauri::command]
async fn pick_files(app: AppHandle, files: State<'_, Files>) -> Result<Vec<Picked>> {
    let Some(paths) = app.dialog().file().blocking_pick_files() else {
        return Ok(vec![]);
    };
    paths
        .into_iter()
        .filter_map(|p| p.into_path().ok())
        .map(|p| files.add_path(p))
        .collect()
}

/// Fichier déposé ou collé dans la rédaction : son contenu arrive brut, son nom en en-tête.
#[tauri::command(async)]
fn add_file(files: State<'_, Files>, request: Request<'_>) -> Result<Picked> {
    let name = request
        .headers()
        .get("x-name")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let name = url::form_urlencoded::parse(format!("n={name}").as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default();
    let tauri::ipc::InvokeBody::Raw(data) = request.body() else {
        return Err(Error::Invalid("Fichier illisible.".into()));
    };
    files.add_bytes(files::safe_name(&name), data.clone())
}

// ---- Envoi -----------------------------------------------------------------------------

#[tauri::command]
async fn send(
    app: AppHandle,
    mail: Mail<'_>,
    files: State<'_, Files>,
    outbox: State<'_, Outbox>,
    draft: Draft,
    attachments: Vec<String>,
) -> Result<String> {
    // Les erreurs d'adresse doivent apparaître tout de suite, pas après le délai.
    compose::build(&mail.config.account(&draft.account)?, &draft, vec![], true)?;
    let data = files.read(&attachments).await?;
    let id = new_id()?;
    let delay = mail.config.get().settings.undo_send_secs.min(60);
    outbox.queue(&app, id.clone(), draft, data, attachments, delay);
    Ok(id)
}

#[tauri::command]
fn cancel_send(outbox: State<'_, Outbox>, id: String) -> bool {
    outbox.cancel(&id)
}

#[tauri::command]
async fn save_draft(
    mail: Mail<'_>,
    files: State<'_, Files>,
    draft: Draft,
    attachments: Vec<String>,
) -> Result<MsgRef> {
    let data = files.read(&attachments).await?;
    mail.save_draft(&draft, data).await
}

#[tauri::command]
fn release_files(files: State<'_, Files>, ids: Vec<String>) {
    files.drop_ids(&ids);
}

// ---- Transfert entre PC ----------------------------------------------------------------

#[tauri::command]
async fn export_accounts(app: AppHandle, mail: Mail<'_>, password: String) -> Result<bool> {
    let data = mail.export(&password)?;
    let Some(path) = ask_save(&app, "mes-comptes.pocketmail") else {
        return Ok(false);
    };
    tokio::fs::write(path, data).await?;
    Ok(true)
}

#[tauri::command]
async fn mail_export(mail: Mail<'_>, account: String, password: String) -> Result<Option<String>> {
    mail.mail_export(&account, &password).await
}

#[tauri::command]
async fn import_accounts(
    app: AppHandle,
    mail: Mail<'_>,
    password: String,
) -> Result<Option<usize>> {
    let picked = app
        .dialog()
        .file()
        .add_filter("Export Pocket Mail", &["pocketmail"])
        .blocking_pick_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    let count = mail.import(&tokio::fs::read(path).await?, &password)?;
    desktop::watch_all(&app);
    Ok(Some(count))
}

// ---- Liens -----------------------------------------------------------------------------

/// N'ouvre que des pages web : un lien `file:` ou `ms-…:` lancerait un programme local.
fn open_external(app: &AppHandle, url: &str) -> Result<()> {
    let bad = || Error::Invalid("Lien non pris en charge.".into());
    let parsed = Url::parse(url).map_err(|_| bad())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(bad());
    }
    app.opener()
        .open_url(parsed.as_str(), None::<&str>)
        .map_err(|e| Error::Invalid(e.to_string()))
}

#[tauri::command]
fn open_url(app: AppHandle, mail: Mail<'_>, url: String) -> Result<()> {
    if mail.config.get().settings.clean_links {
        return open_external(&app, &privacy::clean_url(&url));
    }
    open_external(&app, &url)
}

pub fn handler() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        bootstrap,
        ready,
        set_busy,
        set_unread,
        set_autostart,
        discover,
        add_password_account,
        add_oauth_account,
        update_account,
        order_accounts,
        remove_account,
        set_settings,
        set_google_secret,
        set_rules,
        run_rules,
        folders,
        create_folder,
        rename_folder,
        delete_folder,
        list,
        message,
        source,
        mark,
        read_all,
        move_messages,
        move_to_role,
        purge,
        empty,
        suggest,
        clean_html,
        save_attachment,
        save_message,
        pick_files,
        add_file,
        release_files,
        send,
        cancel_send,
        save_draft,
        export_accounts,
        mail_export,
        import_accounts,
        open_url,
        take_pending,
        default_apps,
        store_usage,
        clear_store,
        try_rule,
        undo_move,
        transfer,
        cached,
        conversation,
        row,
        senders,
        unsubscribe,
        later,
        snooze,
        schedule,
        cancel_later,
        preview,
        open_attachment,
        save_all,
        own_keys,
        contact_keys,
        create_key,
        import_own_key,
        export_own_key,
        remove_own_key,
        import_contact_key,
        import_attached_key,
        accept_key,
        answer_receipt,
        verify_contact_key,
        remove_contact_key,
        possible,
        crate::updates::check_update,
        crate::updates::install_update,
    ]
}
