use crate::pipeline::PipelineError;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// `load_system_fonts()` walks and parses every font file installed on the
/// machine — hundreds of milliseconds on a normal macOS install. A deck is
/// rasterized one frame at a time (a slide with builds is several frames),
/// so paying that once per process instead of once per frame is the
/// difference between a snappy import and a multi-minute one. Mirrors
/// `pdf.rs`'s `OnceLock`-cached Pdfium instance.
fn system_fontdb() -> Arc<usvg::fontdb::Database> {
    static FONTDB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();

    FONTDB
        .get_or_init(|| {
            let mut fontdb = usvg::fontdb::Database::new();
            fontdb.load_system_fonts();
            Arc::new(fontdb)
        })
        .clone()
}

/// A degenerate SVG (`width="0"`) would otherwise scale by infinity or NaN
/// and paint nothing recognizable; 1:1 at least renders whatever is there.
/// Keynote names fonts by PostScript name ("HelveticaNeue-Bold"), which
/// fontdb's family query never matches. Such a name is swapped for its
/// face's family and queried again, so `font-weight`/`font-style` still pick
/// the face; everything else goes to usvg's default selector.
fn select_font(
    font: &usvg::Font,
    fontdb: &mut Arc<usvg::fontdb::Database>,
) -> Option<usvg::fontdb::ID> {
    use usvg::fontdb::{Family, Query, Stretch, Style, Weight};

    let family = font.families().iter().find_map(|family| match family {
        usvg::FontFamily::Named(name) => family_of(fontdb, name),
        _ => None,
    });
    let Some(family) = family else {
        return (usvg::FontResolver::default_font_selector())(font, fontdb);
    };
    let style = match font.style() {
        usvg::FontStyle::Normal => Style::Normal,
        usvg::FontStyle::Italic => Style::Italic,
        usvg::FontStyle::Oblique => Style::Oblique,
    };
    fontdb.query(&Query {
        families: &[Family::Name(&family)],
        weight: Weight(font.weight()),
        stretch: Stretch::Normal,
        style,
    })
}

fn family_of(fontdb: &usvg::fontdb::Database, postscript_name: &str) -> Option<String> {
    fontdb
        .faces()
        .find(|face| face.post_script_name == postscript_name)
        .and_then(|face| face.families.first())
        .map(|(family, _)| family.clone())
}

/// The installed family behind a PostScript font name, for renderers that
/// only take family names.
pub fn font_family(postscript_name: &str) -> Option<String> {
    family_of(&system_fontdb(), postscript_name)
}

/// Width of `text` set in `size` pt, shaped (kerning included) by the same
/// shaper and in the face `select_font` picks for that PostScript name,
/// weight and style — so lines wrap where resvg will actually draw them. A
/// glyph the face lacks (resvg falls back to another font for it) counts as
/// half an em.
#[allow(clippy::cast_precision_loss, reason = "glyph counts and font units are far below f32's exact-integer range")]
pub fn text_width(text: &str, postscript_name: Option<&str>, bold: bool, italic: bool, size: f32) -> f32 {
    use usvg::fontdb::{Family, Query, Stretch, Style, Weight};

    let fontdb = system_fontdb();
    let family = postscript_name.and_then(|name| family_of(&fontdb, name));
    let id = fontdb.query(&Query {
        families: &[family.as_deref().map_or(Family::SansSerif, Family::Name)],
        weight: if bold { Weight::BOLD } else { Weight::NORMAL },
        stretch: Stretch::Normal,
        style: if italic { Style::Italic } else { Style::Normal },
    });
    let half_em = size / 2.0;
    let unshaped = || text.chars().count() as f32 * half_em;
    let Some((data, index)) = id.and_then(|id| face_data(&fontdb, id)) else { return unshaped() };
    let Ok(font) = harfrust::FontRef::from_index(&data, index) else { return unshaped() };
    let shaper_data = harfrust::ShaperData::new(&font);
    let shaper = shaper_data.shaper(&font).build();
    let mut buffer = harfrust::UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    let glyphs = shaper.shape(buffer, harfrust::ShapeOptions::new());
    let scale = size / shaper.units_per_em() as f32;
    glyphs
        .glyph_infos()
        .iter()
        .zip(glyphs.glyph_positions())
        .map(|(info, position)| if info.glyph_id == 0 { half_em } else { position.x_advance as f32 * scale })
        .sum()
}

/// A face's file bytes, read once per process: fontdb reads system fonts
/// from disk on every access, and wrapping measures every word.
/// A font file's bytes and the face's index inside it.
type FaceData = (Arc<Vec<u8>>, u32);

fn face_data(fontdb: &usvg::fontdb::Database, id: usvg::fontdb::ID) -> Option<FaceData> {
    static FACES: OnceLock<Mutex<HashMap<usvg::fontdb::ID, FaceData>>> = OnceLock::new();
    let mut faces = FACES.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(face) = faces.get(&id) {
        return Some(face.clone());
    }
    let face = fontdb.with_face_data(id, |data, index| (Arc::new(data.to_vec()), index))?;
    faces.insert(id, face.clone());
    drop(faces);
    Some(face)
}

fn safe_scale(target_px: f32, document_units: f32) -> f32 {
    if document_units > 0.0 { target_px / document_units } else { 1.0 }
}

