//! Conversion BER → DER. OpenSSL et Thunderbird produisent des messages CMS « au fil de l'eau »,
//! de longueur indéfinie et en morceaux, que les décodeurs stricts refusent.

const DEPTH: usize = 40;

fn header(d: &[u8]) -> Option<(usize, u8, Option<usize>)> {
    let tag = *d.first()?;
    // Numéros d'étiquette longs : inexistants dans CMS.
    if tag & 0x1f == 0x1f {
        return None;
    }
    let first = *d.get(1)?;
    match first {
        0x80 => Some((2, tag, None)),
        n if n < 0x80 => Some((2, tag, Some(n.into()))),
        n => {
            let count = usize::from(n & 0x7f);
            if count > 4 {
                return None;
            }
            let len = d
                .get(2..2 + count)?
                .iter()
                .fold(0usize, |a, b| a << 8 | usize::from(*b));
            Some((2 + count, tag, Some(len)))
        }
    }
}

fn put(out: &mut Vec<u8>, tag: u8, body: &[u8]) {
    out.push(tag);
    let n = body.len();
    if n < 0x80 {
        out.push(n as u8);
    } else {
        let b = n.to_be_bytes();
        let skip = b.iter().take_while(|x| **x == 0).count();
        out.push(0x80 | (b.len() - skip) as u8);
        out.extend_from_slice(&b[skip..]);
    }
    out.extend_from_slice(body);
}

/// Convertit un élément ; renvoie aussi le nombre d'octets lus.
fn element(d: &[u8], depth: usize, implicit: bool) -> Option<(Vec<u8>, usize)> {
    if depth > DEPTH {
        return None;
    }
    let (start, tag, len) = header(d)?;
    let mut out = vec![];
    if tag & 0x20 == 0 {
        let end = start.checked_add(len?)?;
        put(&mut out, tag, d.get(start..end)?);
        return Some((out, end));
    }
    let (mut body, mut at) = (vec![], start);
    let stop = match len {
        Some(l) => Some(start.checked_add(l).filter(|e| *e <= d.len())?),
        None => None,
    };
    // Une chaîne d'octets en morceaux redevient une seule chaîne. Le contenu chiffré porte
    // l'étiquette implicite [0] : même traitement si tous ses morceaux sont des chaînes.
    let mut pieces: Option<Vec<u8>> = (tag == 0x24 || tag == 0xa0).then(Vec::new);
    loop {
        if stop == Some(at) {
            break;
        }
        if stop.is_none() && d.get(at..at + 2)? == [0, 0] {
            at += 2;
            break;
        }
        let limit = stop.unwrap_or(d.len());
        let (child, used) = element(d.get(at..limit)?, depth + 1, implicit)?;
        match (&mut pieces, child.first()) {
            (Some(p), Some(0x04)) => {
                let (h, _, _) = header(&child)?;
                p.extend_from_slice(&child[h..]);
            }
            _ => pieces = None,
        }
        body.extend(child);
        at += used;
    }
    match pieces {
        Some(p) if tag == 0x24 => put(&mut out, 0x04, &p),
        // Au même endroit, un message signé porte `[0] EXPLICIT` : à ne pas confondre.
        Some(p) if tag == 0xa0 && implicit && depth == ENCRYPTED => put(&mut out, 0x80, &p),
        _ => put(&mut out, tag, &body),
    }
    Some((out, at))
}

/// Profondeur du contenu chiffré : ContentInfo › [0] › EnvelopedData › EncryptedContentInfo › [0].
const ENCRYPTED: usize = 4;

/// `enveloped` : le message est chiffré, et non signé.
pub fn to_der(d: &[u8], enveloped: bool) -> Option<Vec<u8>> {
    element(d, 0, enveloped).map(|(out, _)| out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_are_joined() {
        // SEQUENCE indéfinie { OCTET STRING indéfinie { "ab", "c" } }
        let ber = [
            0x30, 0x80, 0x24, 0x80, 4, 2, b'a', b'b', 4, 1, b'c', 0, 0, 0, 0,
        ];
        assert_eq!(
            to_der(&ber, false).as_deref(),
            Some(&[0x30, 5, 4, 3, b'a', b'b', b'c'][..])
        );
    }

    #[test]
    fn hostile_input_never_panics() {
        assert!(to_der(&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff], true).is_none());
        assert!(to_der(&[0x30, 0x80].repeat(5_000), true).is_none());
        for n in 0..64u8 {
            let junk: Vec<u8> = (0..n).map(|i| i.wrapping_mul(37).wrapping_add(n)).collect();
            let _ = to_der(&junk, true);
        }
    }
}
