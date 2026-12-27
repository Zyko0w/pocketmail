//! Ce qui attend une date : mails à revoir plus tard et envois programmés.
//!
//! Rien n'est copié sur l'appareil : le mail attend dans le dossier « Rappels » du compte, le
//! message programmé dans ses brouillons. Il ne reste ici qu'une date et une référence.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::{
    Error, MailService, Result, compose,
    compose::{Draft, File},
    model::*,
    service::new_id,
};

/// Dossier des mails mis de côté, visible dans tous les logiciels.
const FOLDER: &str = "Rappels";
/// Nouvel essai quand le réseau manque à l'échéance.
const RETRY: i64 = 120;

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn future(at: i64) -> Result<()> {
    if at <= now() {
        return Err(Error::invalid("Choisissez une date à venir."));
    }
    Ok(())
}

impl MailService {
    async fn later_folder(&self, account: &str) -> Result<String> {
        let known = self.folders(account, false).await?.into_iter().find(|f| {
            f.selectable && f.role.is_none() && f.segments.last().is_some_and(|s| s == FOLDER)
        });
        match known {
            Some(f) => Ok(f.path),
            None => self.create_folder(account, None, FOLDER).await,
        }
    }

    /// Sort ces mails de la réception jusqu'à la date donnée.
    pub async fn snooze(&self, messages: &[MsgRef], at: i64) -> Result<()> {
        future(at)?;
        for m in messages {
            let row = self.row(m).await?;
            if row.message_id.is_empty() {
                return Err(Error::invalid(
                    "Ce message n'a pas d'identifiant : il ne pourrait pas être retrouvé.",
                ));
            }
            let folder = self.later_folder(&m.account).await?;
            // Noté d'abord : si le déplacement échoue, l'échéance ne trouvera rien à faire.
            let item = Later {
                id: new_id()?,
                kind: LaterKind::Snooze,
                account: m.account.clone(),
                folder: folder.clone(),
                message_id: row.message_id,
                at,
                title: row.subject,
                replied: None,
            };
            let id = item.id.clone();
            self.config.update(|c| {
                c.later.retain(|l| {
                    l.kind != LaterKind::Snooze
                        || l.account != item.account
                        || l.message_id != item.message_id
                });
                c.later.push(item);
                Ok(())
            })?;
            if let Err(e) = self.move_messages(std::slice::from_ref(m), &folder).await {
                self.forget_later(&id)?;
                return Err(e);
            }
        }
        Ok(())
    }

    /// Dépose le message dans les brouillons et note son heure de départ.
    pub async fn schedule(&self, d: &Draft, files: Vec<File>, at: i64) -> Result<Later> {
        future(at)?;
        // Les erreurs d'adresse doivent apparaître maintenant, pas à l'échéance.
        compose::build(&self.config.account(&d.account)?, d, vec![], true)?;
        let saved = self.save_draft(d, files).await?;
        let message_id = self.row(&saved).await?.message_id;
        let item = Later {
            id: new_id()?,
            kind: LaterKind::Send,
            account: d.account.clone(),
            folder: saved.folder,
            message_id,
            at,
            title: d.subject.clone(),
            replied: d.replied.clone(),
        };
        self.config.update(|c| {
            c.later.push(item.clone());
            Ok(())
        })?;
        Ok(item)
    }

    fn forget_later(&self, id: &str) -> Result<()> {
        self.config.update(|c| {
            c.later.retain(|l| l.id != id);
            Ok(())
        })
    }

    /// Annule une attente : le mail revient en réception, le message programmé reste en brouillon.
    pub async fn cancel_later(&self, id: &str) -> Result<()> {
        let item = self.config.get().later.into_iter().find(|l| l.id == id);
        let item = item.ok_or_else(|| Error::NotFound("ce rappel".into()))?;
        if item.kind == LaterKind::Snooze {
            self.wake(&item).await?;
        }
        self.forget_later(id)
    }

    /// Change la date ; une date passée déclenche au prochain passage.
    pub fn move_later(&self, id: &str, at: i64) -> Result<()> {
        self.config.update(|c| {
            let l = c.later.iter_mut().find(|l| l.id == id);
            l.ok_or_else(|| Error::NotFound("ce rappel".into()))?.at = at;
            Ok(())
        })
    }

    async fn wake(&self, l: &Later) -> Result<Option<Row>> {
        let Some(at) = self.find(&l.account, &l.folder, &l.message_id).await? else {
            // Déjà déplacé ou supprimé depuis un autre logiciel.
            return Ok(None);
        };
        self.mark(std::slice::from_ref(&at), "seen", false).await?;
        self.move_messages(&[at], "INBOX").await?;
        match self.find(&l.account, "INBOX", &l.message_id).await? {
            Some(m) => Ok(Some(self.row(&m).await?)),
            None => Ok(None),
        }
    }

    /// Traite les échéances passées. À appeler régulièrement.
    pub async fn run_due(&self) -> Vec<Due> {
        let _one = self.due.lock().await;
        let limit = now();
        let ready: Vec<Later> = self
            .config
            .get()
            .later
            .into_iter()
            .filter(|l| l.at <= limit)
            .collect();
        let mut out = vec![];
        for item in ready {
            // Retiré avant d'agir : un arrêt brutal ne doit jamais envoyer deux fois. Le
            // brouillon, lui, reste sur le serveur.
            if self.forget_later(&item.id).is_err() {
                continue;
            }
            let result = match item.kind {
                LaterKind::Snooze => self.wake(&item).await.map_err(|e| (e, true)),
                LaterKind::Send => self.send_stored(&item).await.map(|()| None),
            };
            match result {
                Ok(row) => {
                    if row.is_some() || item.kind == LaterKind::Send {
                        out.push(Due {
                            item,
                            row,
                            error: None,
                        });
                    }
                }
                Err((Error::Connect { .. } | Error::Timeout, true)) => {
                    let _ = self.config.update(|c| {
                        c.later.push(Later {
                            at: limit + RETRY,
                            ..item
                        });
                        Ok(())
                    });
                }
                Err((e, _)) => out.push(Due {
                    item,
                    row: None,
                    error: Some(e.to_string()),
                }),
            }
        }
        out
    }

    /// Envoie un brouillon du serveur. Le booléen dit si un nouvel essai est sans danger.
    async fn send_stored(&self, l: &Later) -> Result<(), (Error, bool)> {
        let safe = |e: Error| (e, true);
        let account = self.config.account(&l.account).map_err(safe)?;
        let at = self
            .find(&l.account, &l.folder, &l.message_id)
            .await
            .map_err(safe)?
            .ok_or_else(|| safe(Error::NotFound("le brouillon à envoyer".into())))?;
        let raw = self.raw(&at).await.map_err(safe)?;
        let built = compose::from_stored(&account, &raw, now()).map_err(safe)?;
        let cred = self.credential(&account).await.map_err(safe)?;
        // Serveur d'envoi injoignable : constaté avant de transmettre quoi que ce soit.
        let smtp = compose::transport(&account, &cred).await.map_err(safe)?;
        if smtp.test_connection().await.is_err() {
            return Err(safe(Error::Connect {
                host: account.smtp.host.clone(),
                reason: "serveur d'envoi injoignable".into(),
            }));
        }
        compose::send(&account, &cred, &built)
            .await
            .map_err(|e| (e, false))?;
        self.after_sending(&account, &built, l.replied.as_ref(), Some(&at))
            .await;
        Ok(())
    }
}
