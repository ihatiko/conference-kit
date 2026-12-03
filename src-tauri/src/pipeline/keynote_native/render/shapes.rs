use crate::pipeline::keynote_native::schema;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone)]
pub struct SvgFragment(pub String);

/// A `TSP.Color` as CSS: `rgb(…)`, or `rgba(…)` when it is see-through.
/// iWork stores sRGB components and alpha in 0..1.
pub fn css_color(color: &schema::tsp::Color) -> String {
    let channel = |c: Option<f32>| (c.unwrap_or(0.0) * 255.0).round() as u8;
    let (r, g, b) = (channel(color.r), channel(color.g), channel(color.b));
    match color.a.filter(|a| *a < 1.0) {
        Some(a) => format!("rgba({r},{g},{b},{a})"),
        None => format!("rgb({r},{g},{b})"),
    }
}

/// A shape in its frame: its outline (see `outline`), filled, stroked and
/// rotated as its style and geometry say.
pub fn render_shape(
    geometry: &schema::tsd::GeometryArchive,
    path: Option<&schema::tsd::PathSourceArchive>,
    fill: Option<&schema::tsd::FillArchive>,
    stroke: Option<&schema::tsd::StrokeArchive>,
    opacity: Option<f32>,
) -> SvgFragment {
    let x = geometry.position.as_ref().map(|p| p.x).unwrap_or(0.0);
    let y = geometry.position.as_ref().map(|p| p.y).unwrap_or(0.0);
    let w = geometry.size.as_ref().map(|s| s.width).unwrap_or(0.0);
    let h = geometry.size.as_ref().map(|s| s.height).unwrap_or(0.0);
    let angle = geometry.angle.unwrap_or(0.0);

    let mut attrs = String::new();

    // An omitted `fill` attribute does NOT mean "unfilled" in SVG — it means
    // black. Keynote slides are full of unfilled shapes (text placeholders
    // above all), so leaving it out paints a solid black box over the slide.
    // Anything without a resolvable solid colour — no fill at all, or a
    // gradient/image fill this renderer does not handle yet — is explicitly
    // `none`.
    let mut defs = String::new();
    match (fill.and_then(|f| f.gradient.as_ref()), fill.and_then(|f| f.color.as_ref())) {
        (Some(gradient), _) => {
            let (definition, paint) = gradient_paint(gradient, x, y, w, h);
            defs = definition;
            attrs.push_str(&paint);
        }
        (None, Some(color)) => attrs.push_str(&format!(r#" fill="{}""#, css_color(color))),
        (None, None) => attrs.push_str(r#" fill="none""#),
    }

    // Keynote keeps a colored stroke on unstroked shapes and switches it
    // off with an empty pattern.
    let empty = schema::tsd::stroke_pattern_archive::StrokePatternType::TsdEmptyPattern as i32;
    if let Some(stroke) = stroke.filter(|s| s.pattern.as_ref().and_then(|p| p.r#type) != Some(empty)) {
        if let Some(color) = &stroke.color {
            let width = stroke.width.unwrap_or(1.0);
            attrs.push_str(&format!(r#" stroke="{}" stroke-width="{width}""#, css_color(color)));
            attrs.push_str(&dash_attrs(stroke, width));
        }
    }

    if let Some(opacity) = opacity {
        attrs.push_str(&format!(r#" opacity="{opacity}""#));
    }

    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let mut transform = String::new();
    if angle != 0.0 {
        transform.push_str(&format!("rotate({angle} {cx} {cy})"));
    }
    let flip = |on: Option<bool>| if on == Some(true) { -1.0 } else { 1.0 };
    let (sx, sy) = path.map_or((1.0, 1.0), |p| (flip(p.horizontal_flip), flip(p.vertical_flip)));
    if (sx, sy) != (1.0, 1.0) {
        transform.push_str(&format!(" translate({cx} {cy}) scale({sx} {sy}) translate({} {})", -cx, -cy));
    }
    if !transform.is_empty() {
        attrs.push_str(&format!(r#" transform="{}""#, transform.trim_start()));
    }

    SvgFragment(format!("{defs}{}{attrs}/>", outline(path, x, y, w, h)))
}

/// The opening of the SVG element tracing a shape's outline in its frame:
/// its bezier path (points given in the path's natural size, scaled to the
/// frame), a rounded rectangle, or — with no outline, or a kind this
/// renderer does not draw — the frame itself.
/// shortcut: point shapes (arrows, star, plus), polygons, chevrons,
/// callouts and editable paths draw as the frame — add them when a deck
/// shows one.
fn outline(path: Option<&schema::tsd::PathSourceArchive>, x: f32, y: f32, w: f32, h: f32) -> String {
    let rect = |radius: f32| {
        let corners = if radius > 0.0 { format!(r#" rx="{radius}" ry="{radius}""#) } else { String::new() };
        format!(r#"<rect x="{x}" y="{y}" width="{w}" height="{h}"{corners}"#)
    };
    let Some(path) = path else { return rect(0.0) };
    let bezier = path
        .bezier_path_source
        .as_ref()
        .or(path.connection_line_path_source.as_ref().map(|c| &c.super_));
    if let Some((bezier, elements)) = bezier.and_then(|b| Some((b, &b.path.as_ref()?.elements))) {
        let natural = bezier.natural_size.unwrap_or(schema::tsp::Size { width: w, height: h });
        let scale = |frame: f32, natural: f32| if natural > 0.0 { frame / natural } else { 1.0 };
        let (sx, sy) = (scale(w, natural.width), scale(h, natural.height));
        use schema::tsp::path::ElementType;
        let d: Vec<String> = elements
            .iter()
            .map(|element| {
                let command = match ElementType::try_from(element.r#type) {
                    Ok(ElementType::MoveTo) => "M",
                    Ok(ElementType::LineTo) => "L",
                    Ok(ElementType::QuadCurveTo) => "Q",
                    Ok(ElementType::CurveTo) => "C",
                    _ => "Z",
                };
                let points: Vec<String> =
                    element.points.iter().map(|p| format!("{} {}", x + p.x * sx, y + p.y * sy)).collect();
                format!("{command}{}", points.join(" "))
            })
            .collect();
        return format!(r#"<path d="{}""#, d.join(" "));
    }
    let rounded = schema::tsd::scalar_path_source_archive::ScalarPathSourceType::KTsdRoundedRectangle as i32;
    match &path.scalar_path_source {
        Some(scalar) if scalar.r#type.unwrap_or(rounded) == rounded => {
            rect(scalar.scalar.unwrap_or(0.0).min(w / 2.0).min(h / 2.0).max(0.0))
        }
        _ => rect(0.0),
    }
}

/// A patterned stroke's dashes (pattern lengths are in stroke widths) and
/// its line cap, as SVG attributes.
fn dash_attrs(stroke: &schema::tsd::StrokeArchive, width: f32) -> String {
    use schema::tsd::stroke_archive::LineCap;
    use schema::tsd::stroke_pattern_archive::StrokePatternType;
    let mut attrs = String::new();
    if let Some(pattern) = stroke.pattern.as_ref().filter(|p| p.r#type == Some(StrokePatternType::TsdPattern as i32)) {
        let count = (pattern.count.unwrap_or(0) as usize).min(pattern.pattern.len());
        let dashes: Vec<String> = pattern.pattern[..count].iter().map(|d| (d * width).to_string()).collect();
        if pattern.pattern[..count].iter().any(|d| *d > 0.0) {
            attrs.push_str(&format!(r#" stroke-dasharray="{}""#, dashes.join(" ")));
            if let Some(phase) = pattern.phase.filter(|p| *p != 0.0) {
                attrs.push_str(&format!(r#" stroke-dashoffset="{}""#, phase * width));
            }
        }
    }
    match stroke.cap.and_then(|c| LineCap::try_from(c).ok()) {
        Some(LineCap::RoundCap) => attrs.push_str(r#" stroke-linecap="round""#),
        Some(LineCap::SquareCap) => attrs.push_str(r#" stroke-linecap="square""#),
        _ => {}
    }
    attrs
}

/// A gradient as an SVG paint server spanning the box, and the `fill`
/// attributes that use it. Linear: along `gradientangle` (radians,
/// counter-clockwise, y up), ends where the box projects onto that line.
/// Radial: from the box centre out to its corners.
/// shortcut: stop `inflection` and `transformgradient` are not read — add
/// them when a deck's gradient visibly differs.
fn gradient_paint(gradient: &schema::tsd::GradientArchive, x: f32, y: f32, w: f32, h: f32) -> (String, String) {
    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
    let id = format!("g{}", NEXT_ID.fetch_add(1, Ordering::Relaxed));
    let stops: String = gradient
        .stops
        .iter()
        .map(|stop| {
            let color = stop.color.as_ref().map_or_else(|| "rgb(0,0,0)".into(), css_color);
            format!(r#"<stop offset="{}" stop-color="{color}"/>"#, stop.fraction.unwrap_or(0.0))
        })
        .collect();
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let radial = schema::tsd::gradient_archive::GradientType::Radial as i32;
    let definition = if gradient.r#type == Some(radial) {
        let r = w.hypot(h) / 2.0;
        format!(r#"<defs><radialGradient id="{id}" gradientUnits="userSpaceOnUse" cx="{cx}" cy="{cy}" r="{r}">{stops}</radialGradient></defs>"#)
    } else {
        let angle = gradient.anglegradient.as_ref().and_then(|a| a.gradientangle).unwrap_or(0.0);
        let (dx, dy) = (angle.cos(), -angle.sin());
        let reach = (w * dx.abs() + h * dy.abs()) / 2.0;
        let (x1, y1, x2, y2) = (cx - reach * dx, cy - reach * dy, cx + reach * dx, cy + reach * dy);
        format!(r#"<defs><linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}">{stops}</linearGradient></defs>"#)
    };
    let mut paint = format!(r#" fill="url(#{id})""#);
    if let Some(opacity) = gradient.opacity.filter(|o| *o < 1.0) {
        paint.push_str(&format!(r#" fill-opacity="{opacity}""#));
    }
    (definition, paint)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `render_shape` with no outline: the frame rectangle.
    fn render_shape_rect(
        geometry: &schema::tsd::GeometryArchive,
        fill: Option<&schema::tsd::FillArchive>,
        stroke: Option<&schema::tsd::StrokeArchive>,
        opacity: Option<f32>,
    ) -> SvgFragment {
        render_shape(geometry, None, fill, stroke, opacity)
    }

    fn bezier(points: &[(i32, &[(f32, f32)])], natural: (f32, f32)) -> schema::tsd::PathSourceArchive {
        schema::tsd::PathSourceArchive {
            bezier_path_source: Some(schema::tsd::BezierPathSourceArchive {
                natural_size: Some(schema::tsp::Size { width: natural.0, height: natural.1 }),
                path: Some(schema::tsp::Path {
                    elements: points
                        .iter()
                        .map(|(kind, pts)| schema::tsp::path::Element {
                            r#type: *kind,
                            points: pts.iter().map(|(x, y)| schema::tsp::Point { x: *x, y: *y }).collect(),
                        })
                        .collect(),
                }),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn stroke(width: f32) -> schema::tsd::StrokeArchive {
        schema::tsd::StrokeArchive { color: Some(schema::tsp::Color::default()), width: Some(width), ..Default::default() }
    }

    #[test]
    fn render_shape_draws_a_zero_height_line_as_a_scaled_path() {
        // a 20-wide natural line stretched to a 40-wide frame at (10, 5)
        let line = bezier(&[(1, &[(0.0, 0.0)]), (2, &[(20.0, 0.0)])], (20.0, 0.0));

        let svg = render_shape(&geometry(10.0, 5.0, 40.0, 0.0, 0.0), Some(&line), None, Some(&stroke(2.0)), None).0;

        assert!(svg.starts_with(r#"<path d="M10 5 L50 5" fill="none" stroke="#), "{svg}");
    }

    #[test]
    fn render_shape_traces_curves_and_closes_the_path() {
        let blob = bezier(&[(1, &[(0.0, 0.0)]), (4, &[(1.0, 0.0), (2.0, 1.0), (2.0, 2.0)]), (5, &[])], (2.0, 2.0));

        let svg = render_shape(&geometry(0.0, 0.0, 2.0, 2.0, 0.0), Some(&blob), None, None, None).0;

        assert!(svg.contains(r#"d="M0 0 C1 0 2 1 2 2 Z""#), "{svg}");
    }

    #[test]
    fn render_shape_mirrors_a_flipped_outline_about_its_centre() {
        let mut line = bezier(&[(1, &[(0.0, 0.0)]), (2, &[(10.0, 0.0)])], (10.0, 0.0));
        line.horizontal_flip = Some(true);

        let svg = render_shape(&geometry(0.0, 0.0, 10.0, 0.0, 0.0), Some(&line), None, None, None).0;

        assert!(svg.contains(r#"transform="translate(5 0) scale(-1 1) translate(-5 -0)""#), "{svg}");
    }

    #[test]
    fn render_shape_rounds_corners_no_further_than_half_the_short_side() {
        let rounded = schema::tsd::PathSourceArchive {
            scalar_path_source: Some(schema::tsd::ScalarPathSourceArchive { r#type: Some(0), scalar: Some(30.0), ..Default::default() }),
            ..Default::default()
        };

        let svg = render_shape(&geometry(0.0, 0.0, 100.0, 40.0, 0.0), Some(&rounded), None, None, None).0;

        assert!(svg.contains(r#"rx="20" ry="20""#), "{svg}");
    }

    #[test]
    fn render_shape_dashes_a_patterned_stroke_in_stroke_widths() {
        let dashed = schema::tsd::StrokeArchive {
            pattern: Some(schema::tsd::StrokePatternArchive {
                r#type: Some(schema::tsd::stroke_pattern_archive::StrokePatternType::TsdPattern as i32),
                count: Some(2),
                pattern: vec![4.0, 3.0, 0.0, 0.0],
                ..Default::default()
            }),
            ..stroke(2.0)
        };

        let svg = render_shape_rect(&geometry(0.0, 0.0, 10.0, 10.0, 0.0), None, Some(&dashed), None).0;

        assert!(svg.contains(r#"stroke-dasharray="8 6""#), "{svg}");
    }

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
        let fragment = render_shape_rect(&geometry(10.0, 20.0, 100.0, 50.0, 0.0), None, None, None);

        assert!(fragment.0.contains(r#"x="10""#));
        assert!(fragment.0.contains(r#"y="20""#));
        assert!(fragment.0.contains(r#"width="100""#));
        assert!(fragment.0.contains(r#"height="50""#));
    }

    #[test]
    fn render_shape_applies_rotation_as_a_transform_around_the_shape_center() {
        let fragment = render_shape_rect(&geometry(0.0, 0.0, 100.0, 50.0, 45.0), None, None, None);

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

        let fragment = render_shape_rect(&geometry(0.0, 0.0, 10.0, 10.0, 0.0), Some(&fill), None, None);

        assert!(fragment.0.contains("fill=\"rgb(255,0,0)\""));
    }

    #[test]
    fn render_shape_keeps_a_see_through_fill_and_the_shape_opacity() {
        let fill = schema::tsd::FillArchive {
            color: Some(schema::tsp::Color { r: Some(1.0), g: Some(0.0), b: Some(0.0), a: Some(0.25), ..Default::default() }),
            ..Default::default()
        };

        let fragment = render_shape_rect(&geometry(0.0, 0.0, 10.0, 10.0, 0.0), Some(&fill), None, Some(0.5));

        assert!(fragment.0.contains(r#"fill="rgba(255,0,0,0.25)""#), "{}", fragment.0);
        assert!(fragment.0.contains(r#"opacity="0.5""#), "{}", fragment.0);
    }

    #[test]
    fn render_shape_runs_a_linear_gradient_along_its_angle_across_the_box() {
        let stop = |fraction: f32, r: f32| schema::tsd::gradient_archive::GradientStop {
            color: Some(schema::tsp::Color { r: Some(r), g: Some(0.0), b: Some(0.0), ..Default::default() }),
            fraction: Some(fraction),
            ..Default::default()
        };
        let fill = schema::tsd::FillArchive {
            gradient: Some(schema::tsd::GradientArchive {
                stops: vec![stop(0.0, 1.0), stop(1.0, 0.0)],
                // 270°: straight down the slide
                anglegradient: Some(schema::tsd::AngleGradientArchive { gradientangle: Some(3.0 * std::f32::consts::FRAC_PI_2) }),
                ..Default::default()
            }),
            ..Default::default()
        };

        let svg = render_shape_rect(&geometry(10.0, 20.0, 100.0, 40.0, 0.0), Some(&fill), None, None).0;

        // top to bottom through the box's centre column
        let number = |name: &str| -> f32 {
            let at = svg.find(&format!(r#" {name}=""#)).unwrap() + name.len() + 3;
            svg[at..at + svg[at..].find('"').unwrap()].parse().unwrap()
        };
        assert!((number("x1") - 60.0).abs() < 1e-3 && (number("x2") - 60.0).abs() < 1e-3, "{svg}");
        assert!((number("y1") - 20.0).abs() < 1e-3 && (number("y2") - 60.0).abs() < 1e-3, "{svg}");
        assert!(svg.contains(r#"<stop offset="0" stop-color="rgb(255,0,0)"/><stop offset="1" stop-color="rgb(0,0,0)"/>"#), "{svg}");
        assert!(svg.contains(r#"fill="url(#g"#), "{svg}");
    }

    #[test]
    fn render_shape_is_explicitly_unfilled_when_no_fill_is_given() {
        // Not merely "no fill attribute": SVG defaults an omitted fill to
        // black, which would paint a solid box over every text placeholder.
        let fragment = render_shape_rect(&geometry(0.0, 0.0, 10.0, 10.0, 0.0), None, None, None);

        assert!(fragment.0.contains(r#"fill="none""#), "got {}", fragment.0);
    }

    #[test]
    fn render_shape_is_explicitly_unfilled_for_a_fill_with_no_solid_color() {
        // A gradient or image fill: recognized as a fill, but with no solid
        // colour this renderer can use — still must not fall back to black.
        let fill = schema::tsd::FillArchive::default();

        let fragment = render_shape_rect(&geometry(0.0, 0.0, 10.0, 10.0, 0.0), Some(&fill), None, None);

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

        let fragment = render_shape_rect(&schema::tsd::GeometryArchive::default(), None, Some(&stroke), None);

        assert!(!fragment.0.contains("stroke="), "{}", fragment.0);
    }
}
