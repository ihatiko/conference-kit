use crate::pipeline::PipelineError;

/// Rasterizes an assembled slide SVG document into PNG bytes at the given
/// pixel dimensions, loading system fonts for text rendering.
#[allow(dead_code)] // not wired into the conversion pipeline yet (Task 13)
pub fn rasterize(svg: &str, width: u32, height: u32) -> Result<Vec<u8>, PipelineError> {
    let mut fontdb = usvg::fontdb::Database::new();
    fontdb.load_system_fonts();

    let opt = usvg::Options {
        fontdb: std::sync::Arc::new(fontdb),
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(svg, &opt)
        .map_err(|e| PipelineError::KeynoteRenderFailed(format!("invalid generated SVG: {e}")))?;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| PipelineError::KeynoteRenderFailed("zero-sized raster target".into()))?;
    resvg::render(&tree, resvg::tiny_skia::Transform::identity(), &mut pixmap.as_mut());

    pixmap
        .encode_png()
        .map_err(|e| PipelineError::KeynoteRenderFailed(format!("PNG encode failed: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageDecoder;

    #[test]
    fn rasterize_produces_a_png_of_the_requested_dimensions() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100" fill="red"/></svg>"#;

        let png_bytes = rasterize(svg, 200, 100).expect("well-formed SVG should rasterize");

        let decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(&png_bytes)).unwrap();
        assert_eq!(decoder.dimensions(), (200, 100));
    }

    #[test]
    fn rasterize_returns_an_error_for_malformed_svg() {
        let result = rasterize("<not-svg>", 100, 100);
        assert!(result.is_err());
    }
}
