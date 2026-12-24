//! Envoi différé de quelques secondes, le temps de se raviser.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use pocketmail_core::{
    Error,
    compose::{Draft, File},
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::oneshot;

use crate::commands::Service;

enum Order {
    Cancel,
    Now,
}

#[derive(Default)]
pub struct Outbox {
    waiting: Mutex<HashMap<String, oneshot::Sender<Order>>>,
    sending: std::sync::atomic::AtomicUsize,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Outcome {
    id: String,
    warning: Option<String>,
    error: Option<Failure>,
    account: String,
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

    pub fn queue(&self, app: &AppHandle, id: String, draft: Draft, files: Vec<File>, delay: u32) {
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
                let _ = app.emit(
                    "sent",
                    Outcome {
                        id,
                        warning,
                        error,
                        account: draft.account,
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

    /// Envoie tout de suite ce qui attend, puis attend la fin des envois (90 s au plus).
    pub async fn flush(&self) {
        for (_, tx) in self.lock().drain() {
            let _ = tx.send(Order::Now);
        }
        let start = Instant::now();
        while self.sending.load(std::sync::atomic::Ordering::SeqCst) > 0
            && start.elapsed() < Duration::from_secs(90)
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}
