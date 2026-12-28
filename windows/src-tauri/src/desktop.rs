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
    time::{Duration, SystemTime},
};

use pocketmail_core::{
    compose::Draft,
    model::{LaterKind, MsgRef},
    watch::{Event, watch, watch_folder},
};
use serde::Serialize;
use tauri::{
    AppHandle, Emitter, Manager, RunEvent, WebviewWindowBuilder, Window, WindowEvent,
    async_runtime::JoinHandle,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

use crate::{commands::Service, files::Picked, notify, outbox::Outbox};

/// Ce que la page doit faire dès qu'elle est prête : la fenêtre peut ne pas exister encore.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum Pending {
    Compose,
    Mailto {
        url: String,
    },
    Open {
        message: MsgRef,
    },
    /// Un envoi a échoué sans fenêtre pour le dire.
    Failed {
        draft: Box<Draft>,
        files: Vec<Picked>,
        message: String,
    },
}

#[derive(Default)]
pub struct Desktop {
    watchers: Mutex<HashMap<String, Vec<JoinHandle<()>>>>,
    /// Une rédaction est ouverte : la fenêtre se cache au lieu d'être détruite.
    pub busy: AtomicBool,
    quitting: AtomicBool,
    pending: Mutex<Vec<Pending>>,
}

/// Confie une tâche à la page, maintenant ou à son ouverture.
pub fn later(app: &AppHandle, p: Pending) {
    let desktop = app.state::<Desktop>();
    desktop
        .pending
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(p);
    let _ = app.emit("pending", ());
}

pub fn take_pending(app: &AppHandle) -> Vec<Pending> {
    let desktop = app.state::<Desktop>();
    let mut list = desktop.pending.lock().unwrap_or_else(|e| e.into_inner());
    std::mem::take(&mut *list)
}

/// Lien « mailto: » reçu de Windows.
pub fn arguments(app: &AppHandle, args: &[String]) {
    for url in args.iter().skip(1) {
        if url.to_ascii_lowercase().starts_with("mailto:") && url.len() < 8_000 {
            later(app, Pending::Mailto { url: url.clone() });
        }
    }
}

const TICK: Duration = Duration::from_secs(30);

/// L'attente d'un tour a duré bien plus que prévu : le PC dormait.
fn slept(before: SystemTime, after: SystemTime) -> bool {
    after.duration_since(before).is_ok_and(|d| d > TICK * 3)
}

/// Rappels et envois programmés toutes les 30 secondes, ménage toutes les heures.
pub fn clock(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mail = app.state::<Service>().inner().clone();
        let mut tick = 0u32;
        loop {
            tick = (tick + 1) % 120;
            if tick == 0 {
                mail.tidy();
            }
            let done = mail.run_due().await;
            for d in &done {
                let title = if d.item.title.is_empty() {
                    "(sans objet)"
                } else {
                    &d.item.title
                };
                match (&d.error, d.item.kind) {
                    (Some(e), LaterKind::Send) => notify::show(
                        &app,
                        "Envoi programmé impossible",
                        &format!("{title}. {e} Le message reste dans vos brouillons."),
                        None,
                    ),
                    (Some(e), LaterKind::Snooze) => {
                        notify::show(&app, "Rappel impossible", &format!("{title}. {e}"), None)
                    }
                    (None, LaterKind::Snooze) => {
                        notify::show(&app, "Rappel", title, d.row.as_ref().map(notify::reference))
                    }
                    (None, LaterKind::Send) => {}
                }
            }
            if !done.is_empty() {
                let _ = app.emit("later", done);
            }
            let before = SystemTime::now();
            tokio::time::sleep(TICK).await;
            // Au retour de veille, les connexions sont mortes sans que rien ne l'ait signalé.
            // Vu ici et non dans la page, qui n'existe plus une fois la fenêtre fermée.
            if slept(before, SystemTime::now()) {
                mail.reset_connections();
                watch_all(&app);
                let _ = app.emit("resumed", ());
            }
        }
    });
}

