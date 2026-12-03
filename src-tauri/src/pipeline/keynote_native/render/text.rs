use super::rasterize;
use super::shapes::{css_color, SvgFragment};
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
        attrs.push_str(&format!(r#" fill="{}""#, css_color(color)));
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
    // A paragraph entry with no style keeps the previous paragraph's (a
    // character entry with none drops back to the paragraph style).
    let para: Vec<_> = entries(para).into_iter().filter(|(_, style)| style.is_some()).collect();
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
    /// iWork's vertical alignment (text frames and table cells alike):
    /// 0 top, 1 middle, 2 bottom; justified (3) starts at the top.
    pub fn from_vertical(alignment: Option<i32>) -> Self {
        match alignment {
            Some(1) => Align::Middle,
            Some(2) => Align::End,
            _ => Align::Start,
        }
    }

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

/// Width of a piece of text in a character style — `font_width` for real
/// fonts, a stand-in in tests.
pub type Measure<'m> = &'m dyn Fn(&str, Option<&schema::tswp::CharacterStylePropertiesArchive>) -> f32;

/// `rasterize::text_width` for a character style, defaults filled in the
/// way `style_attrs` leaves them to resvg.
pub fn font_width(text: &str, style: Option<&schema::tswp::CharacterStylePropertiesArchive>) -> f32 {
    rasterize::text_width(
        text,
        style.and_then(|s| s.font_name.as_deref()),
        style.and_then(|s| s.bold) == Some(true),
        style.and_then(|s| s.italic) == Some(true),
        style.and_then(|s| s.font_size).unwrap_or(DEFAULT_FONT_SIZE),
    )
}

/// Lays runs out as lines inside `area`: a new line at each paragraph break
/// (`\n`) or line break (U+2028), and wherever the next word would not fit
/// the area's width (a zero width means the box grows with its text, so
/// nothing wraps). Each line is as tall as its largest font and aligned as
/// its first run's paragraph says. A word wider than the whole box breaks
/// between letters, as Keynote does.
pub fn render_text_block(
    runs: &[StyledRun],
    resolve: impl Fn(&StyledRun) -> RunStyle,
    area: &TextBox,
    measure: Measure,
) -> SvgFragment {
    struct Line {
        align: Option<Align>,
        /// Text and the index of its style in `styles`.
        pieces: Vec<(String, usize)>,
        width: f32,
    }
    impl Line {
        fn push(&mut self, text: &str, style: usize) {
            match self.pieces.last_mut() {
                Some((last, s)) if *s == style => last.push_str(text),
                _ => self.pieces.push((text.to_owned(), style)),
            }
        }
    }
    let styles: Vec<RunStyle> = runs.iter().map(&resolve).collect();
    let new_line = |align| Line { align, pieces: Vec::new(), width: 0.0 };
    let mut lines = vec![new_line(None)];
    for (index, (run, style)) in runs.iter().zip(&styles).enumerate() {
        let chars = style.chars.as_ref();
        for (i, piece) in run.text.split(['\n', '\u{2028}']).enumerate() {
            if i > 0 {
                lines.push(new_line(None));
            }
            let align = *lines.last_mut().unwrap().align.get_or_insert(style.align);
            for word in piece.split_inclusive(' ') {
                let bare = word.trim_end_matches(' ');
                let bare_width = measure(bare, chars);
                let line = lines.last_mut().unwrap();
                // Breaks only after a space, so a word whose style changes
                // midway stays whole; trailing spaces may hang past the edge.
                let after_space = line.pieces.last().is_some_and(|(text, _)| text.ends_with(' '));
                if area.width > 0.0 && !bare.is_empty() && after_space && line.width + bare_width > area.width {
                    lines.push(new_line(Some(align)));
                }
                if area.width > 0.0 && bare_width > area.width {
                    for letter in bare.split_inclusive(|_: char| true) {
                        let letter_width = measure(letter, chars);
                        let line = lines.last_mut().unwrap();
                        if line.width > 0.0 && line.width + letter_width > area.width {
                            lines.push(new_line(Some(align)));
                        }
                        let line = lines.last_mut().unwrap();
                        line.push(letter, index);
                        line.width += letter_width;
                    }
                    let line = lines.last_mut().unwrap();
                    line.push(&word[bare.len()..], index);
                    line.width += measure(&word[bare.len()..], chars);
                    continue;
                }
                let line = lines.last_mut().unwrap();
                line.push(word, index);
                line.width += bare_width + measure(&word[bare.len()..], chars);
            }
        }
    }
    // A wrapped line's trailing space would shift a centered or
    // right-aligned line off its anchor.
    for line in &mut lines {
        if let Some((last, _)) = line.pieces.last_mut() {
            last.truncate(last.trim_end_matches(' ').len());
        }
        line.pieces.retain(|(text, _)| !text.is_empty());
    }

    let mut last_size = DEFAULT_FONT_SIZE;
    let sizes: Vec<f32> = lines
        .iter()
        .map(|line| {
            last_size = line
                .pieces
                .iter()
                .filter_map(|(_, s)| styles[*s].chars.as_ref()?.font_size)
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
            let attrs = style_attrs(styles[*style].chars.as_ref());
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

    /// Every character, space included, 1pt wide.
    fn one_per_char(text: &str, _: Option<&schema::tswp::CharacterStylePropertiesArchive>) -> f32 {
        text.chars().count() as f32
    }

    /// Each line's text: a line starts at a positioned `<tspan x=…>` and runs
    /// through its unpositioned ones.
    fn line_texts(svg: &str) -> Vec<String> {
        svg.split("<tspan x=")
            .skip(1)
            .map(|line| line.split('<').map(|part| part.split_once('>').map_or("", |(_, text)| text)).collect())
            .collect()
    }

    fn sized(size: f32) -> schema::tswp::CharacterStylePropertiesArchive {
        schema::tswp::CharacterStylePropertiesArchive { font_size: Some(size), ..Default::default() }
    }

    #[test]
    fn test_split_into_runs_cuts_at_both_tables_and_carries_each_style_in_force() -> Result<(), Box<dyn std::error::Error>> {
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
        Ok(())
    }

    #[test]
    fn test_split_into_runs_without_tables_is_one_unstyled_run() -> Result<(), Box<dyn std::error::Error>> {
        let runs = split_into_runs("простой текст", None, None);

        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "простой текст");
        assert_eq!((runs[0].para_ref, runs[0].char_ref), (None, None));
        Ok(())
    }

    #[test]
    fn test_split_into_runs_keeps_the_paragraph_style_through_an_entry_without_one() -> Result<(), Box<dyn std::error::Error>> {
        let mut para = table(&[(0, 1), (4, 0)]);
        para.entries[1].object = None;

        let runs = split_into_runs("abc\ndef", Some(&para), None);

        assert!(runs.iter().all(|r| r.para_ref == Some(1)), "{:?}", runs.iter().map(|r| r.para_ref).collect::<Vec<_>>());
        Ok(())
    }

    #[test]
    fn test_split_into_runs_counts_character_index_in_utf16_units() -> Result<(), Box<dyn std::error::Error>> {
        // "😀" is 2 UTF-16 units: offset 5 falls right after it.
        let runs = split_into_runs("Hi 😀 there", None, Some(&table(&[(0, 1), (5, 2)])));

        assert_eq!(runs[0].text, "Hi 😀");
        assert_eq!(runs[1].text, " there");
        Ok(())
    }

    #[test]
    fn test_split_into_runs_snaps_an_index_inside_a_surrogate_pair_to_the_char_start() -> Result<(), Box<dyn std::error::Error>> {
        let runs = split_into_runs("Hi 😀 there", None, Some(&table(&[(0, 1), (4, 2)])));

        assert_eq!(runs[0].text, "Hi ");
        assert_eq!(runs[1].text, "😀 there");
        Ok(())
    }

    #[test]
    fn test_render_text_block_breaks_lines_and_spaces_them_by_font_size() -> Result<(), Box<dyn std::error::Error>> {
        let runs = split_into_runs("Заголовок\nтекст", Some(&table(&[(0, 1), (10, 2)])), None);
        let fragment = render_text_block(
            &runs,
            |r| RunStyle { chars: Some(sized(if r.para_ref == Some(1) { 40.0 } else { 20.0 })), ..Default::default() },
            &top_left(10.0, 0.0),
            &one_per_char,
        );

        assert!(fragment.0.contains(r#"<tspan x="10" y="36" font-size="40">Заголовок</tspan>"#), "{}", fragment.0);
        // second line starts one 40pt line (48) down, baseline at 48 + 20 * 0.9
        assert!(fragment.0.contains(r#"<tspan x="10" y="66" font-size="20">текст</tspan>"#), "{}", fragment.0);
        Ok(())
    }

    #[test]
    fn test_render_text_block_keeps_runs_of_one_line_on_that_line_with_their_own_style() -> Result<(), Box<dyn std::error::Error>> {
        let runs = split_into_runs("обычный жирный", None, Some(&table(&[(0, 1), (8, 2)])));
        let fragment = render_text_block(
            &runs,
            |r| {
                let mut style = sized(10.0);
                style.bold = Some(r.char_ref == Some(2));
                RunStyle { chars: Some(style), ..Default::default() }
            },
            &top_left(0.0, 0.0),
            &one_per_char,
        );

        assert!(fragment.0.contains(r#"<tspan x="0" y="9" font-size="10">обычный </tspan>"#), "{}", fragment.0);
        assert!(fragment.0.contains(r#"<tspan font-size="10" font-weight="bold">жирный</tspan>"#), "{}", fragment.0);
        Ok(())
    }

    #[test]
    fn test_style_attrs_maps_font_name_to_a_family_with_a_sans_fallback() -> Result<(), Box<dyn std::error::Error>> {
        let style = schema::tswp::CharacterStylePropertiesArchive {
            font_name: Some("HelveticaNeue-Bold".into()),
            ..Default::default()
        };

        assert_eq!(style_attrs(Some(&style)), r#" font-family="'HelveticaNeue-Bold', sans-serif""#);
        Ok(())
    }

    #[test]
    fn test_render_text_block_escapes_xml_special_characters() -> Result<(), Box<dyn std::error::Error>> {
        let runs = split_into_runs("A & B < C", None, None);

        assert!(render_text_block(&runs, |_| RunStyle::default(), &top_left(0.0, 0.0), &one_per_char).0.contains("A &amp; B &lt; C"));
        Ok(())
    }

    #[test]
    fn test_render_text_block_centers_a_line_both_ways_in_its_box() -> Result<(), Box<dyn std::error::Error>> {
        let runs = split_into_runs("Имя", None, None);
        let area = TextBox { x: 0.0, y: 0.0, width: 100.0, height: 50.0, valign: Align::Middle };

        let fragment = render_text_block(
            &runs,
            |_| RunStyle { chars: Some(sized(10.0)), align: Align::Middle },
            &area,
            &one_per_char,
        );

        // one 12pt-tall line centred in 50: top 19, baseline 19 + 9
        assert!(fragment.0.contains(r#"x="50" y="28" text-anchor="middle""#), "{}", fragment.0);
        Ok(())
    }

    #[test]
    fn test_render_text_block_wraps_at_the_last_space_that_fits() -> Result<(), Box<dyn std::error::Error>> {
        let runs = split_into_runs("один два три\nчетыре", None, None);
        let area = TextBox { width: 9.0, ..top_left(0.0, 0.0) };

        let fragment = render_text_block(&runs, |_| RunStyle::default(), &area, &one_per_char);

        // "один два" is 8 wide and fits; "три" would make it 12
        assert_eq!(line_texts(&fragment.0), ["один два", "три", "четыре"]);
        Ok(())
    }

    #[test]
    fn test_render_text_block_does_not_break_a_word_where_its_style_changes() -> Result<(), Box<dyn std::error::Error>> {
        let runs = split_into_runs("ab cdef gh", None, Some(&table(&[(0, 1), (5, 2)])));
        let area = TextBox { width: 7.0, ..top_left(0.0, 0.0) };

        let fragment = render_text_block(&runs, |_| RunStyle::default(), &area, &one_per_char);

        // "ab cd" + "ef" is 7 wide; breaking at the style change would split "cdef"
        assert_eq!(line_texts(&fragment.0), ["ab cdef", "gh"]);
        Ok(())
    }

    #[test]
    fn test_render_text_block_breaks_a_word_wider_than_the_box_between_letters() -> Result<(), Box<dyn std::error::Error>> {
        let runs = split_into_runs("а длиннющее б", None, None);
        let area = TextBox { width: 3.0, ..top_left(0.0, 0.0) };

        let fragment = render_text_block(&runs, |_| RunStyle::default(), &area, &one_per_char);

        assert_eq!(line_texts(&fragment.0), ["а", "дли", "нню", "щее", "б"]);
        Ok(())
    }

    #[test]
    fn test_render_text_block_does_not_wrap_a_box_that_grows_with_its_text() -> Result<(), Box<dyn std::error::Error>> {
        let runs = split_into_runs("один два три", None, None);

        let fragment = render_text_block(&runs, |_| RunStyle::default(), &top_left(0.0, 0.0), &one_per_char);

        assert_eq!(line_texts(&fragment.0), ["один два три"]);
        Ok(())
    }

    #[test]
    fn test_render_text_block_centers_a_wrapped_line_without_its_trailing_space() -> Result<(), Box<dyn std::error::Error>> {
        let runs = split_into_runs("ab cd", None, None);
        let area = TextBox { width: 3.0, ..top_left(0.0, 0.0) };

        let fragment = render_text_block(&runs, |_| RunStyle { align: Align::Middle, ..Default::default() }, &area, &one_per_char);

        assert_eq!(line_texts(&fragment.0), ["ab", "cd"]);
        Ok(())
    }

    #[test]
    fn test_render_text_block_measures_each_word_in_its_own_style() -> Result<(), Box<dyn std::error::Error>> {
        // "ab " at 1pt/char and "cd" at 10pt/char: 3 + 20 > 21, so cd wraps
        // (and, at 20, fits its own line whole).
        let runs = split_into_runs("ab cd", None, Some(&table(&[(0, 1), (3, 2)])));
        let area = TextBox { width: 21.0, ..top_left(0.0, 0.0) };
        let wide = |t: &str, s: Option<&schema::tswp::CharacterStylePropertiesArchive>| {
            t.chars().count() as f32 * s.and_then(|s| s.font_size).unwrap_or(1.0)
        };

        let fragment = render_text_block(
            &runs,
            |r| RunStyle { chars: (r.char_ref == Some(2)).then(|| sized(10.0)), ..Default::default() },
            &area,
            &wide,
        );

        assert_eq!(line_texts(&fragment.0), ["ab", "cd"]);
        Ok(())
    }

    #[test]
    fn test_align_maps_appkit_paragraph_alignment() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(Align::from_paragraph(Some(1)), Align::End);
        assert_eq!(Align::from_paragraph(Some(2)), Align::Middle);
        assert_eq!(Align::from_paragraph(Some(4)), Align::Start);
        assert_eq!(Align::from_paragraph(None), Align::Start);
        Ok(())
    }
}
