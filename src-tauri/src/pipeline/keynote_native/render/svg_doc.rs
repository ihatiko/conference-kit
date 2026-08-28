use super::shapes::SvgFragment;

#[allow(dead_code)] // not wired into the conversion pipeline yet (Task 13)
pub struct ConversionWarning(pub String);

#[allow(dead_code)] // not wired into the conversion pipeline yet (Task 13)
pub fn assemble_svg(fragments: &[Result<SvgFragment, ConversionWarning>], width: f32, height: f32) -> (String, Vec<ConversionWarning>) {
    let mut svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">"#);
    let mut warnings = Vec::new();

    for fragment in fragments {
        match fragment {
            Ok(f) => svg.push_str(&f.0),
            Err(w) => {
                eprintln!("keynote_native: skipping unsupported element: {}", w.0);
                warnings.push(ConversionWarning(w.0.clone()));
            }
        }
    }

    svg.push_str("</svg>");
    (svg, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assemble_svg_wraps_fragments_in_an_svg_root_with_the_given_dimensions() {
        let fragments = vec![Ok(SvgFragment("<rect/>".into()))];

        let (svg, warnings) = assemble_svg(&fragments, 960.0, 540.0);

        assert!(svg.starts_with(r#"<svg xmlns="http://www.w3.org/2000/svg" width="960" height="540""#));
        assert!(svg.contains("<rect/>"));
        assert!(warnings.is_empty());
    }

    #[test]
    fn assemble_svg_skips_failed_fragments_and_collects_their_warnings() {
        let fragments = vec![
            Ok(SvgFragment("<rect/>".into())),
            Err(ConversionWarning("unsupported 3D chart".into())),
            Ok(SvgFragment("<text>ok</text>".into())),
        ];

        let (svg, warnings) = assemble_svg(&fragments, 100.0, 100.0);

        assert!(svg.contains("<rect/>"));
        assert!(svg.contains("<text>ok</text>"));
        assert!(!svg.contains("unsupported"));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].0, "unsupported 3D chart");
    }
}
