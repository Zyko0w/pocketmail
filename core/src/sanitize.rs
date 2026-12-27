//! Assainissement du HTML des mails, première des trois barrières : balises filtrées ici, puis
//! iframe `sandbox` sans script, puis CSP interdisant tout chargement réseau non demandé.

use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use ammonia::Builder;

pub struct Clean {
    pub html: String,
    pub blocked: usize,
}

fn is_remote(url: &str) -> bool {
    let u = url.trim_start().to_ascii_lowercase();
    u.starts_with("http:") || u.starts_with("https:") || u.starts_with("//")
}

/// Images matricielles seulement : un SVG peut contenir du contenu actif.
fn is_safe_data(url: &str) -> bool {
    let u = url.trim_start().to_ascii_lowercase();
    ["png", "jpeg", "jpg", "gif", "webp", "bmp"]
        .iter()
        .any(|t| u.starts_with(&format!("data:image/{t};base64,")))
}

fn base<'a>() -> Builder<'a> {
    let mut b = Builder::default();
    b.add_tags(["center", "font", "u", "big", "tt"])
        .add_generic_attributes([
            "style",
            "align",
            "valign",
            "bgcolor",
            "width",
            "height",
            "border",
            "cellpadding",
            "cellspacing",
            "color",
            "face",
            "size",
            "dir",
        ])
        .add_tag_attributes("img", ["src", "alt"])
        .url_schemes(["http", "https", "mailto", "tel", "cid", "data"].into())
        .link_rel(Some("noopener noreferrer"));
    b
}

/// L'analyseur HTML met un temps quadratique sur les longues suites de `&` : quelques Mo figeraient
/// l'application pendant des minutes. Aucun vrai mail n'approche cette limite ; l'excédent part.
const MAX_ENTITIES: usize = 100_000;

fn tame(html: &str) -> Cow<'_, str> {
    if html.bytes().filter(|b| *b == b'&').count() <= MAX_ENTITIES {
        return html.into();
    }
    let mut left = MAX_ENTITIES;
    let keep = |c: &char| {
        *c != '&' || {
            let ok = left > 0;
            left = left.saturating_sub(1);
            ok
        }
    };
    Cow::Owned(html.chars().filter(keep).collect())
}

/// Pour la lecture, dans l'iframe isolée.
pub fn for_reading(html: &str, cids: HashMap<String, String>, allow_remote: bool) -> Clean {
    let blocked = Arc::new(AtomicUsize::new(0));
    let count = blocked.clone();
    let mut b = base();
    b.add_tags(["style"])
        .rm_clean_content_tags(["style"])
        .add_generic_attributes(["class", "id", "background"])
        .attribute_filter(move |el, attr, value| match (el, attr) {
            (_, "src" | "background") => {
                if let Some(cid) = value.trim().strip_prefix("cid:") {
                    return cids.get(cid).map(|v| Cow::Owned(v.clone()));
                }
                if is_safe_data(value) {
                    return Some(value.into());
                }
                if !is_remote(value) {
                    return None;
                }
                if allow_remote {
                    // Jamais de requête en clair, même pour une image autorisée.
                    let v = value.trim();
                    return Some(match v.get(..5) {
                        Some(p) if p.eq_ignore_ascii_case("http:") => {
                            format!("https:{}", &v[5..]).into()
                        }
                        _ => Cow::Owned(v.to_string()),
                    });
                }
                count.fetch_add(1, Ordering::Relaxed);
                None
            }
            (_, "href") if value.trim_start().to_ascii_lowercase().starts_with("data:") => None,
            _ => Some(value.into()),
        });
    let html = b.clean(&tame(html)).to_string();
    let mut blocked = blocked.load(Ordering::Relaxed);
    if !allow_remote {
        // Images de fond CSS : bloquées par la CSP, comptées ici pour prévenir l'utilisateur.
        let low = html.to_ascii_lowercase();
        blocked += ["url(http", "url('http", "url(\"http", "url(&quot;http"]
            .iter()
            .map(|p| low.matches(p).count())
            .sum::<usize>();
    }
    Clean { html, blocked }
}

/// Pour la citation et l'envoi. Ce HTML s'insère dans l'éditeur, donc dans la page de
/// l'application : pas de feuille de style, et seulement des propriétés de mise en forme.
pub fn for_compose(html: &str) -> String {
    let mut b = base();
    b.filter_style_properties(
        [
            "color",
            "background-color",
            "font-weight",
            "font-style",
            "font-size",
            "font-family",
            "text-decoration",
            "text-align",
            "line-height",
            "padding",
            "padding-left",
            "border",
            "border-left",
            "border-collapse",
            "width",
            "max-width",
            "margin",
            "margin-left",
        ]
        .into(),
    )
    .attribute_filter(|el, attr, value| match (el, attr) {
        (_, "src") => is_safe_data(value).then(|| value.into()),
        (_, "href") if value.trim_start().to_ascii_lowercase().starts_with("data:") => None,
        _ => Some(value.into()),
    });
    b.clean(&tame(html)).to_string()
}

/// Version texte approximative d'un HTML, pour les mails sans partie texte et pour l'IA.
pub fn to_text(html: &str) -> String {
    let text = mail_parser::decoders::html::html_to_text(html);
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for line in text.lines().map(str::trim) {
        blank = if line.is_empty() { blank + 1 } else { 0 };
        if blank < 2 {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(html: &str, remote: bool) -> Clean {
        for_reading(html, HashMap::new(), remote)
    }

    #[test]
    fn active_content_is_removed() {
        let c = read(
            r#"<script>x()</script><img src=x onerror=x()><a href="javascript:x()">a</a><iframe src="https://e"></iframe><form action="https://e"><input></form><svg onload=x()></svg><meta http-equiv=refresh content="0;url=https://e">"#,
            true,
        );
        for bad in [
            "script", "onerror", "onload", "iframe", "<form", "<input", "<meta", "svg",
        ] {
            assert!(!c.html.contains(bad), "{bad} dans {}", c.html);
        }
    }

    #[test]
    fn remote_images_are_blocked_and_counted() {
        let c = read(
            r#"<img src="https://t.co/p.gif"><td background="//x/y"><div style="background:url(https://z)">"#,
            false,
        );
        assert!(!c.html.contains("t.co"));
        assert!(c.blocked >= 2);
    }

    #[test]
    fn remote_images_load_when_allowed() {
        assert!(
            read(r#"<img src="https://t.co/p.gif">"#, true)
                .html
                .contains("t.co")
        );
    }

    #[test]
    fn inline_image_is_embedded() {
        let c = for_reading(
            r#"<img src="cid:logo@x">"#,
            [(
                "logo@x".to_string(),
                "data:image/png;base64,AA==".to_string(),
            )]
            .into(),
            false,
        );
        assert!(c.html.contains("data:image/png"));
        assert_eq!(c.blocked, 0);
    }

    #[test]
    fn svg_data_uri_is_refused() {
        assert!(
            !read(r#"<img src="data:image/svg+xml;base64,AA==">"#, true)
                .html
                .contains("svg")
        );
    }

    #[test]
    fn quoted_html_cannot_overlay_the_app() {
        let h = for_compose(
            r#"<style>*{display:none}</style><p class=app style="position:fixed;color:red">a</p>"#,
        );
        assert!(!h.contains("position") && !h.contains("display") && !h.contains("class"));
        assert!(h.contains("color"));
    }
}
