//! OAuth 2.0 pour applications natives (RFC 8252) : navigateur du système, PKCE S256, retour
//! sur la boucle locale avec vérification de `state`.

use std::time::Duration;

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    time::timeout,
};
use url::Url;

use crate::{Error, Result, model::AuthKind};

const WAIT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone)]
pub struct Client {
    pub kind: AuthKind,
    pub id: String,
    /// Google en fournit un aux applications de bureau ; Microsoft n'en utilise pas.
    pub secret: Option<String>,
}

/// Inscription de Pocket Mail chez Google ou Microsoft, fournie à la compilation. Google précise
/// que le code « secret » d'une application installée n'en est pas un ; il reste hors du dépôt.
pub fn built_in(kind: AuthKind) -> Option<Client> {
    let (id, secret) = match kind {
        AuthKind::Google => (
            option_env!("POCKETMAIL_GOOGLE_ID"),
            option_env!("POCKETMAIL_GOOGLE_SECRET"),
        ),
        AuthKind::Microsoft => (option_env!("POCKETMAIL_MICROSOFT_ID"), None),
        AuthKind::Password => (None, None),
    };
    let id = id.map(str::trim).filter(|s| !s.is_empty())?.to_string();
    let secret = secret.map(|s| s.trim().to_string());
    Some(Client { kind, id, secret })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_in: u64,
}

struct Endpoints {
    auth: &'static str,
    token: &'static str,
    scope: &'static str,
}

fn endpoints(kind: AuthKind) -> Result<Endpoints> {
    match kind {
        AuthKind::Google => Ok(Endpoints {
            auth: "https://accounts.google.com/o/oauth2/v2/auth",
            token: "https://oauth2.googleapis.com/token",
            scope: "https://mail.google.com/",
        }),
        AuthKind::Microsoft => Ok(Endpoints {
            auth: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            token: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            scope: "offline_access https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send",
        }),
        AuthKind::Password => Err(Error::invalid("Ce compte n'utilise pas OAuth.")),
    }
}

fn random() -> Result<String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| Error::invalid(e.to_string()))?;
    Ok(BASE64_URL_SAFE_NO_PAD.encode(b))
}

fn challenge(verifier: &str) -> String {
    BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(verifier))
}

fn auth_url(
    client: &Client,
    email: &str,
    redirect: &str,
    state: &str,
    verifier: &str,
) -> Result<Url> {
    let ep = endpoints(client.kind)?;
    let mut url = Url::parse(ep.auth).map_err(|e| Error::invalid(e.to_string()))?;
    url.query_pairs_mut()
        .append_pair("client_id", &client.id)
        .append_pair("redirect_uri", redirect)
        .append_pair("response_type", "code")
        .append_pair("scope", ep.scope)
        .append_pair("state", state)
        .append_pair("code_challenge", &challenge(verifier))
        .append_pair("code_challenge_method", "S256")
        .append_pair("login_hint", email);
    if client.kind == AuthKind::Google {
        url.query_pairs_mut()
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent");
    }
    Ok(url)
}

