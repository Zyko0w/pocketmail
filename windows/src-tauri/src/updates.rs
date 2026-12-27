//! Mises à jour de l'application Windows, signées et publiées dans les « Releases » du dépôt.

use pocketmail_core::{Error, Result, updates::LATEST};
use serde::Serialize;
use tauri::{AppHandle, Manager};
use tauri_plugin_updater::UpdaterExt;
use url::Url;

use crate::outbox::Outbox;

/// Clé publique fixée à la compilation. Absente (version de développement) : pas de mise à jour.
const KEY: Option<&str> = option_env!("POCKETMAIL_UPDATE_PUBKEY");

#[derive(Serialize)]
pub struct Update {
    version: String,
    notes: String,
}

fn failed(e: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("Mise à jour impossible : {e}"))
}

async fn find(app: &AppHandle) -> Result<Option<tauri_plugin_updater::Update>> {
    let Some(key) = KEY.filter(|k| !k.is_empty()) else {
        return Ok(None);
    };
    app.updater_builder()
        .pubkey(key)
        .endpoints(vec![Url::parse(LATEST).map_err(failed)?])
        .map_err(failed)?
        .build()
        .map_err(failed)?
        .check()
        .await
        .map_err(failed)
}

#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<Option<Update>> {
    Ok(find(&app).await?.map(|u| Update {
        version: u.version.clone(),
        notes: u.body.clone().unwrap_or_default(),
    }))
}

/// Télécharge, vérifie la signature, installe et relance.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<()> {
    let Some(update) = find(&app).await? else {
        return Err(Error::Invalid("Pocket Mail est déjà à jour.".into()));
    };
    let data = update.download(|_, _| {}, || {}).await.map_err(failed)?;
    // Sous Windows, l'installation ferme l'application : les envois en attente partent d'abord.
    if !app.state::<Outbox>().flush().await {
        return Err(Error::Invalid(
            "Un message n'a pas pu partir. Réglez-le avant de mettre à jour.".into(),
        ));
    }
    crate::files::clear_opened();
    update.install(data).map_err(failed)?;
    app.restart()
}
