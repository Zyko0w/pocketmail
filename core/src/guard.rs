//! Filtre placé devant l'analyseur IMAP, qui descend dans les parenthèses sans aucune limite.
//!
//! La structure d'un message (`BODYSTRUCTURE`) reflète l'imbrication choisie par l'expéditeur : un
//! mail assez profond épuiserait la pile et fermerait l'application. Une réponse anormale coupe
//! donc la connexion, et seule cette demande échoue.

use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::tls::BoxStream;

/// Un vrai message dépasse rarement dix niveaux.
const MAX_DEPTH: u32 = 60;
/// Aucun fournisseur n'accepte des messages aussi gros.
const MAX_LITERAL: u64 = 300 << 20;

#[derive(Debug, Default)]
struct Scan {
    depth: u32,
    quoted: bool,
    escaped: bool,
    /// Longueur en cours de lecture entre accolades, puis octets de ce bloc restant à sauter.
    size: Option<u64>,
    skip: u64,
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
                    None => self.depth = 0,
                }
                (self.quoted, self.escaped) = (false, false);
                continue;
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
}

impl Guard {
    pub fn new(inner: BoxStream) -> Self {
        Self {
            inner,
            scan: Scan::default(),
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
        if self.scan.accept(&buf.filled()[before..]) {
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
    fn oversized_blocks_are_refused() {
        assert!(!verdict(b"* 1 FETCH (BODY[] {99999999999999999999999}\r\n"));
        assert!(verdict(b"* 1 FETCH (BODY[] {3}\r\nabc)\r\n"));
    }
}
