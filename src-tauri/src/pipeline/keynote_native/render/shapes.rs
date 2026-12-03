use crate::pipeline::keynote_native::schema;

pub struct SvgFragment(pub String);

pub fn render_shape(
    geometry: &schema::tsd::GeometryArchive,
    fill: Option<&schema::tsd::FillArchive>,
    stroke: Option<&schema::tsd::StrokeArchive>,
) -> SvgFragment {
    let x = geometry.position.as_ref().map(|p| p.x).unwrap_or(0.0);
    let y = geometry.position.as_ref().map(|p| p.y).unwrap_or(0.0);
    let w = geometry.size.as_ref().map(|s| s.width).unwrap_or(0.0);
    let h = geometry.size.as_ref().map(|s| s.height).unwrap_or(0.0);
    let angle = geometry.angle.unwrap_or(0.0);

    let mut attrs = format!(r#"x="{x}" y="{y}" width="{w}" height="{h}""#);

    // An omitted `fill` attribute does NOT mean "unfilled" in SVG — it means
    // black. Keynote slides are full of unfilled shapes (text placeholders
    // above all), so leaving it out paints a solid black box over the slide.
    // Anything without a resolvable solid colour — no fill at all, or a
    // gradient/image fill this renderer does not handle yet — is explicitly
    // `none`.
    match fill.and_then(|fill| fill.color.as_ref()) {
        Some(color) => {
            let r = (color.r.unwrap_or(0.0) * 255.0).round() as u8;
            let g = (color.g.unwrap_or(0.0) * 255.0).round() as u8;
            let b = (color.b.unwrap_or(0.0) * 255.0).round() as u8;
            attrs.push_str(&format!(r#" fill="rgb({r},{g},{b})""#));
        }
        None => attrs.push_str(r#" fill="none""#),
    }

    // Keynote keeps a colored stroke on unstroked shapes and switches it
    // off with an empty pattern.
    let empty = schema::tsd::stroke_pattern_archive::StrokePatternType::TsdEmptyPattern as i32;
    if let Some(stroke) = stroke.filter(|s| s.pattern.as_ref().and_then(|p| p.r#type) != Some(empty)) {
        if let Some(color) = &stroke.color {
            let r = (color.r.unwrap_or(0.0) * 255.0).round() as u8;
            let g = (color.g.unwrap_or(0.0) * 255.0).round() as u8;
            let b = (color.b.unwrap_or(0.0) * 255.0).round() as u8;
            attrs.push_str(&format!(r#" stroke="rgb({r},{g},{b})" stroke-width="{}""#, stroke.width.unwrap_or(1.0)));
        }
    }

    if angle != 0.0 {
        let cx = x + w / 2.0;
        let cy = y + h / 2.0;
        attrs.push_str(&format!(r#" transform="rotate({angle} {cx} {cy})""#));
    }

    SvgFragment(format!("<rect {attrs}/>"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geometry(x: f32, y: f32, w: f32, h: f32, angle: f32) -> schema::tsd::GeometryArchive {
        schema::tsd::GeometryArchive {
            position: Some(schema::tsp::Point { x, y }),
            size: Some(schema::tsp::Size { width: w, height: h }),
            angle: Some(angle),
            ..Default::default()
        }
    }

    #[test]
    fn render_shape_emits_a_rect_at_the_geometry_position_and_size() {
        let fragment = render_shape(&geometry(10.0, 20.0, 100.0, 50.0, 0.0), None, None);

        assert!(fragment.0.contains(r#"x="10""#));
        assert!(fragment.0.contains(r#"y="20""#));
        assert!(fragment.0.contains(r#"width="100""#));
        assert!(fragment.0.contains(r#"height="50""#));
    }

    #[test]
    fn render_shape_applies_rotation_as_a_transform_around_the_shape_center() {
        let fragment = render_shape(&geometry(0.0, 0.0, 100.0, 50.0, 45.0), None, None);

        assert!(fragment.0.contains("rotate(45"));
    }

    #[test]
    fn render_shape_applies_solid_fill_color() {
        let fill = schema::tsd::FillArchive {
            color: Some(schema::tsp::Color {
                model: schema::tsp::color::ColorModel::Rgb as i32,
                r: Some(1.0),
                g: Some(0.0),
                b: Some(0.0),
                a: Some(1.0),
                ..Default::default()
            }),
            ..Default::default()
        };

        let fragment = render_shape(&geometry(0.0, 0.0, 10.0, 10.0, 0.0), Some(&fill), None);

        assert!(fragment.0.contains("fill=\"rgb(255,0,0)\""));
    }

    #[test]
    fn render_shape_is_explicitly_unfilled_when_no_fill_is_given() {
        // Not merely "no fill attribute": SVG defaults an omitted fill to
        // black, which would paint a solid box over every text placeholder.
        let fragment = render_shape(&geometry(0.0, 0.0, 10.0, 10.0, 0.0), None, None);

        assert!(fragment.0.contains(r#"fill="none""#), "got {}", fragment.0);
    }

    #[test]
    fn render_shape_is_explicitly_unfilled_for_a_fill_with_no_solid_color() {
        // A gradient or image fill: recognized as a fill, but with no solid
        // colour this renderer can use — still must not fall back to black.
        let fill = schema::tsd::FillArchive::default();

        let fragment = render_shape(&geometry(0.0, 0.0, 10.0, 10.0, 0.0), Some(&fill), None);

        assert!(fragment.0.contains(r#"fill="none""#), "got {}", fragment.0);
    }

    #[test]
    fn render_shape_draws_no_stroke_for_an_empty_stroke_pattern() {
        let stroke = schema::tsd::StrokeArchive {
            color: Some(schema::tsp::Color::default()),
            pattern: Some(schema::tsd::StrokePatternArchive {
                r#type: Some(schema::tsd::stroke_pattern_archive::StrokePatternType::TsdEmptyPattern as i32),
                ..Default::default()
            }),
            ..Default::default()
        };

        let fragment = render_shape(&schema::tsd::GeometryArchive::default(), None, Some(&stroke));

        assert!(!fragment.0.contains("stroke="), "{}", fragment.0);
    }
}