/// Lance la connexion : `open` ouvre l'URL dans le navigateur, puis on attend le retour.
pub async fn authorize(
    http: &reqwest::Client,
    client: &Client,
    email: &str,
    open: impl FnOnce(&str) -> Result<()>,
) -> Result<Tokens> {
    if client.id.trim().is_empty() {
        return Err(Error::invalid(
            "Renseignez d'abord l'identifiant client dans Réglages, Connexions Google et Microsoft.",
        ));
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    // Microsoft n'accepte un port libre que pour « http://localhost ».
    let redirect = match client.kind {
        AuthKind::Microsoft => format!("http://localhost:{port}"),
        _ => format!("http://127.0.0.1:{port}"),
    };
    let (state, verifier) = (random()?, random()?);
    open(auth_url(client, email, &redirect, &state, &verifier)?.as_str())?;
    let code = timeout(WAIT, wait_for_code(&listener, &state)).await??;
    let mut form = vec![
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("redirect_uri", &redirect),
        ("code_verifier", &verifier),
    ];
    request(http, client, &mut form).await
}

async fn wait_for_code(listener: &TcpListener, state: &str) -> Result<String> {
    loop {
        let (stream, _) = listener.accept().await?;
        // Le navigateur peut demander /favicon.ico : on ignore tout sauf la bonne réponse.
        if let Ok(Some(result)) = timeout(Duration::from_secs(5), callback(stream, state))
            .await
            .unwrap_or(Ok(None))
        {
            return result;
        }
    }
}

async fn callback(mut stream: TcpStream, state: &str) -> std::io::Result<Option<Result<String>>> {
    let mut line = String::new();
    {
        use tokio::io::AsyncReadExt;
        BufReader::new((&mut stream).take(8192))
            .read_line(&mut line)
            .await?;
    }
    let outcome = line
        .split(' ')
        .nth(1)
        .and_then(|path| parse_callback(path, state));
    let (status, text) = match &outcome {
        Some(Ok(_)) => (
            "200 OK",
            "Compte connecté. Vous pouvez fermer cet onglet et revenir à Pocket Mail.",
        ),
        Some(Err(_)) => (
            "200 OK",
            "Connexion annulée. Revenez à Pocket Mail pour réessayer.",
        ),
        None => ("404 Not Found", ""),
    };
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Pocket Mail</title><body style=\"font:18px system-ui;display:grid;place-items:center;height:90vh\">{text}"
    );
    stream
        .write_all(
            format!(
                "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .await?;
    stream.shutdown().await?;
    Ok(outcome)
}

fn parse_callback(path: &str, state: &str) -> Option<Result<String>> {
    let url = Url::parse("http://localhost").ok()?.join(path).ok()?;
    let get = |k: &str| {
        url.query_pairs()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.into_owned())
    };
    if get("state")? != state {
        return None;
    }
    if let Some(code) = get("code") {
        return Some(Ok(code));
    }
    get("error").map(|e| Err(Error::invalid(format!("Connexion refusée ({e})."))))
}

pub async fn refresh(http: &reqwest::Client, client: &Client, token: &str) -> Result<Tokens> {
    request(
        http,
        client,
        &mut vec![("grant_type", "refresh_token"), ("refresh_token", token)],
    )
    .await
}

async fn request<'a>(
    http: &reqwest::Client,
    client: &'a Client,
    form: &mut Vec<(&'a str, &'a str)>,
) -> Result<Tokens> {
    #[derive(Deserialize)]
    struct Failure {
        error: String,
        #[serde(default)]
        error_description: String,
    }
    let ep = endpoints(client.kind)?;
    form.push(("client_id", &client.id));
    form.push(("scope", ep.scope));
    if let Some(secret) = client.secret.as_deref().filter(|s| !s.is_empty()) {
        form.push(("client_secret", secret));
    }
    let net = |e: reqwest::Error| Error::Connect {
        host: "le service de connexion".into(),
        reason: e.without_url().to_string(),
    };
    let resp = http.post(ep.token).form(form).send().await.map_err(net)?;
    if resp.status().is_success() {
        return resp.json().await.map_err(net);
    }
    let failure: Failure = resp.json().await.map_err(net)?;
    if failure.error == "invalid_grant" {
        return Err(Error::NeedsReauth);
    }
    let first = failure
        .error_description
        .lines()
        .next()
        .unwrap_or_default()
        .to_string();
    Err(Error::invalid(format!(
        "Connexion refusée ({}). {first}",
        failure.error
    )))
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests")]
mod tests {
    use super::*;

    #[test]
    fn challenge_matches_rfc7636_vector() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn callback_with_wrong_state_is_ignored() {
        assert!(parse_callback("/?code=x&state=autre", "attendu").is_none());
    }

    #[test]
    fn callback_with_right_state_returns_code() {
        assert_eq!(
            parse_callback("/?state=ok&code=4%2Fabc", "ok")
                .unwrap()
                .unwrap(),
            "4/abc"
        );
    }
}
