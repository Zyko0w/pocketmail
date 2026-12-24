//! Cœur de Pocket Mail : comptes, IMAP/SMTP, cache en mémoire, règles, export et serveur MCP.
//!
//! Principe directeur : **aucun mail n'est écrit sur le disque**. Les en-têtes et les corps
//! vivent dans un cache mémoire borné ([`cache`]) ; seuls les réglages (fichier JSON, sans
//! secret) et les identifiants (gestionnaire d'identifiants Windows) sont persistés.

pub mod backup;
pub mod cache;
pub mod compose;
pub mod config;
pub mod error;
pub mod imap;
#[cfg(feature = "mcp")]
pub mod mcp;
pub mod mime;
pub mod model;
pub mod oauth;
pub mod provider;
pub mod rules;
pub mod sanitize;
pub mod secrets;
pub mod service;
pub mod tls;
pub mod watch;

pub use error::{Error, Result};
pub use service::MailService;
