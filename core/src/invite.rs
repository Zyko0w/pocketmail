//! Invitations d'agenda reçues par mail (iCalendar, RFC 5545) : de quoi les afficher et les
//! ajouter à un agenda. Seul le premier événement est lu.

use serde::{Deserialize, Serialize};

/// Date telle qu'écrite dans l'invitation. L'interface la convertit : elle connaît les fuseaux.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct When {
    /// `2026-12-28T10:00:00`, ou `2026-12-28` pour une journée entière.
    pub local: String,
    /// Nom IANA (`Europe/Paris`, `UTC`) ; absent, l'heure est celle du lecteur.
    pub zone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Invite {
    pub title: String,
    pub start: When,
    pub end: Option<When>,
    pub place: String,
    pub organizer: String,
    pub cancelled: bool,
    pub repeats: bool,
    /// Pièce jointe `.ics` d'origine.
    pub part: String,
}

/// Noms de fuseaux de Windows, employés par Outlook et Exchange.
const WINDOWS: &[(&str, &str)] = &[
    ("Romance Standard Time", "Europe/Paris"),
    ("W. Europe Standard Time", "Europe/Berlin"),
    ("Central Europe Standard Time", "Europe/Budapest"),
    ("Central European Standard Time", "Europe/Warsaw"),
    ("GMT Standard Time", "Europe/London"),
    ("Greenwich Standard Time", "Atlantic/Reykjavik"),
    ("E. Europe Standard Time", "Europe/Chisinau"),
    ("FLE Standard Time", "Europe/Kiev"),
    ("GTB Standard Time", "Europe/Bucharest"),
    ("Turkey Standard Time", "Europe/Istanbul"),
    ("Morocco Standard Time", "Africa/Casablanca"),
    ("W. Central Africa Standard Time", "Africa/Lagos"),
    ("Eastern Standard Time", "America/New_York"),
    ("Central Standard Time", "America/Chicago"),
    ("Mountain Standard Time", "America/Denver"),
    ("Pacific Standard Time", "America/Los_Angeles"),
    ("India Standard Time", "Asia/Kolkata"),
    ("China Standard Time", "Asia/Shanghai"),
    ("Tokyo Standard Time", "Asia/Tokyo"),
    ("UTC", "UTC"),
];

struct Line<'a> {
    name: String,
    params: &'a str,
    value: &'a str,
}

/// `NOM;PARAM="a:b":valeur` ; les deux-points entre guillemets ne séparent rien.
fn split(line: &str) -> Option<Line<'_>> {
    let mut quoted = false;
    let colon = line.find(|c| {
        quoted ^= c == '"';
        c == ':' && !quoted
    })?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let (name, params) = head.split_once(';').unwrap_or((head, ""));
    Some(Line {
        name: name.to_ascii_uppercase(),
        params,
        value,
    })
}

fn param<'a>(params: &'a str, name: &str) -> Option<&'a str> {
    params.split(';').find_map(|p| {
        let (k, v) = p.split_once('=')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim_matches('"'))
    })
}

fn text(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n' | 'N') => out.push(' '),
                Some(c) => out.push(c),
                None => {}
            },
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.trim().chars().take(300).collect()
}

fn zone(id: &str) -> Option<String> {
    if let Some((_, iana)) = WINDOWS.iter().find(|(w, _)| w.eq_ignore_ascii_case(id)) {
        return Some((*iana).into());
    }
    // Certains logiciels préfixent : `/freeassociation.sourceforge.net/Europe/Paris`.
    let parts: Vec<&str> = id.split('/').filter(|p| !p.is_empty()).collect();
    let tail = parts.get(parts.len().checked_sub(2)?..)?.join("/");
    tail.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/_-+".contains(c))
        .then_some(tail)
}

fn when(l: &Line<'_>) -> Option<When> {
    let v = l.value.trim();
    let digits =
        |r: std::ops::Range<usize>| v.get(r).filter(|s| s.bytes().all(|b| b.is_ascii_digit()));
    let day = format!("{}-{}-{}", digits(0..4)?, digits(4..6)?, digits(6..8)?);
    if v.len() == 8 {
        return Some(When {
            local: day,
            zone: None,
        });
    }
    (v.as_bytes().get(8) == Some(&b'T')).then_some(())?;
    let local = format!(
        "{day}T{}:{}:{}",
        digits(9..11)?,
        digits(11..13)?,
        digits(13..15)?
    );
    let zone = if v.ends_with('Z') {
        Some("UTC".into())
    } else {
        param(l.params, "TZID").and_then(zone)
    };
    Some(When { local, zone })
}

