//! Envoi différé de quelques secondes, le temps de se raviser.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use pocketmail_core::{
    Error,
    compose::{Draft, File},
    model::MsgRef,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::oneshot;

use crate::{
    commands::Service,
    desktop::{self, Pending},
    files::Files,
    notify,
};

enum Order {
    Cancel,
    Now,
}

#[derive(Default)]
pub struct Outbox {
    waiting: Mutex<HashMap<String, oneshot::Sender<Order>>>,
    sending: std::sync::atomic::AtomicUsize,
    /// Un message n'est ni parti ni enregistré en brouillon.
    stuck: std::sync::atomic::AtomicBool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Outcome {
    id: String,
    warning: Option<String>,
    error: Option<Failure>,
    account: String,
    /// Copie gardée dans les brouillons après un échec.
    saved: Option<MsgRef>,
}

#[derive(Clone, Serialize)]
struct Failure {
    code: &'static str,
    message: String,
}

impl Outbox {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, oneshot::Sender<Order>>> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn queue(
        &self,
        app: &AppHandle,
        id: String,
        draft: Draft,
        files: Vec<File>,
        ids: Vec<String>,
        delay: u32,
    ) {
        use std::sync::atomic::Ordering::SeqCst;
        let (tx, rx) = oneshot::channel();
        self.lock().insert(id.clone(), tx);
        self.sending.fetch_add(1, SeqCst);
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let order = tokio::time::timeout(Duration::from_secs(delay.into()), rx).await;
            let outbox = app.state::<Outbox>();
            outbox.lock().remove(&id);
            if !matches!(order, Ok(Ok(Order::Cancel))) {
                let result = app.state::<Service>().send(&draft, files).await;
                let (warning, error) = match result {
                    Ok(w) => (w, None),
                    Err(e) => (
                        None,
                        Some(Failure {
                            code: e.code(),
                            message: Error::to_string(&e),
                        }),
                    ),
                };
                let mut saved = None;
                if let Some(e) = &error {
                    saved = rescue(&app, &draft, &ids, &e.message).await;
                    outbox.stuck.fetch_or(saved.is_none(), SeqCst);
                }
                let _ = app.emit(
                    "sent",
                    Outcome {
                        id,
                        warning,
                        error,
                        account: draft.account,
                        saved,
                    },
                );
            }
            outbox.sending.fetch_sub(1, SeqCst);
        });
    }

    /// Vrai si l'envoi a pu être annulé.
    pub fn cancel(&self, id: &str) -> bool {
        self.lock()
            .remove(id)
            .is_some_and(|tx| tx.send(Order::Cancel).is_ok())
    }

    /// Envoie tout de suite ce qui attend, puis attend la fin des envois (90 s au plus). L'erreur
    /// dit pourquoi un message serait perdu en quittant.
    pub async fn flush(&self) -> Result<(), &'static str> {
        self.stuck.store(false, std::sync::atomic::Ordering::SeqCst);
        for (_, tx) in self.lock().drain() {
            let _ = tx.send(Order::Now);
        }
        let start = Instant::now();
        while self.sending.load(std::sync::atomic::Ordering::SeqCst) > 0
            && start.elapsed() < Duration::from_secs(90)
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        verdict(
            self.sending.load(std::sync::atomic::Ordering::SeqCst),
            self.stuck.load(std::sync::atomic::Ordering::SeqCst),
        )
    }
}

fn verdict(sending: usize, stuck: bool) -> Result<(), &'static str> {
    if stuck {
        Err("Un message n'a pas pu partir. Réglez-le d'abord.")
    } else if sending > 0 {
        Err("Un message est encore en cours d'envoi. Réessayez dans un instant.")
    } else {
        Ok(())
    }
}

/// Un envoi a échoué : copie dans les brouillons, puis alerte. Sans fenêtre visible, la page ne
/// pourrait rien dire ; le message l'attend à sa prochaine ouverture.
async fn rescue(app: &AppHandle, draft: &Draft, ids: &[String], why: &str) -> Option<MsgRef> {
    let files = app.state::<Files>();
    let saved = match files.read(ids).await {
        Ok(data) => app.state::<Service>().save_draft(draft, data).await.ok(),
        Err(_) => None,
    };
    let window = app.get_webview_window("main");
    let seen = window
        .as_ref()
        .is_some_and(|w| w.is_visible().unwrap_or(false));
    if !seen {
        let end = if saved.is_some() {
            "Une copie est dans vos brouillons."
        } else {
            "Ouvrez Pocket Mail pour ne pas le perdre."
        };
        notify::show(app, "Message non envoyé", &format!("{why} {end}"), None);
    }
    if window.is_none() {
        let mut draft = Box::new(draft.clone());
        draft.draft = saved.clone().or(draft.draft);
        let pending = Pending::Failed {
            draft,
            files: files.picked(ids),
            message: why.into(),
        };
        desktop::later(app, pending);
    }
    saved
}

#[cfg(test)]
mod tests {
    use super::verdict;

    #[test]
    fn a_message_still_leaving_blocks_the_exit() {
        assert!(verdict(0, false).is_ok());
        assert!(verdict(1, false).is_err_and(|why| why.contains("en cours")));
        assert!(verdict(0, true).is_err());
    }
}