/// Pastille « non lus » sur l'icône près de l'horloge et dans la barre des tâches.
pub fn badge(app: &AppHandle, on: bool) {
    let Some(icon) = app.default_window_icon() else {
        return;
    };
    let (w, h) = (icon.width(), icon.height());
    let mut rgba = icon.rgba().to_vec();
    if on {
        dot(&mut rgba, w, h, 0.72, 0.28, 0.26);
    }
    if let Some(t) = app.tray_by_id("main") {
        let _ = t.set_icon(Some(tauri::image::Image::new_owned(rgba, w, h)));
    }
    #[cfg(windows)]
    if let Some(window) = app.get_webview_window("main") {
        let mut alone = vec![0; 32 * 32 * 4];
        dot(&mut alone, 32, 32, 0.5, 0.5, 0.42);
        let image = tauri::image::Image::new_owned(alone, 32, 32);
        let _ = window.set_overlay_icon(on.then_some(image));
    }
}

fn dot(rgba: &mut [u8], w: u32, h: u32, cx: f32, cy: f32, radius: f32) {
    let pixels = (0..h).flat_map(|y| (0..w).map(move |x| (x, y)));
    for ((x, y), p) in pixels.zip(rgba.as_chunks_mut::<4>().0) {
        let dx = (x as f32 + 0.5) / w as f32 - cx;
        let dy = (y as f32 + 0.5) / h as f32 - cy;
        if dx.hypot(dy) <= radius {
            *p = [0xe5, 0x48, 0x4d, 0xff];
        }
    }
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
                later(app, Pending::Compose);
                show(app);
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
        // Message ni parti ni sauvé : quitter le perdrait. La fenêtre revient avec lui.
        if let Err(why) = app.state::<Outbox>().flush().await {
            notify::show(&app, "Pocket Mail reste ouvert", why, None);
            app.state::<Desktop>()
                .quitting
                .store(false, Ordering::SeqCst);
            show(&app);
            return;
        }
        crate::files::clear_opened();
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
    for task in watchers.remove(id).into_iter().flatten() {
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
    let id = id.to_string();
    // Une connexion par dossier : au-delà de quatre, des serveurs refusent.
    let extra = service.config.get().settings.watched;
    let extra = extra.into_iter().filter(|s| s.account == id).take(4);
    let mut tasks = vec![follow(app, {
        let (service, account) = (service.clone(), id.clone());
        move |tx| watch(service, account, tx)
    })];
    for source in extra {
        let service = service.clone();
        tasks.push(follow(app, move |tx| watch_folder(service, source, tx)));
    }
    let desktop = app.state::<Desktop>();
    desktop
        .watchers
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, tasks);
}

fn follow<F: Future<Output = ()> + Send + 'static>(
    app: &AppHandle,
    start: impl FnOnce(tokio::sync::mpsc::UnboundedSender<Event>) -> F,
) -> JoinHandle<()> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let (app, watching) = (app.clone(), start(tx));
    tauri::async_runtime::spawn(async move {
        // Les deux futures vivent dans la même tâche : l'annuler ferme aussi la connexion.
        tokio::join!(watching, async {
            while let Some(event) = rx.recv().await {
                match &event {
                    Event::Arrived { rows, .. } => {
                        notify::arrived(&app, rows);
                        badge(&app, true);
                    }
                    Event::Problem { message, .. } if app.get_webview_window("main").is_none() => {
                        notify::show(&app, "Règle en échec", message, None);
                    }
                    _ => {}
                }
                let _ = app.emit("mail", event);
            }
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_long_jump_means_the_pc_slept() {
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        assert!(!slept(start, start + TICK));
        assert!(!slept(start, start + TICK * 2));
        assert!(slept(start, start + Duration::from_secs(3_600)));
        // Horloge reculée (heure d'hiver corrigée à la main…) : rien à refaire.
        assert!(!slept(start, SystemTime::UNIX_EPOCH));
    }
}