pub fn parse(ics: &str, part: &str) -> Option<Invite> {
    // Lignes repliées : la suite commence par une espace ou une tabulation.
    let flat = ics
        .replace("\r\n", "\n")
        .replace("\n ", "")
        .replace("\n\t", "");
    let mut out = Invite {
        title: String::new(),
        start: When {
            local: String::new(),
            zone: None,
        },
        end: None,
        place: String::new(),
        organizer: String::new(),
        cancelled: false,
        repeats: false,
        part: part.into(),
    };
    let mut inside: Vec<String> = vec![];
    for l in flat.lines().filter_map(split) {
        match l.name.as_str() {
            "BEGIN" => {
                inside.push(l.value.trim().to_ascii_uppercase());
                continue;
            }
            "END" => {
                if inside.pop().as_deref() == Some("VEVENT") {
                    break;
                }
                continue;
            }
            "METHOD" if inside.len() == 1 => {
                out.cancelled |= l.value.trim().eq_ignore_ascii_case("CANCEL");
            }
            _ => {}
        }
        // Une alarme imbriquée a aussi une description et une durée.
        if inside.last().is_none_or(|b| b != "VEVENT") {
            continue;
        }
        match l.name.as_str() {
            "SUMMARY" => out.title = text(l.value),
            "LOCATION" => out.place = text(l.value),
            "DTSTART" => out.start = when(&l)?,
            "DTEND" => out.end = when(&l),
            "RRULE" => out.repeats = true,
            "STATUS" => out.cancelled |= l.value.trim().eq_ignore_ascii_case("CANCELLED"),
            "ORGANIZER" => {
                let mail = l.value.trim();
                let mail = mail
                    .get(..7)
                    .filter(|p| p.eq_ignore_ascii_case("mailto:"))
                    .map_or(mail, |_| &mail[7..]);
                out.organizer = text(param(l.params, "CN").unwrap_or(mail));
            }
            _ => {}
        }
    }
    (!out.start.local.is_empty()).then_some(out)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests")]
mod tests {
    use super::*;

    #[test]
    fn outlook_invitation() {
        let ics = "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VTIMEZONE\r\nTZID:Romance Standard Time\r\nBEGIN:STANDARD\r\nDTSTART:16010101T030000\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nORGANIZER;CN=\"Caron: Inès\":MAILTO:ines@studio-nord.fr\r\nSUMMARY;LANGUAGE=fr-FR:Point maquettes\\, version\r\n  B\r\nDTSTART;TZID=\"Romance Standard Time\":20261228T100000\r\nDTEND;TZID=Romance Standard Time:20261228T110000\r\nLOCATION:Salle 2\\nÉtage 3\r\nRRULE:FREQ=WEEKLY\r\nBEGIN:VALARM\r\nSUMMARY:Rappel\r\nDTSTART:20200101T000000Z\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR";
        let i = parse(ics, "p3").unwrap();
        assert_eq!(i.title, "Point maquettes, version B");
        assert_eq!(i.start.local, "2026-12-28T10:00:00");
        assert_eq!(i.start.zone.as_deref(), Some("Europe/Paris"));
        assert_eq!(i.end.unwrap().local, "2026-12-28T11:00:00");
        assert_eq!(i.place, "Salle 2 Étage 3");
        assert_eq!(i.organizer, "Caron: Inès");
        assert!(i.repeats && !i.cancelled);
    }

    #[test]
    fn whole_day_cancelled_and_prefixed_zone() {
        let i = parse("BEGIN:VCALENDAR\nMETHOD:CANCEL\nBEGIN:VEVENT\nDTSTART;VALUE=DATE:20270101\nORGANIZER:mailto:a@b.fr\nEND:VEVENT\nEND:VCALENDAR", "p1").unwrap();
        assert_eq!((i.start.local.as_str(), i.start.zone), ("2027-01-01", None));
        assert!(i.cancelled);
        assert_eq!(i.organizer, "a@b.fr");
        assert_eq!(
            zone("/x.org/2024/Europe/Paris").as_deref(),
            Some("Europe/Paris")
        );
        assert_eq!(zone("Etc/<script>"), None);
    }

    #[test]
    fn garbage_is_ignored() {
        for bad in [
            "",
            "BEGIN:VEVENT",
            "BEGIN:VEVENT\nDTSTART:hier\nEND:VEVENT",
            "BEGIN:VEVENT\nDTSTART:2026é228T1\nEND:VEVENT",
            "::;;\"",
            "BEGIN:VEVENT\nDTSTART:20261228Té",
        ] {
            assert_eq!(parse(bad, "p"), None, "{bad}");
        }
    }
}
