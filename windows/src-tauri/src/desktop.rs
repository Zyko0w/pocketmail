//! Fenêtre, zone de notification, surveillance des comptes.
//!
//! Fermer la fenêtre détruit la page web : dans la zone de notification, il ne reste que le
//! processus Rust, qui continue de recevoir les mails avec une empreinte mémoire minimale.

use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use pocketmail_core::{
    model::Row,
    watch::{Event, watch},
};
use tauri::{
    AppHandle, Emitter, Manager, RunEvent, WebviewWindowBuilder, Window, WindowEvent,
    async_runtime::JoinHandle,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_notification::NotificationExt;

use crate::{commands::Service, outbox::Outbox};

#[derive(Default)]
pub struct Desktop {
    watchers: Mutex<HashMap<String, JoinHandle<()>>>,
    /// Une rédaction est ouverte : la fenêtre se cache au lieu d'être détruite.
    pub busy: AtomicBool,
    quitting: AtomicBool,
}

pub fn show(app: &AppHandle) {
    let app = app.clone();
    // Créer une fenêtre depuis un gestionnaire d'événements bloque sous Windows.
    tauri::async_runtime::spawn(async move {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
            return;
        }
        if let Some(config) = app.config().app.windows.first()
            && let Err(e) = WebviewWindowBuilder::from_config(&app, config).and_then(|b| {
                // La page ne quitte jamais l'application ; les liens passent par le navigateur.
                b.on_navigation(|u| {
                    u.scheme() == "tauri"
                        || u.host_str() == Some("tauri.localhost")
                        || (cfg!(debug_assertions) && u.host_str() == Some("localhost"))
                })
                .build()
            })
        {
            eprintln!("Fenêtre : {e}");
        }
    });
}

pub fn tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Ouvrir Pocket Mail", true, None::<&str>)?;
    let write = MenuItem::with_id(app, "compose", "Nouveau message", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quitter", true, None::<&str>)?;
    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("Pocket Mail")
        .menu(&Menu::with_items(app, &[&open, &write, &quit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id.as_ref() {
            "open" => show(app),
            "compose" => {
                show(app);
                let _ = app.emit("compose", ());
            }
            "quit" => quit_after_sending(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                show(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Les envois en attente d'annulation partent avant la fermeture.
pub fn quit_after_sending(app: &AppHandle) {
    let desktop = app.state::<Desktop>();
    if desktop.quitting.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        app.state::<Outbox>().flush().await;
        app.exit(0);
    });
}

pub fn on_window_event(window: &Window, event: &WindowEvent) {
    let WindowEvent::CloseRequested { api, .. } = event else {
        return;
    };
    let app = window.app_handle();
    if !app.state::<Service>().config.get().settings.close_to_tray {
        api.prevent_close();
        quit_after_sending(app);
    } else if app.state::<Desktop>().busy.load(Ordering::SeqCst) {
        api.prevent_close();
        let _ = window.hide();
    }
}

pub fn on_run_event(app: &AppHandle, event: RunEvent) {
    // Dernière fenêtre fermée : on reste dans la zone de notification. `code` n'est présent que
    // pour une sortie demandée par l'application.
    if let RunEvent::ExitRequested {
        api, code: None, ..
    } = event
        && !app.state::<Desktop>().quitting.load(Ordering::SeqCst)
    {
        api.prevent_exit();
    }
}

pub fn watch_all(app: &AppHandle) {
    for a in app.state::<Service>().config.get().accounts {
        watch_account(app, &a.id);
    }
}

pub fn unwatch(app: &AppHandle, id: &str) {
    let desktop = app.state::<Desktop>();
    let mut watchers = desktop.watchers.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(task) = watchers.remove(id) {
        task.abort();
    }
}

/// (Re)lance la surveillance d'un compte.
pub fn watch_account(app: &AppHandle, id: &str) {
    unwatch(app, id);
    let service = app.state::<Service>().inner().clone();
    if !service.config.account(id).is_ok_and(|a| a.enabled) {
        return;
    }
    let (handle, id) = (app.clone(), id.to_string());
    let account = id.clone();
    let task = tauri::async_runtime::spawn(async move {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        // Les deux futures vivent dans la même tâche : l'annuler ferme aussi la connexion.
        tokio::join!(watch(service, account, tx), async {
            while let Some(event) = rx.recv().await {
                if let Event::Arrived { rows, .. } = &event {
                    notify(&handle, rows);
                }
                let _ = handle.emit("mail", event);
            }
        });
    });
    let desktop = app.state::<Desktop>();
    desktop
        .watchers
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, task);
}

fn notify(app: &AppHandle, rows: &[Row]) {
    let focused = app
        .get_webview_window("main")
        .is_some_and(|w| w.is_focused().unwrap_or(false));
    if focused || !app.state::<Service>().config.get().settings.notifications {
        return;
    }
    let who = |r: &Row| {
        if r.from.name.is_empty() {
            r.from.email.clone()
        } else {
            r.from.name.clone()
        }
    };
    let (title, body) = match rows {
        [one] => (who(one), one.subject.clone()),
        many => (
            format!("{} nouveaux messages", many.len()),
            many.iter().take(3).map(who).collect::<Vec<_>>().join(", "),
        ),
    };
    let _ = app.notification().builder().title(title).body(body).show();
}