/// Rasterizes an assembled slide SVG document into PNG bytes at the given
/// pixel dimensions, loading system fonts for text rendering. The document
/// is scaled to fill those dimensions, so callers pick output resolution
/// independently of the slide's own coordinate space.
#[allow(clippy::cast_precision_loss, reason = "pixel sizes are far below f32's exact-integer range")]
pub fn rasterize(svg: &str, width: u32, height: u32) -> Result<Vec<u8>, PipelineError> {
    let opt = usvg::Options {
        fontdb: system_fontdb(),
        font_resolver: usvg::FontResolver {
            select_font: Box::new(select_font),
            ..Default::default()
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(svg, &opt)
        .map_err(|e| PipelineError::KeynoteRenderFailed(format!("invalid generated SVG: {e}")))?;

    // resvg draws at the document's own user units, so rendering with an
    // identity transform into a differently-sized pixmap crops or letterboxes
    // instead of resizing. The slide SVG is authored in Keynote's layout
    // points (~1024 wide) while slides are displayed at PDF-path resolution,
    // so the requested size has to become an explicit scale.
    let scale_x = safe_scale(width as f32, tree.size().width());
    let scale_y = safe_scale(height as f32, tree.size().height());

    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| PipelineError::KeynoteRenderFailed("zero-sized raster target".into()))?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale_x, scale_y),
        &mut pixmap.as_mut(),
    );

    fast_png(pixmap)
}

/// The pixmap as a PNG at the fastest compression: default-level deflate
/// was over half of the time it takes to open a deck, and these PNGs only
/// ever live in memory. tiny-skia keeps premultiplied pixels; PNG wants
/// straight alpha, so they are demultiplied first, as `encode_png` does.
fn fast_png(pixmap: resvg::tiny_skia::Pixmap) -> Result<Vec<u8>, PipelineError> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;

    let (width, height) = (pixmap.width(), pixmap.height());
    let mut rgba = pixmap.take();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha != 0 && alpha != 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    let mut png = Vec::new();
    PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Adaptive)
        .write_image(&rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|e| PipelineError::KeynoteRenderFailed(format!("PNG encode failed: {e}")))?;
    Ok(png)
}

#[cfg(test)]
#[allow(clippy::unnecessary_wraps, reason = "team testing standard: every test returns Result, even one with no fallible step")]
mod tests {
    use super::*;
    use image::ImageDecoder;

    #[test]
    fn test_fast_png_keeps_straight_alpha_colours() -> Result<(), Box<dyn std::error::Error>> {
        let mut pixmap = resvg::tiny_skia::Pixmap::new(1, 1).ok_or("1x1 pixmap")?;
        // 50% opaque pure red, premultiplied: (128, 0, 0, 128)
        pixmap.fill(resvg::tiny_skia::Color::from_rgba8(255, 0, 0, 128));

        let png = fast_png(pixmap)?;

        let pixel = image::load_from_memory(&png)?.to_rgba8().get_pixel(0, 0).0;
        assert_eq!(pixel, [255, 0, 0, 128]);
        Ok(())
    }

    #[test]
    fn test_text_width_grows_with_the_text_and_the_size() -> Result<(), Box<dyn std::error::Error>> {
        let width = |text, size| text_width(text, Some("Helvetica"), false, false, size);

        assert_eq!(width("", 20.0), 0.0);
        assert!(width("ab", 20.0) > width("a", 20.0));
        assert!((width("Диск", 40.0) - (width("Диск", 20.0) + width("Диск", 20.0))).abs() < 0.01);
        let neue = |bold| text_width("abc", Some("HelveticaNeue"), bold, false, 20.0);
        assert!(neue(true) > neue(false), "bold must pick the wider bold face");
        Ok(())
    }

    #[test]
    fn test_rasterize_produces_a_png_of_the_requested_dimensions() -> Result<(), Box<dyn std::error::Error>> {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100" fill="red"/></svg>"#;

        let png_bytes = rasterize(svg, 200, 100)?;

        let decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(&png_bytes))?;
        assert_eq!(decoder.dimensions(), (200, 100));
        Ok(())
    }

    #[test]
    fn test_rasterize_scales_the_document_up_to_the_requested_size_instead_of_cropping_it() -> Result<(), Box<dyn std::error::Error>> {
        // A shape filling the whole 200x100 document must still fill the
        // whole raster when asked for 400x200 — with resvg's default identity
        // transform it would only paint the top-left quarter.
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100" fill="red"/></svg>"#;

        let png_bytes = rasterize(svg, 400, 200)?;

        let image = image::load_from_memory(&png_bytes)?.to_rgba8();
        assert_eq!(image.dimensions(), (400, 200));
        let bottom_right = image.get_pixel(399, 199);
        assert_eq!(
            bottom_right.0,
            [255, 0, 0, 255],
            "the far corner must be painted, i.e. the document was scaled, not cropped"
        );
        Ok(())
    }

    #[test]
    fn test_rasterize_returns_an_error_for_malformed_svg() -> Result<(), Box<dyn std::error::Error>> {
        let result = rasterize("<not-svg>", 100, 100);
        assert!(result.is_err(), "expected an error, got {result:?}");
        Ok(())
    }
}
