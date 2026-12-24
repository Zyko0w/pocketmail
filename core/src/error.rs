//! Erreur unique du cœur. Les messages sont destinés à l'utilisateur : ils disent quoi faire.

use serde::{Serialize, Serializer, ser::SerializeStruct};

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Identifiants refusés par {host}. {hint}")]
    Auth { host: String, hint: String },
    #[error("La connexion de ce compte a expiré. Reconnectez-le depuis Réglages, Comptes.")]
    NeedsReauth,
    #[error("Impossible de joindre {host} : {reason}")]
    Connect { host: String, reason: String },
    #[error("Le serveur n'a pas répondu à temps. Vérifiez votre connexion puis réessayez.")]
    Timeout,
    #[error("Le serveur de messagerie a refusé l'opération : {0}")]
    Server(String),
    #[error("Envoi impossible : {0}")]
    Smtp(String),
    #[error("Introuvable : {0}")]
    NotFound(String),
    #[error("{0}")]
    Invalid(String),
    #[error("Action non autorisée : {0}")]
    Denied(String),
    #[error("Mot de passe incorrect ou fichier d'export endommagé.")]
    BadBackup,
    #[error("Coffre d'identifiants indisponible : {0}")]
    Secrets(String),
    #[error("Fichier : {0}")]
    Io(#[from] std::io::Error),
}

impl Error {
    /// Code stable, exploitable par l'interface.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Auth { .. } => "auth",
            Self::NeedsReauth => "needs_reauth",
            Self::Connect { .. } => "connect",
            Self::Timeout => "timeout",
            Self::Server(_) => "server",
            Self::Smtp(_) => "smtp",
            Self::NotFound(_) => "not_found",
            Self::Invalid(_) => "invalid",
            Self::Denied(_) => "denied",
            Self::BadBackup => "bad_backup",
            Self::Secrets(_) => "secrets",
            Self::Io(_) => "io",
        }
    }

    pub fn invalid(msg: impl Into<String>) -> Self {
        Self::Invalid(msg.into())
    }
}

impl From<async_imap::error::Error> for Error {
    fn from(e: async_imap::error::Error) -> Self {
        use async_imap::error::Error as E;
        match e {
            E::No(m) | E::Bad(m) => Self::Server(m),
            E::Io(e) => Self::Connect {
                host: "le serveur".into(),
                reason: e.to_string(),
            },
            E::ConnectionLost => Self::Connect {
                host: "le serveur".into(),
                reason: "connexion perdue".into(),
            },
            other => Self::Server(other.to_string()),
        }
    }
}

impl From<tokio::time::error::Elapsed> for Error {
    fn from(_: tokio::time::error::Elapsed) -> Self {
        Self::Timeout
    }
}

impl Serialize for Error {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("Error", 2)?;
        st.serialize_field("code", self.code())?;
        st.serialize_field("message", &self.to_string())?;
        st.end()
    }
}
