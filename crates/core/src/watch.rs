//! Réception en temps réel : une connexion IDLE par compte sur la boîte de réception.

use std::{sync::Arc, time::Duration};

use async_imap::extensions::idle::IdleResponse;
use serde::Serialize;
use tokio::{
    sync::mpsc::UnboundedSender,
    time::{sleep, timeout},
};

use crate::{Error, MailService, Result, model::Row};

/// Les box coupent souvent une connexion muette après dix minutes.
const IDLE: Duration = Duration::from_secs(9 * 60);
const POLL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum Event {
    /// Nouveaux messages non lus, après application des règles.
    Arrived { account: String, rows: Vec<Row> },
    /// Le contenu de la boîte a changé (lecture ailleurs, suppression…).
    Changed { account: String },
    Status {
        account: String,
        online: bool,
        code: Option<String>,
        message: Option<String>,
    },
}

/// Surveille un compte jusqu'à l'annulation de la tâche.
pub async fn watch(service: Arc<MailService>, account: String, tx: UnboundedSender<Event>) {
    let mut wait = Duration::from_secs(2);
    let mut last: Option<u32> = None;
    loop {
        let error = match session(&service, &account, &mut last, &tx, &mut wait).await {
            Ok(()) => continue,
            Err(e) => e,
        };
        let fatal = matches!(
            error,
            Error::NeedsReauth | Error::Auth { .. } | Error::NotFound(_)
        );
        let status = Event::Status {
            account: account.clone(),
            online: false,
            code: Some(error.code().into()),
            message: Some(error.to_string()),
        };
        // Réessayer un mot de passe refusé ferait bloquer le compte par le fournisseur.
        if tx.send(status).is_err() || fatal {
            return;
        }
        sleep(wait).await;
        wait = (wait * 2).min(Duration::from_secs(300));
    }
}

async fn session(
    service: &MailService,
    account: &str,
    last: &mut Option<u32>,
    tx: &UnboundedSender<Event>,
    wait: &mut Duration,
) -> Result<()> {
    let config = service.config.account(account)?;
    let mut conn = service.connect(&config).await?;
    let m = conn.select("INBOX").await?;
    // Au démarrage, l'existant n'est pas « nouveau » ; après une coupure, on rattrape.
    let mut seen = *last.get_or_insert(m.uid_next.unwrap_or(1).saturating_sub(1));
    *wait = Duration::from_secs(2);
    let _ = tx.send(Event::Status {
        account: account.into(),
        online: true,
        code: None,
        message: None,
    });
    let idle = conn.caps.idle;
    let mut session = conn.session;
    loop {
        let (top, rows) = service.arrivals(account, seen).await?;
        seen = top;
        *last = Some(top);
        let rows: Vec<Row> = rows.into_iter().filter(|r| !r.seen).collect();
        if !rows.is_empty() {
            let _ = tx.send(Event::Arrived {
                account: account.into(),
                rows,
            });
        }
        if idle {
            let mut handle = session.idle();
            timeout(Duration::from_secs(30), handle.init()).await??;
            let response = {
                let (wait, _stop) = handle.wait_with_timeout(IDLE);
                wait.await?
            };
            session = timeout(Duration::from_secs(30), handle.done()).await??;
            if matches!(response, IdleResponse::NewData(_)) {
                let _ = tx.send(Event::Changed {
                    account: account.into(),
                });
            }
        } else {
            sleep(POLL).await;
            timeout(Duration::from_secs(30), session.noop()).await??;
            let _ = tx.send(Event::Changed {
                account: account.into(),
            });
        }
    }
}
