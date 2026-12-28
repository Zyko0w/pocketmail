//! Filtre placé devant l'analyseur IMAP, qui descend dans les parenthèses sans aucune limite.
//!
//! La structure d'un message (`BODYSTRUCTURE`) reflète l'imbrication choisie par l'expéditeur : un
//! mail assez profond épuiserait la pile et fermerait l'application. Une réponse anormale coupe
//! donc la connexion, et seule cette demande échoue.

use std::{
    io,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::tls::BoxStream;

/// Un vrai message dépasse rarement dix niveaux.
const MAX_DEPTH: u32 = 60;
/// Aucun fournisseur n'accepte des messages aussi gros.
const MAX_LITERAL: u64 = 300 << 20;

/// Début de ligne gardé pour lire la réponse finale d'une commande.
const MAX_LINE: usize = 300;

/// Ce que la connexion a vu passer.
#[derive(Debug, Default)]
pub struct Wire {
    /// Octets reçus, pour distinguer un gros message lent d'un serveur muet.
    pub received: AtomicU64,
    /// Refus de la dernière commande terminée. `async-imap` n'en dit rien pour FETCH, STORE et
    /// SEARCH : un ordre refusé passerait pour exécuté.
    refused: Mutex<Option<String>>,
}

impl Wire {
    pub fn refusal(&self) -> Option<String> {
        self.refused.lock().ok()?.take()
    }
}

/// Réponse finale (« a1 NO [CODE] raison ») : `Some(None)` si la commande est acceptée.
fn outcome(line: &[u8]) -> Option<Option<String>> {
    if matches!(line.first(), None | Some(b'*' | b'+')) {
        return None;
    }
    let line = String::from_utf8_lossy(line);
    let mut words = line.trim_end().splitn(3, ' ').skip(1);
    let (status, reason) = (words.next()?, words.next().unwrap_or_default());
    let is = |s: &str| status.eq_ignore_ascii_case(s);
    // Un message supprimé entre-temps n'est pas un refus.
    if is("OK") || reason.to_ascii_uppercase().starts_with("[EXPUNGEISSUED]") {
        return Some(None);
    }
    (is("NO") || is("BAD")).then(|| {
        Some(if reason.is_empty() {
            "sans explication".into()
        } else {
            reason.into()
        })
    })
}

#[derive(Debug, Default)]
struct Scan {
    depth: u32,
    quoted: bool,
    escaped: bool,
    /// Longueur en cours de lecture entre accolades, puis octets de ce bloc restant à sauter.
    size: Option<u64>,
    skip: u64,
    line: Vec<u8>,
    /// Issue de la dernière commande terminée, à relever.
    done: Option<Option<String>>,
}

impl Scan {
    fn accept(&mut self, mut data: &[u8]) -> bool {
        while let Some((&b, rest)) = data.split_first() {
            if self.skip > 0 {
                let n = usize::try_from(self.skip)
                    .unwrap_or(usize::MAX)
                    .min(data.len());
                self.skip -= n as u64;
                data = &data[n..];
                continue;
            }
            data = rest;
            if b == b'\n' {
                // Une annonce de bloc termine la ligne ; sinon, la réponse suivante repart de zéro.
                match self.size.take() {
                    Some(n) => self.skip = n,
                    None => {
                        self.depth = 0;
                        if let Some(o) = outcome(&self.line) {
                            self.done = Some(o);
                        }
                        self.line.clear();
                    }
                }
                (self.quoted, self.escaped) = (false, false);
                continue;
            }
            if self.line.len() < MAX_LINE {
                self.line.push(b);
            }
            if self.quoted {
                match b {
                    _ if self.escaped => self.escaped = false,
                    b'\\' => self.escaped = true,
                    b'"' => self.quoted = false,
                    _ => {}
                }
                continue;
            }
            match b {
                b'0'..=b'9' if self.size.is_some() => {
                    let n = self.size.unwrap_or(0).saturating_mul(10);
                    self.size = Some(n.saturating_add(u64::from(b - b'0')));
                    if self.size > Some(MAX_LITERAL) {
                        return false;
                    }
                }
                b'+' | b'}' | b'\r' => {}
                b'{' => self.size = Some(0),
                _ => {
                    self.size = None;
                    match b {
                        b'"' => self.quoted = true,
                        b'(' => self.depth += 1,
                        b')' => self.depth = self.depth.saturating_sub(1),
                        _ => {}
                    }
                    if self.depth > MAX_DEPTH {
                        return false;
                    }
                }
            }
        }
        true
    }
}

#[derive(Debug)]
pub struct Guard {
    inner: BoxStream,
    scan: Scan,
    wire: Arc<Wire>,
}

impl Guard {
    pub fn new(inner: BoxStream, wire: Arc<Wire>) -> Self {
        Self {
            inner,
            scan: Scan::default(),
            wire,
        }
    }
}

impl AsyncRead for Guard {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        std::task::ready!(Pin::new(&mut self.inner).poll_read(cx, buf))?;
        let new = &buf.filled()[before..];
        // `async-imap` prend une connexion fermée pour la fin normale d'une réponse : une liste
        // tronquée ou un ordre jamais exécuté passeraient pour réussis.
        if new.is_empty() && buf.remaining() > 0 {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "connexion fermée par le serveur",
            )));
        }
        self.wire
            .received
            .fetch_add(new.len() as u64, Ordering::Relaxed);
        if self.scan.accept(new) {
            if let Some(o) = self.scan.done.take()
                && let Ok(mut refused) = self.wire.refused.lock()
            {
                *refused = o;
            }
            return Poll::Ready(Ok(()));
        }
        buf.set_filled(before);
        Poll::Ready(Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "réponse anormale du serveur",
        )))
    }
}

