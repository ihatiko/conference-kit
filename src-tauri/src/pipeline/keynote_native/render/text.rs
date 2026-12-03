use super::shapes::SvgFragment;
use crate::pipeline::keynote_native::schema;

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn style_attrs(style: Option<&schema::tswp::CharacterStylePropertiesArchive>) -> String {
    let Some(style) = style else { return String::new() };
    let mut attrs = String::new();
    if let Some(font) = &style.font_name {
        // Keynote stores PostScript names; `rasterize` resolves those, and
        // sans-serif keeps a missing font from falling back to a serif.
        attrs.push_str(&format!(r#" font-family="'{}', sans-serif""#, escape_xml(font)));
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

/// resvg's own default when a `<text>` names no size.
const DEFAULT_FONT_SIZE: f32 = 12.0;
/// Typical line spacing for presentation fonts: line height as a multiple of
/// the font size, and the baseline's drop from the line top.
const LINE_HEIGHT: f32 = 1.2;
const ASCENT: f32 = 0.9;

pub struct StyledRun<'a> {
    pub text: &'a str,
    pub para_ref: Option<u64>,
    pub char_ref: Option<u64>,
}

/// Разрезает `text` везде, где начинается новая запись в таблице стилей
/// абзацев или символов, и для каждого куска запоминает действующие стили
/// обеих таблиц.
///
/// `entry.character_index` в iWork-форматах считается по UTF-16 code units
/// (Cocoa-конвенция), не по байтам Rust `&str` и не по `char`-ам — строим
/// таблицу "UTF-16 offset -> байтовый offset" один раз и режем по ней, иначе
/// многобайтовые (не-ASCII) символы дадут неверную границу или панику на
/// не-char-boundary индексе.
pub fn split_into_runs<'a>(
    text: &'a str,
    para: Option<&schema::tswp::ObjectAttributeTable>,
    chars: Option<&schema::tswp::ObjectAttributeTable>,
) -> Vec<StyledRun<'a>> {
    // utf16_to_byte[i] = byte offset of the char containing UTF-16 unit i, so
    // an index inside a surrogate pair snaps back to that char's start.
    let mut utf16_to_byte = Vec::with_capacity(text.len() + 1);
    let mut byte_offset = 0;
    for ch in text.chars() {
        for _ in 0..ch.len_utf16() {
            utf16_to_byte.push(byte_offset);
        }
        byte_offset += ch.len_utf8();
    }
    let to_byte = |utf16: u32| *utf16_to_byte.get(utf16 as usize).unwrap_or(&byte_offset);

    let entries = |table: Option<&schema::tswp::ObjectAttributeTable>| -> Vec<(usize, Option<u64>)> {
        table
            .map(|t| {
                t.entries
                    .iter()
                    .map(|e| (to_byte(e.character_index), e.object.as_ref().map(|r| r.identifier)))
                    .collect()
            })
            .unwrap_or_default()
    };
    let para = entries(para);
    let chars = entries(chars);
    // The style in force at `at`: the last entry starting at or before it.
    let style_at = |table: &[(usize, Option<u64>)], at: usize| {
        table.iter().take_while(|(start, _)| *start <= at).last().and_then(|(_, r)| *r)
    };

    let mut cuts: Vec<usize> = para.iter().chain(&chars).map(|(start, _)| *start).collect();
    cuts.extend([0, byte_offset]);
    cuts.sort_unstable();
    cuts.dedup();

    cuts.windows(2)
        .map(|w| StyledRun {
            text: &text[w[0]..w[1]],
            para_ref: style_at(&para, w[0]),
            char_ref: style_at(&chars, w[0]),
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Align {
    #[default]
    Start,
    Middle,
    End,
}

impl Align {
    /// iWork's paragraph alignment, AppKit's numbering: 0 left, 1 right,
    /// 2 center; justified (3) and natural (4) start at the left edge.
    pub fn from_paragraph(alignment: Option<i32>) -> Self {
        match alignment {
            Some(1) => Align::End,
            Some(2) => Align::Middle,
            _ => Align::Start,
        }
    }
}

/// Where a text block goes: its box, and how lines sit inside it.
pub struct TextBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub valign: Align,
}

/// A run's resolved look: character style plus its paragraph's alignment.
#[derive(Default)]
pub struct RunStyle {
    pub chars: Option<schema::tswp::CharacterStylePropertiesArchive>,
    pub align: Align,
}

/// Lays runs out as lines inside `area`: a new line at each paragraph break
/// (`\n`) or line break (U+2028), each line as tall as its largest font and
/// aligned as its first run's paragraph says.
/// shortcut: no word wrapping — upgrade when a real deck shows text
/// overflowing its box.
pub fn render_text_block(runs: &[StyledRun], resolve: impl Fn(&StyledRun) -> RunStyle, area: &TextBox) -> SvgFragment {
    struct Line<'a> {
        align: Option<Align>,
        pieces: Vec<(&'a str, Option<schema::tswp::CharacterStylePropertiesArchive>)>,
    }
    let mut lines = vec![Line { align: None, pieces: Vec::new() }];
    for run in runs {
        let style = resolve(run);
        for (i, piece) in run.text.split(['\n', '\u{2028}']).enumerate() {
            if i > 0 {
                lines.push(Line { align: None, pieces: Vec::new() });
            }
            let line = lines.last_mut().unwrap();
            line.align.get_or_insert(style.align);
            if !piece.is_empty() {
                line.pieces.push((piece, style.chars.clone()));
            }
        }
    }

    let mut last_size = DEFAULT_FONT_SIZE;
    let sizes: Vec<f32> = lines
        .iter()
        .map(|line| {
            last_size = line
                .pieces
                .iter()
                .filter_map(|(_, s)| s.as_ref()?.font_size)
                .fold(None, |max: Option<f32>, s| Some(max.map_or(s, |m| m.max(s))))
                .unwrap_or(last_size);
            last_size
        })
        .collect();
    let block_height: f32 = sizes.iter().map(|s| s * LINE_HEIGHT).sum();
    let mut line_top = match area.valign {
        Align::Start => area.y,
        Align::Middle => area.y + (area.height - block_height) / 2.0,
        Align::End => area.y + area.height - block_height,
    };

    let mut body = String::new();
    for (line, size) in lines.iter().zip(sizes) {
        let baseline = line_top + size * ASCENT;
        let (x, anchor) = match line.align.unwrap_or_default() {
            Align::Start => (area.x, ""),
            Align::Middle => (area.x + area.width / 2.0, r#" text-anchor="middle""#),
            Align::End => (area.x + area.width, r#" text-anchor="end""#),
        };
        for (i, (piece, style)) in line.pieces.iter().enumerate() {
            let position = if i == 0 { format!(r#" x="{x}" y="{baseline}"{anchor}"#) } else { String::new() };
            let attrs = style_attrs(style.as_ref());
            body.push_str(&format!("<tspan{position}{attrs}>{}</tspan>", escape_xml(piece)));
        }
        line_top += size * LINE_HEIGHT;
    }
    SvgFragment(format!(r#"<text xml:space="preserve">{body}</text>"#))
}

#[cfg(test)]
mod tests {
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

    fn top_left(x: f32, y: f32) -> TextBox {
        TextBox { x, y, width: 0.0, height: 0.0, valign: Align::Start }
    }

    fn sized(size: f32) -> schema::tswp::CharacterStylePropertiesArchive {
        schema::tswp::CharacterStylePropertiesArchive { font_size: Some(size), ..Default::default() }
    }

    #[test]
    fn split_into_runs_cuts_at_both_tables_and_carries_each_style_in_force() {
        let text = "обычный ЖИРНЫЙ\nвторой";
        let runs = split_into_runs(text, Some(&table(&[(0, 10), (15, 11)])), Some(&table(&[(0, 1), (8, 2)])));

        let got: Vec<_> = runs.iter().map(|r| (r.text, r.para_ref, r.char_ref)).collect();
        assert_eq!(
            got,
            vec![
                ("обычный ", Some(10), Some(1)),
                ("ЖИРНЫЙ\n", Some(10), Some(2)),
                ("второй", Some(11), Some(2)),
            ]
        );
    }

    #[test]
    fn split_into_runs_without_tables_is_one_unstyled_run() {
        let runs = split_into_runs("простой текст", None, None);

        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "простой текст");
        assert_eq!((runs[0].para_ref, runs[0].char_ref), (None, None));
    }

    #[test]
    fn split_into_runs_counts_character_index_in_utf16_units() {
        // "😀" is 2 UTF-16 units: offset 5 falls right after it.
        let runs = split_into_runs("Hi 😀 there", None, Some(&table(&[(0, 1), (5, 2)])));

        assert_eq!(runs[0].text, "Hi 😀");
        assert_eq!(runs[1].text, " there");
    }

    #[test]
    fn split_into_runs_snaps_an_index_inside_a_surrogate_pair_to_the_char_start() {
        let runs = split_into_runs("Hi 😀 there", None, Some(&table(&[(0, 1), (4, 2)])));

        assert_eq!(runs[0].text, "Hi ");
        assert_eq!(runs[1].text, "😀 there");
    }

    #[test]
    fn render_text_block_breaks_lines_and_spaces_them_by_font_size() {
        let runs = split_into_runs("Заголовок\nтекст", Some(&table(&[(0, 1), (10, 2)])), None);
        let fragment = render_text_block(
            &runs,
            |r| RunStyle { chars: Some(sized(if r.para_ref == Some(1) { 40.0 } else { 20.0 })), ..Default::default() },
            &top_left(10.0, 0.0),
        );

        assert!(fragment.0.contains(r#"<tspan x="10" y="36" font-size="40">Заголовок</tspan>"#), "{}", fragment.0);
        // second line starts one 40pt line (48) down, baseline at 48 + 20 * 0.9
        assert!(fragment.0.contains(r#"<tspan x="10" y="66" font-size="20">текст</tspan>"#), "{}", fragment.0);
    }

    #[test]
    fn render_text_block_keeps_runs_of_one_line_on_that_line_with_their_own_style() {
        let runs = split_into_runs("обычный жирный", None, Some(&table(&[(0, 1), (8, 2)])));
        let fragment = render_text_block(
            &runs,
            |r| {
                let mut style = sized(10.0);
                style.bold = Some(r.char_ref == Some(2));
                RunStyle { chars: Some(style), ..Default::default() }
            },
            &top_left(0.0, 0.0),
        );

        assert!(fragment.0.contains(r#"<tspan x="0" y="9" font-size="10">обычный </tspan>"#), "{}", fragment.0);
        assert!(fragment.0.contains(r#"<tspan font-size="10" font-weight="bold">жирный</tspan>"#), "{}", fragment.0);
    }

    #[test]
    fn style_attrs_maps_font_name_to_a_family_with_a_sans_fallback() {
        let style = schema::tswp::CharacterStylePropertiesArchive {
            font_name: Some("HelveticaNeue-Bold".into()),
            ..Default::default()
        };

        assert_eq!(style_attrs(Some(&style)), r#" font-family="'HelveticaNeue-Bold', sans-serif""#);
    }

    #[test]
    fn render_text_block_escapes_xml_special_characters() {
        let runs = split_into_runs("A & B < C", None, None);

        assert!(render_text_block(&runs, |_| RunStyle::default(), &top_left(0.0, 0.0)).0.contains("A &amp; B &lt; C"));
    }

    #[test]
    fn render_text_block_centers_a_line_both_ways_in_its_box() {
        let runs = split_into_runs("Имя", None, None);
        let area = TextBox { x: 0.0, y: 0.0, width: 100.0, height: 50.0, valign: Align::Middle };

        let fragment = render_text_block(
            &runs,
            |_| RunStyle { chars: Some(sized(10.0)), align: Align::Middle },
            &area,
        );

        // one 12pt-tall line centred in 50: top 19, baseline 19 + 9
        assert!(fragment.0.contains(r#"x="50" y="28" text-anchor="middle""#), "{}", fragment.0);
    }

    #[test]
    fn align_maps_appkit_paragraph_alignment() {
        assert_eq!(Align::from_paragraph(Some(1)), Align::End);
        assert_eq!(Align::from_paragraph(Some(2)), Align::Middle);
        assert_eq!(Align::from_paragraph(Some(4)), Align::Start);
        assert_eq!(Align::from_paragraph(None), Align::Start);
    }
}
