//! Notifications système : un clic ouvre le message, deux boutons le traitent sans l'ouvrir.

use notify_rust::{Notification, NotificationResponse};
use pocketmail_core::model::{MsgRef, Role, Row};
use tauri::{AppHandle, Emitter, Manager};

use crate::{
    commands::Service,
    desktop::{self, Pending},
};

fn who(r: &Row) -> String {
    if r.from.name.is_empty() {
        r.from.email.clone()
    } else {
        r.from.name.clone()
    }
}

/// Aucun texte reçu n'est interprété : certains systèmes acceptent du balisage dans le corps.
fn plain(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect::<String>()
        .replace('<', "‹")
        .replace('&', "＆")
}

pub fn reference(r: &Row) -> MsgRef {
    MsgRef {
        account: r.account.clone(),
        folder: r.folder.clone(),
        uid: r.uid,
    }
}

pub fn arrived(app: &AppHandle, rows: &[Row]) {
    let focused = app
        .get_webview_window("main")
        .is_some_and(|w| w.is_focused().unwrap_or(false));
    if focused || !app.state::<Service>().config.get().settings.notifications {
        return;
    }
    match rows {
        [] => {}
        [one] => show(app, &who(one), &one.subject, Some(reference(one))),
        many => {
            let names: Vec<String> = many.iter().take(3).map(who).collect();
            let title = format!("{} nouveaux messages", many.len());
            show(app, &title, &names.join(", "), None);
        }
    }
}

pub fn show(app: &AppHandle, title: &str, body: &str, message: Option<MsgRef>) {
    let mut n = Notification::new();
    n.appname("Pocket Mail")
        .summary(&plain(title))
        .body(&plain(body));
    if message.is_some() {
        n.action("archive", "Archiver").action("seen", "Marquer lu");
    }
    #[cfg(not(windows))]
    n.action("default", "Ouvrir");
    // Windows n'accepte l'identifiant que si l'application est installée.
    #[cfg(windows)]
    if !cfg!(debug_assertions) {
        n.app_id(&app.config().identifier);
    }
    let app = app.clone();
    // L'attente du clic bloque : un fil lui est réservé, jusqu'à la disparition du message.
    std::thread::spawn(move || {
        let Ok(handle) = n.show() else { return };
        let _ = handle.wait_for_response(|r: &NotificationResponse| match r {
            NotificationResponse::Default => {
                if let Some(message) = message.clone() {
                    desktop::later(&app, Pending::Open { message });
                }
                desktop::show(&app);
            }
            NotificationResponse::Action(a) => {
                if let Some(m) = message.clone() {
                    act(&app, a.clone(), m);
                }
            }
            _ => {}
        });
    });
}

fn act(app: &AppHandle, action: String, m: MsgRef) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mail = app.state::<Service>().inner().clone();
        let one = std::slice::from_ref(&m);
        let done = match action.as_str() {
            "archive" => mail.move_to_role(one, Role::Archive).await.map(drop),
            _ => mail.mark(one, "seen", true).await,
        };
        if let Err(e) = done {
            show(&app, "Action impossible", &e.to_string(), None);
        }
        let _ = app.emit(
            "mail",
            pocketmail_core::watch::Event::Changed { account: m.account },
        );
    });
}
