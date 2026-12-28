//! Réception en temps réel : une connexion IDLE par compte sur la boîte de réception.

use std::{sync::Arc, time::Duration};

use async_imap::extensions::idle::IdleResponse;
use serde::Serialize;
use tokio::{
    sync::mpsc::UnboundedSender,
    time::{sleep, timeout},
};

use crate::{
    Error, MailService, Result,
    model::{Row, Source},
    service::Mark,
};

/// Les box coupent souvent une connexion muette après dix minutes.
const IDLE: Duration = Duration::from_secs(9 * 60);
const POLL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum Event {
    /// Nouveaux messages non lus, après application des règles.
    Arrived { account: String, rows: Vec<Row> },
    /// Une règle n'a pas pu s'appliquer ; la réception continue.
    Problem { account: String, message: String },
    /// Le contenu de la boîte a changé (lecture ailleurs, suppression…).
    Changed { account: String },
    Status {
        account: String,
        online: bool,
        code: Option<String>,
        message: Option<String>,
    },
}

/// Surveille la réception d'un compte jusqu'à l'annulation de la tâche.
pub async fn watch(service: Arc<MailService>, account: String, tx: UnboundedSender<Event>) {
    let folder = "INBOX".into();
    watch_folder(service, Source { account, folder }, tx).await;
}

/// Surveille un dossier. Seule la réception renseigne l'état du compte.
pub async fn watch_folder(service: Arc<MailService>, source: Source, tx: UnboundedSender<Event>) {
    let main = source.folder.eq_ignore_ascii_case("INBOX");
    let mut wait = Duration::from_secs(2);
    loop {
        let error = match session(&service, &source, &tx, &mut wait).await {
            Ok(()) => continue,
            Err(e) => e,
        };
        let fatal = matches!(
            error,
            Error::NeedsReauth | Error::Auth { .. } | Error::NotFound(_)
        );
        let status = Event::Status {
            account: source.account.clone(),
            online: false,
            code: Some(error.code().into()),
            message: Some(error.to_string()),
        };
        // Réessayer un mot de passe refusé ferait bloquer le compte par le fournisseur.
        if (main && tx.send(status).is_err()) || tx.is_closed() || fatal {
            return;
        }
        // Dossier surveillé renommé ou supprimé ailleurs.
        if !main && matches!(error, Error::Server(_)) {
            return;
        }
        sleep(wait).await;
        wait = (wait * 2).min(Duration::from_secs(300));
    }
}

async fn session(
    service: &MailService,
    source: &Source,
    tx: &UnboundedSender<Event>,
    wait: &mut Duration,
) -> Result<()> {
    let account = source.account.as_str();
    let main = source.folder.eq_ignore_ascii_case("INBOX");
    let config = service.config.account(account)?;
    let mut conn = service.connect(&config).await?;
    let m = conn.select(&source.folder).await?;
    // Au démarrage, l'existant n'est pas « nouveau » ; après une coupure ou une veille, on
    // rattrape à partir du dernier message relevé.
    let mut seen = service.mark_of(source).unwrap_or(Mark {
        validity: m.uid_validity.unwrap_or(0),
        uid: m.uid_next.unwrap_or(1).saturating_sub(1),
    });
    service.set_mark(source, seen);
    *wait = Duration::from_secs(2);
    if main {
        let _ = tx.send(Event::Status {
            account: account.into(),
            online: true,
            code: None,
            message: None,
        });
    }
    let idle = conn.caps.idle;
    let mut session = conn.session;
    let mut first = true;
    loop {
        let new = service.arrivals(source, seen).await?;
        let fresh = !new.rows.is_empty();
        // Dossier renuméroté : la liste affichée désigne des messages qui n'existent plus.
        if new.top.validity != seen.validity {
            let _ = tx.send(Event::Changed {
                account: account.into(),
            });
        }
        seen = new.top;
        for message in new.problems {
            let _ = tx.send(Event::Problem {
                account: account.into(),
                message,
            });
        }
        let rows: Vec<Row> = new.rows.into_iter().filter(|r| !r.seen).collect();
        if !rows.is_empty() {
            let _ = tx.send(Event::Arrived {
                account: account.into(),
                rows,
            });
        }
        if new.more {
            continue;
        }
        if main && (fresh || first) {
            // Facultatif : un échec ne doit pas interrompre la surveillance.
            let _ = service.prefetch(account).await;
            if first {
                let _ = service.seed_contacts(account).await;
            }
            first = false;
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
