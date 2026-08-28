use super::shapes::SvgFragment;
use crate::pipeline::keynote_native::schema;

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn style_attrs(style: Option<&schema::tswp::CharacterStylePropertiesArchive>) -> String {
    let Some(style) = style else { return String::new() };
    let mut attrs = String::new();
    if let Some(font) = &style.font_name {
        attrs.push_str(&format!(r#" font-family="{}""#, escape_xml(font)));
    }
    if let Some(size) = style.font_size {
        attrs.push_str(&format!(r#" font-size="{size}""#));
    }
    if style.bold == Some(true) {
        attrs.push_str(r#" font-weight="bold""#);
    }
    if style.italic == Some(true) {
        attrs.push_str(r#" font-style="italic""#);
    }
    if let Some(color) = &style.font_color {
        let r = (color.r.unwrap_or(0.0) * 255.0).round() as u8;
        let g = (color.g.unwrap_or(0.0) * 255.0).round() as u8;
        let b = (color.b.unwrap_or(0.0) * 255.0).round() as u8;
        attrs.push_str(&format!(r#" fill="rgb({r},{g},{b})""#));
    }
    attrs
}

#[allow(dead_code)]
pub fn render_text(
    text: &str,
    char_style: Option<&schema::tswp::CharacterStylePropertiesArchive>,
    x: f32,
    y: f32,
    _width: f32,
) -> SvgFragment {
    let attrs = style_attrs(char_style);
    SvgFragment(format!(r#"<text x="{x}" y="{y}"{attrs}>{}</text>"#, escape_xml(text)))
}

#[allow(dead_code)]
pub struct StyledRun<'a> {
    pub text: &'a str,
    pub style_ref: Option<u64>,
}

/// Разрезает `text` по границам, заданным `table.entries`, возвращая один
/// `StyledRun` на каждый непрерывный кусок с одним стилем.
///
/// `entry.character_index` в iWork-форматах считается по UTF-16 code units
/// (Cocoa-конвенция), не по байтам Rust `&str` и не по `char`-ам — строим
/// таблицу "UTF-16 offset -> байтовый offset" один раз и режем по ней, иначе
/// многобайтовые (не-ASCII) символы дадут неверную границу или панику на
/// не-char-boundary индексе.
#[allow(dead_code)]
pub fn split_into_runs<'a>(text: &'a str, table: &schema::tswp::ObjectAttributeTable) -> Vec<StyledRun<'a>> {
    if table.entries.is_empty() {
        return vec![StyledRun { text, style_ref: None }];
    }

    let mut utf16_to_byte = Vec::with_capacity(text.len() + 1);
    let mut byte_offset = 0;
    for ch in text.chars() {
        for _ in 0..ch.len_utf16() {
            utf16_to_byte.push(byte_offset);
        }
        byte_offset += ch.len_utf8();
    }
    utf16_to_byte.push(byte_offset); // конец строки

    let mut runs = Vec::with_capacity(table.entries.len());
    for (i, entry) in table.entries.iter().enumerate() {
        let start_utf16 = entry.character_index as usize;
        let start_byte = *utf16_to_byte.get(start_utf16).unwrap_or(&byte_offset);
        let end_byte = table
            .entries
            .get(i + 1)
            .map(|next| *utf16_to_byte.get(next.character_index as usize).unwrap_or(&byte_offset))
            .unwrap_or(byte_offset);
        if start_byte >= end_byte {
            continue;
        }
        runs.push(StyledRun {
            text: &text[start_byte..end_byte],
            style_ref: entry.object.as_ref().map(|r| r.identifier),
        });
    }
    runs
}

/// Рендерит все run'ы одного текстового блока как последовательность
/// `<tspan>` внутри одного `<text>`, каждый со своим стилем — так несколько
/// разноформатированных run'ов остаются одной строкой текста, а не
/// независимо позиционированными элементами.
#[allow(dead_code)]
pub fn render_text_runs(
    runs: &[StyledRun],
    resolve_style: impl Fn(u64) -> Option<schema::tswp::CharacterStylePropertiesArchive>,
    x: f32,
    y: f32,
) -> SvgFragment {
    let mut body = String::new();
    for run in runs {
        let style = run.style_ref.and_then(&resolve_style);
        let attrs = style_attrs(style.as_ref());
        body.push_str(&format!("<tspan{attrs}>{}</tspan>", escape_xml(run.text)));
    }
    SvgFragment(format!(r#"<text x="{x}" y="{y}">{body}</text>"#))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_text_emits_a_text_element_with_the_given_content_and_position() {
        let fragment = render_text("Заголовок", None, 10.0, 20.0, 200.0);

        assert!(fragment.0.contains(">Заголовок<"));
        assert!(fragment.0.contains(r#"x="10""#));
        assert!(fragment.0.contains(r#"y="20""#));
    }

    #[test]
    fn render_text_applies_font_family_size_and_weight_from_character_style() {
        let mut style = schema::tswp::CharacterStylePropertiesArchive::default();
        style.font_name = Some("Helvetica".to_string());
        style.font_size = Some(24.0);
        style.bold = Some(true);

        let fragment = render_text("Текст", Some(&style), 0.0, 0.0, 100.0);

        assert!(fragment.0.contains(r#"font-family="Helvetica""#));
        assert!(fragment.0.contains(r#"font-size="24""#));
        assert!(fragment.0.contains(r#"font-weight="bold""#));
    }

    #[test]
    fn render_text_escapes_xml_special_characters_in_the_content() {
        let fragment = render_text("A & B < C", None, 0.0, 0.0, 100.0);

        assert!(fragment.0.contains("A &amp; B &lt; C"));
    }
}

#[cfg(test)]
mod split_tests {
    use super::*;

    fn table(entries: &[(u32, u64)]) -> schema::tswp::ObjectAttributeTable {
        schema::tswp::ObjectAttributeTable {
            entries: entries
                .iter()
                .map(|(idx, style_id)| schema::tswp::object_attribute_table::ObjectAttribute {
                    character_index: *idx,
                    object: Some(schema::tsp::Reference { identifier: *style_id, ..Default::default() }),
                })
                .collect(),
        }
    }

    #[test]
    fn split_into_runs_cuts_the_string_at_each_entrys_character_index() {
        // "обычный ЖИРНЫЙ хвост" — стиль 1 с индекса 0, стиль 2 с индекса 8, до конца строки
        let text = "обычный ЖИРНЫЙ хвост";
        let runs = split_into_runs(text, &table(&[(0, 1), (8, 2)]));

        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].text, "обычный ");
        assert_eq!(runs[0].style_ref, Some(1));
        assert_eq!(runs[1].text, "ЖИРНЫЙ хвост");
        assert_eq!(runs[1].style_ref, Some(2));
    }

    #[test]
    fn split_into_runs_returns_the_whole_string_as_one_run_when_the_table_is_empty() {
        let runs = split_into_runs("простой текст", &table(&[]));

        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "простой текст");
        assert_eq!(runs[0].style_ref, None);
    }

    #[test]
    fn split_into_runs_cuts_cleanly_right_after_an_astral_plane_character() {
        // "😀" is 1 Rust char, 4 UTF-8 bytes, but 2 UTF-16 code units — the
        // boundary at UTF-16 offset 5 falls right after it ("Hi " = 3 units + emoji = 2).
        let text = "Hi 😀 there";
        let runs = split_into_runs(text, &table(&[(0, 1), (5, 2)]));

        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].text, "Hi 😀");
        assert_eq!(runs[1].text, " there");
    }

    #[test]
    fn split_into_runs_snaps_a_boundary_inside_a_surrogate_pair_to_the_preceding_char() {
        // UTF-16 offset 4 lands on the low surrogate of "😀" (which spans
        // offsets 3..5) — must not panic and must snap to the char boundary
        // at offset 3, not slice mid-character.
        let text = "Hi 😀 there";
        let runs = split_into_runs(text, &table(&[(0, 1), (4, 2)]));

        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].text, "Hi ");
        assert_eq!(runs[1].text, "😀 there");
    }
}

#[cfg(test)]
mod runs_tests {
    use super::*;

    #[test]
    fn render_text_runs_emits_one_tspan_per_run_with_its_own_style_inside_one_text_element() {
        let runs = vec![
            StyledRun { text: "обычный ", style_ref: Some(1) },
            StyledRun { text: "жирный", style_ref: Some(2) },
        ];
        let resolve = |id: u64| {
            let mut style = schema::tswp::CharacterStylePropertiesArchive::default();
            if id == 2 {
                style.bold = Some(true);
            }
            Some(style)
        };

        let fragment = render_text_runs(&runs, resolve, 10.0, 20.0);

        assert!(fragment.0.starts_with(r#"<text x="10" y="20">"#));
        assert!(fragment.0.contains("<tspan>обычный </tspan>"));
        assert!(fragment.0.contains(r#"<tspan font-weight="bold">жирный</tspan>"#));
        assert!(fragment.0.ends_with("</text>"));
    }
}