impl AsyncWrite for Guard {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, data)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Même verdict quel que soit le découpage des paquets.
    fn verdict(data: &[u8]) -> bool {
        let whole = Scan::default().accept(data);
        let mut s = Scan::default();
        let split = data.chunks(1).all(|c| s.accept(c));
        assert_eq!(whole, split);
        whole
    }

    #[test]
    fn depth_is_counted_outside_texts_and_blocks() {
        let deep = "(".repeat(61);
        assert!(!verdict(deep.as_bytes()));
        assert!(verdict("(".repeat(60).as_bytes()));
        assert!(verdict(
            format!("* 1 FETCH (X \"\\\"{deep}\")\r\n").as_bytes()
        ));
        assert!(verdict(
            format!("* 1 FETCH (BODY[] {{61}}\r\n{deep})\r\n").as_bytes()
        ));
        assert!(!verdict(
            format!("* 1 FETCH (BODY[] {{1}}\r\n{deep})\r\n").as_bytes()
        ));
        assert!(verdict("* OK l'a\"b (\r\n".repeat(500).as_bytes()));
    }

    #[test]
    fn refusals_are_seen_but_never_inside_a_message() {
        let last = |data: &[u8]| {
            let mut whole = Scan::default();
            whole.accept(data);
            let mut s = Scan::default();
            data.chunks(1).for_each(|c| {
                s.accept(c);
            });
            assert_eq!(whole.done, s.done);
            whole.done
        };
        let refused = |why: &str| Some(Some(why.to_string()));
        assert_eq!(last(b"* 1 EXISTS\r\na1 OK fait\r\n"), Some(None));
        assert_eq!(last(b"a1 NO [NOPERM] non\r\n"), refused("[NOPERM] non"));
        assert_eq!(last(b"a1 bad\r\n"), refused("sans explication"));
        assert_eq!(last(b"a1 NO [EXPUNGEISSUED] x\r\n"), Some(None));
        assert_eq!(last(b"a1 NO x\r\na2 OK x\r\n"), Some(None));
        // Texte choisi par l'expéditeur d'un mail, ou réponse sans rapport.
        assert_eq!(last(b"* 1 FETCH (BODY[] {9}\r\na1 NO x\r\n)\r\n"), None);
        assert_eq!(last(b"* NO disque presque plein\r\n+ NO x\r\n"), None);
    }

    #[test]
    fn oversized_blocks_are_refused() {
        assert!(!verdict(b"* 1 FETCH (BODY[] {99999999999999999999999}\r\n"));
        assert!(verdict(b"* 1 FETCH (BODY[] {3}\r\nabc)\r\n"));
    }
}
