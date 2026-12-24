#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod desktop;
mod files;
mod outbox;

use std::{path::PathBuf, sync::Arc};

use pocketmail_core::{MailService, Result, mcp, secrets::SystemStore};
use tauri::Manager;

/// Identique pour l'application et pour `--mcp`, qui partagent comptes et permissions.
fn config_path() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))
    };
    base.unwrap_or_default()
        .join("PocketMail")
        .join("config.json")
}

fn open_service() -> Result<Arc<MailService>> {
    MailService::open(config_path(), Arc::new(SystemStore)).map(Arc::new)
}

/// Mode sans fenêtre, lancé par Claude ou une autre IA.
fn run_mcp() -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    runtime.block_on(mcp::serve_stdio(open_service()?))
}

fn main() {
    if std::env::args().any(|a| a == "--mcp") {
        if let Err(e) = run_mcp() {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            desktop::show(app)
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--tray"]),
        ))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            app.manage(open_service()?);
            app.manage(files::Files::default());
            app.manage(outbox::Outbox::default());
            app.manage(desktop::Desktop::default());
            desktop::tray(app.handle())?;
            desktop::watch_all(app.handle());
            if !std::env::args().any(|a| a == "--tray") {
                desktop::show(app.handle());
            }
            Ok(())
        })
        .on_window_event(desktop::on_window_event)
        .invoke_handler(commands::handler())
        .build(tauri::generate_context!());
    match app {
        Ok(app) => app.run(desktop::on_run_event),
        Err(e) => {
            eprintln!("Pocket Mail n'a pas pu démarrer : {e}");
            std::process::exit(1);
        }
    }
}
