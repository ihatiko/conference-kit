use super::shapes::SvgFragment;
use base64::{engine::general_purpose::STANDARD, Engine};

/// The picture in the box, fitted by SVG `preserveAspectRatio` (`none`
/// stretches it, `xMidYMid slice` fills the box and crops).
pub fn render_image(image_bytes: &[u8], mime: &str, x: f32, y: f32, w: f32, h: f32, fit: &str) -> SvgFragment {
    let b64 = STANDARD.encode(image_bytes);
    SvgFragment(format!(
        r#"<image x="{x}" y="{y}" width="{w}" height="{h}" preserveAspectRatio="{fit}" href="data:{mime};base64,{b64}"/>"#
    ))
}

#[cfg(test)]
#[allow(clippy::unnecessary_wraps, reason = "team testing standard: every test returns Result, even one with no fallible step")]
mod tests {
    use super::*;

    #[test]
    fn test_render_image_embeds_the_bytes_as_a_base64_data_uri() -> Result<(), Box<dyn std::error::Error>> {
        let bytes = b"not-really-a-png";

        let fragment = render_image(bytes, "image/png", 5.0, 5.0, 50.0, 50.0, "none");

        let expected_b64 = STANDARD.encode(bytes);
        assert!(fragment.0.contains(&format!("data:image/png;base64,{expected_b64}")));
        assert!(fragment.0.contains(r#"x="5""#));
        assert!(fragment.0.contains(r#"width="50""#));
        assert!(fragment.0.contains(r#"preserveAspectRatio="none""#));
        Ok(())
    }
}
