//! Cœur de Pocket Mail : comptes, IMAP/SMTP, cache en mémoire, règles, export et serveur MCP.
//!
//! Principe directeur : **le serveur fait foi, l'appareil n'accumule rien**. Les mails vivent
//! dans un cache mémoire borné ([`cache`]) ; les derniers sont aussi gardés, chiffrés, dans une
//! réserve plafonnée qui se vide toute seule ([`store`]) et que l'on peut couper. Les réglages
//! (fichier JSON, sans secret) et les identifiants (coffre du système) sont persistés.

pub mod backup;
pub mod cache;
pub mod compose;
pub mod config;
pub mod crypto;
pub mod error;
mod guard;
pub mod imap;
pub mod invite;
pub mod keys;
pub mod later;
#[cfg(feature = "mcp")]
pub mod mcp;
pub mod mime;
pub mod model;
pub mod oauth;
pub mod privacy;
pub mod provider;
pub mod rules;
pub mod sanitize;
pub mod secrets;
pub mod service;
pub mod store;
pub mod tidy;
pub mod tls;
pub mod updates;
pub mod watch;

pub use error::{Error, Result};
pub use service::MailService;
