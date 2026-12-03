//! HTML decks: a single-file Slidev export, shown live in the app's WebViews.
//! Here we only read what the app state needs up front — how many slides
//! there are, their titles and the speaker notes.
//! Spec: docs/superpowers/specs/2026-12-03-html-decks-design.md

use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::deck::{Slide, SlideContent};

use super::PipelineError;

/// Tells one opened HTML deck from the next, so a window that already holds
/// a previous deck's page reloads instead of navigating inside it.
static NEXT_DECK_ID: AtomicU32 = AtomicU32::new(1);

pub fn render_html(path: &Path) -> Result<(Vec<Slide>, String), PipelineError> {
    let html = std::fs::read_to_string(path)?;
    let slides = slidev_slides(&html)?;
    Ok((slides, html))
}

fn slidev_slides(html: &str) -> Result<Vec<Slide>, PipelineError> {
    let not_slidev = || PipelineError::UnsupportedHtml("only Slidev HTML exports are supported".into());
    if !html.contains("<meta property=\"slidev:version\"") {
        return Err(not_slidev());
    }
    let deck = NEXT_DECK_ID.fetch_add(1, Ordering::Relaxed);

    // Slidev's bundle holds one `slide:{content:`…`,…,no:N}` object per
    // page; if that shape ever changes, opening fails loudly below.
    let mut slides: Vec<(u32, Slide)> = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find("slide:{content:`") {
        let object = &rest[at + "slide:".len()..];
        let len = object_len(object).ok_or_else(not_slidev)?;
        let object = &object[..len];
        rest = &rest[at + len..];

        let Some(page) = object
            .rsplit_once("no:")
            .and_then(|(_, no)| no.trim_end_matches('}').parse::<u32>().ok())
        else {
            continue;
        };
        let title = field(object, "title").unwrap_or_else(|| format!("Слайд {page}"));
        let notes = field(object, "noteHTML").map(|html| notes_text(&html)).filter(|n| !n.is_empty());
        slides.push((
            page,
            Slide {
                content: SlideContent::Web { deck, page, title, clicks: 0 },
                notes,
                is_probably_notes_export: false,
                overlays: Vec::new(),
            },
        ));
    }
    if slides.is_empty() {
        return Err(not_slidev());
    }
    slides.sort_by_key(|(page, _)| *page);
    slides.dedup_by_key(|(page, _)| *page);
    Ok(slides.into_iter().map(|(_, slide)| slide).collect())
}

/// Length of the `{…}` object at the start of `text`, skipping over string
/// and template literals so braces inside them do not count.
fn object_len(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            quote @ (b'`' | b'"' | b'\'') => i = literal_end(bytes, i, quote)?,
            _ => {}
        }
        i += 1;
    }
    None
}

/// Index of the quote closing the literal opened at `start`.
fn literal_end(bytes: &[u8], start: usize, quote: u8) -> Option<usize> {
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b if b == quote => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// The template-literal value of a top-level `key:` of the object, unescaped.
fn field(object: &str, key: &str) -> Option<String> {
    let bytes = object.as_bytes();
    let pattern = format!("{key}:`");
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            quote @ (b'`' | b'"' | b'\'') => i = literal_end(bytes, i, quote)?,
            _ => {}
        }
        // a key starts right after the object's own `{` or one of its commas
        if depth == 1 && matches!(bytes[i], b'{' | b',') && object[i + 1..].starts_with(&pattern) {
            let open = i + pattern.len();
            let close = literal_end(bytes, open, b'`')?;
            return Some(unescape_template(&object[open + 1..close]));
        }
        i += 1;
    }
    None
}

fn unescape_template(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// Speaker notes as plain text: one line per paragraph, tags dropped,
/// entities decoded.
fn notes_text(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        text.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('>') else {
            rest = &rest[open..];
            break;
        };
        let tag = rest[open + 1..open + close].to_ascii_lowercase();
        if tag == "/p" || tag.starts_with("br") || tag == "/li" {
            text.push('\n');
        }
        rest = &rest[open + close + 1..];
    }
    text.push_str(rest);
    decode_entities(&text)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let decoded = after.find(';').filter(|&end| end <= 8).and_then(|end| {
            let name = &after[..end];
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => name
                    .strip_prefix("#x")
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .or_else(|| name.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                    .and_then(char::from_u32),
            };
            c.map(|c| (c, end))
        });
        match decoded {
            Some((c, end)) => {
                out.push(c);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(slides: &str) -> String {
        format!("<html><head><meta property=\"slidev:version\" content=\"53.1.0\"><script>var a={slides}</script></head></html>")
    }

    fn web(slide: &Slide) -> (u32, &str) {
        match &slide.content {
            SlideContent::Web { page, title, .. } => (*page, title),
            _ => panic!("an HTML deck slide must be Web content"),
        }
    }

    #[test]
    fn reads_slides_titles_and_notes_in_page_order() {
        let html = bundle(concat!(
            "x=Ft({slide:{content:``,frontmatterRaw:`title: not this\n`,note:``,title:`Второй {слайд}`,index:1,",
            "noteHTML:`<p>00:42–01:10 · Вступление</p>\n<p><span class=\"slidev-note-click-mark\" data-clicks=\"1\"></span> A &amp; B \\` tick</p>\n`,",
            "images:[],frontmatter:Qc,id:1,no:2},__clicksContext:null}),",
            "y=Ft({slide:{content:``,title:`Первый`,index:0,frontmatter:Q,id:0,no:1},__clicksContext:null})",
        ));

        let slides = slidev_slides(&html).unwrap();

        assert_eq!(slides.iter().map(web).collect::<Vec<_>>(), [(1, "Первый"), (2, "Второй {слайд}")]);
        assert_eq!(slides[0].notes, None);
        assert_eq!(slides[1].notes.as_deref(), Some("00:42–01:10 · Вступление\nA & B ` tick"));
    }

    #[test]
    fn a_slide_without_a_title_is_named_by_its_number() {
        let html = bundle("slide:{content:``,index:0,id:0,no:1}");

        assert_eq!(web(&slidev_slides(&html).unwrap()[0]), (1, "Слайд 1"));
    }

    #[test]
    fn html_that_is_not_a_slidev_export_is_refused() {
        for html in ["<html><body>hi</body></html>", &bundle("nothing here")] {
            assert!(matches!(slidev_slides(html), Err(PipelineError::UnsupportedHtml(_))));
        }
    }
}
