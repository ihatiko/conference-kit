use crate::pipeline::keynote_native::schema;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone)]
pub struct SvgFragment(pub String);

/// A `TSP.Color` as CSS: `rgb(…)`, or `rgba(…)` when it is see-through.
/// iWork stores sRGB components and alpha in 0..1.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the channel is clamped to 0..=255 before the cast"
)]
pub fn css_color(color: &schema::tsp::Color) -> String {
    let channel = |c: Option<f32>| (c.unwrap_or(0.0) * 255.0).round().clamp(0.0, 255.0) as u8;
    let (red, green, blue) = (channel(color.r), channel(color.g), channel(color.b));
    color.a.filter(|alpha| *alpha < 1.0).map_or_else(
        || format!("rgb({red},{green},{blue})"),
        |alpha| format!("rgba({red},{green},{blue},{alpha})"),
    )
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
    let x = geometry.position.as_ref().map_or(0.0, |p| p.x);
    let y = geometry.position.as_ref().map_or(0.0, |p| p.y);
    let w = geometry.size.as_ref().map_or(0.0, |s| s.width);
    let h = geometry.size.as_ref().map_or(0.0, |s| s.height);
    let angle = geometry.angle.unwrap_or(0.0);

    let mut attrs = Vec::new();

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
            attrs.push(paint);
        }
        (None, Some(color)) => attrs.push(format!(r#" fill="{}""#, css_color(color))),
        (None, None) => attrs.push(r#" fill="none""#.to_owned()),
    }

    // Keynote keeps a colored stroke on unstroked shapes and switches it
    // off with an empty pattern.
    let empty = schema::tsd::stroke_pattern_archive::StrokePatternType::TsdEmptyPattern as i32;
    if let Some(stroke) = stroke.filter(|s| s.pattern.as_ref().and_then(|p| p.r#type) != Some(empty)) {
        if let Some(color) = &stroke.color {
            let width = stroke.width.unwrap_or(1.0);
            attrs.push(format!(r#" stroke="{}" stroke-width="{width}""#, css_color(color)));
            attrs.push(dash_attrs(stroke, width));
        }
    }

    if let Some(opacity) = opacity {
        attrs.push(format!(r#" opacity="{opacity}""#));
    }

    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let mut transform = Vec::new();
    if angle != 0.0 {
        transform.push(format!("rotate({angle} {cx} {cy})"));
    }
    let flip = |on: Option<bool>| if on == Some(true) { -1.0 } else { 1.0 };
    let (sx, sy) = path.map_or((1.0, 1.0), |p| (flip(p.horizontal_flip), flip(p.vertical_flip)));
    if (sx, sy) != (1.0, 1.0) {
        transform.push(format!("translate({cx} {cy}) scale({sx} {sy}) translate({} {})", -cx, -cy));
    }
    if !transform.is_empty() {
        attrs.push(format!(r#" transform="{}""#, transform.join(" ")));
    }

    SvgFragment(format!("{defs}{}{}/>", outline(path, x, y, w, h), attrs.concat()))
}

/// Path commands with their points, in a natural size.
type Segments = Vec<(&'static str, Vec<(f32, f32)>)>;

/// A closed polygon through `points`.
fn polygon(points: Vec<(f32, f32)>) -> Segments {
    let lines = points.into_iter().enumerate().map(|(i, p)| (if i == 0 { "M" } else { "L" }, vec![p]));
    lines.chain([("Z", vec![])]).collect()
}

/// The opening of the SVG element tracing a shape's outline in its frame:
/// a `<rect>` for a rounded rectangle (or no outline at all), otherwise a
/// `<path>` built in the source's natural size and scaled to the frame.
fn outline(path: Option<&schema::tsd::PathSourceArchive>, x: f32, y: f32, w: f32, h: f32) -> String {
    let rect = |radius: f32| {
        let corners = if radius > 0.0 { format!(r#" rx="{radius}" ry="{radius}""#) } else { String::new() };
        format!(r#"<rect x="{x}" y="{y}" width="{w}" height="{h}"{corners}"#)
    };
    let Some(path) = path else { return rect(0.0) };
    let frame = schema::tsp::Size { width: w, height: h };
    let bezier = path
        .bezier_path_source
        .as_ref()
        .or_else(|| path.connection_line_path_source.as_ref().map(|c| &c.super_));
    let (natural, segments) = if let Some((bezier, elements)) = bezier.and_then(|b| Some((b, &b.path.as_ref()?.elements))) {
        (bezier.natural_size.unwrap_or(frame), bezier_segments(elements))
    } else if let Some(point) = &path.point_path_source {
        let natural = point.natural_size.unwrap_or(frame);
        (natural, polygon(point_shape(point, natural.width, natural.height)))
    } else if let Some(scalar) = &path.scalar_path_source {
        use schema::tsd::scalar_path_source_archive::ScalarPathSourceType as Kind;
        let natural = scalar.natural_size.unwrap_or(frame);
        let (nw, nh, value) = (natural.width, natural.height, scalar.scalar.unwrap_or(0.0));
        match Kind::try_from(scalar.r#type.unwrap_or(0)) {
            Ok(Kind::KTsdRegularPolygon) => (natural, polygon(ring(value, None, nw, nh))),
            Ok(Kind::KTsdChevron) => {
                // measured in Keynote: the notch and the point are `scalar` heights deep
                let depth = (value * nh).min(nw);
                (natural, polygon(vec![(0.0, 0.0), (nw - depth, 0.0), (nw, nh / 2.0), (nw - depth, nh), (0.0, nh), (depth, nh / 2.0)]))
            }
            Ok(Kind::KTsdRoundedRectangle) => return rect(value.min(w / 2.0).min(h / 2.0).max(0.0)),
            Err(_) => return rect(0.0),
        }
    } else if let Some(callout) = &path.callout_path_source {
        let natural = callout.natural_size.unwrap_or(frame);
        (natural, polygon(callout_outline(callout, natural.width, natural.height)))
    } else if let Some(editable) = &path.editable_bezier_path_source {
        (editable.natural_size.unwrap_or(frame), editable_segments(&editable.subpaths))
    } else {
        return rect(0.0);
    };
    let (sx, sy) = (scale(w, natural.width), scale(h, natural.height));
    let commands: Vec<String> = segments
        .iter()
        .map(|(command, points)| {
            let points: Vec<String> =
                points.iter().map(|(px, py)| format!("{} {}", px.mul_add(sx, x), py.mul_add(sy, y))).collect();
            format!("{command}{}", points.join(" "))
        })
        .collect();
    format!(r#"<path d="{}""#, commands.join(" "))
}

/// A bezier path's elements as path commands.
fn bezier_segments(elements: &[schema::tsp::path::Element]) -> Segments {
    use schema::tsp::path::ElementType;
    elements
        .iter()
        .map(|element| {
            let command = match ElementType::try_from(element.r#type) {
                Ok(ElementType::MoveTo) => "M",
                Ok(ElementType::LineTo) => "L",
                Ok(ElementType::QuadCurveTo) => "Q",
                Ok(ElementType::CurveTo) => "C",
                _ => "Z",
            };
            (command, element.points.iter().map(|p| (p.x, p.y)).collect())
        })
        .collect()
}

/// An editable path node to node: each node's out-control, the next node's
/// in-control and that node; a closed subpath comes back to its first node.
fn editable_segments(subpaths: &[schema::tsd::editable_bezier_path_source_archive::Subpath]) -> Segments {
    let point = |p: &schema::tsp::Point| (p.x, p.y);
    subpaths
        .iter()
        .filter_map(|subpath| {
            let nodes = &subpath.nodes;
            let first = nodes.first()?;
            let curves = if subpath.closed { nodes.len() } else { nodes.len() - 1 };
            let curve = move |i: usize| {
                let (from, to) = (&nodes[i], &nodes[(i + 1) % nodes.len()]);
                ("C", vec![point(&from.out_control_point), point(&to.in_control_point), point(&to.node_point)])
            };
            let close = subpath.closed.then_some(("Z", vec![]));
            Some(std::iter::once(("M", vec![point(&first.node_point)])).chain((0..curves).map(curve)).chain(close))
        })
        .flatten()
        .collect()
}

/// How much a length in a natural size stretches to the frame; a zero
/// natural side keeps its scale.
fn scale(frame: f32, natural: f32) -> f32 {
    if natural > 0.0 { frame / natural } else { 1.0 }
}

/// The corners of an arrow, star or plus in its natural size `w`×`h`.
/// Arrows: `point.x` is the head's length, `point.y` the stem's top edge as
/// a share of the height; the head spans the full height. Star: `point.x`
/// rays, `point.y` the inner radius as a share of the outer. Plus (inferred
/// from Keynote's output, not documented): `point.x` is the vertical bar's
/// width, `point.y` the horizontal bar's height, both centred.
fn point_shape(source: &schema::tsd::PointPathSourceArchive, w: f32, h: f32) -> Vec<(f32, f32)> {
    use schema::tsd::point_path_source_archive::PointPathSourceType as Kind;
    let (px, py) = source.point.map_or((0.0, 0.0), |p| (p.x, p.y));
    let (top, bottom, head) = (py * h, (1.0 - py) * h, w - px);
    match Kind::try_from(source.r#type.unwrap_or(0)) {
        Ok(Kind::KTsdStar) => ring(px, Some(py), w, h),
        Ok(Kind::KTsdPlus) => {
            let (left, upper) = ((w - px) / 2.0, (h - py) / 2.0);
            let (right, lower) = (w - left, h - upper);
            vec![
                (left, 0.0),
                (right, 0.0),
                (right, upper),
                (w, upper),
                (w, lower),
                (right, lower),
                (right, h),
                (left, h),
                (left, lower),
                (0.0, lower),
                (0.0, upper),
                (left, upper),
            ]
        }
        Ok(Kind::KTsdDoubleArrow) => vec![
            (0.0, h / 2.0),
            (px, 0.0),
            (px, top),
            (head, top),
            (head, 0.0),
            (w, h / 2.0),
            (head, h),
            (head, bottom),
            (px, bottom),
            (px, h),
        ],
        kind => {
            let right = [(0.0, top), (head, top), (head, 0.0), (w, h / 2.0), (head, h), (head, bottom), (0.0, bottom)];
            let mirror = kind == Ok(Kind::KTsdLeftSingleArrow);
            right.into_iter().map(|(cx, cy)| if mirror { (w - cx, cy) } else { (cx, cy) }).collect()
        }
    }
}

/// `count` corners on the ellipse inscribed in `w`×`h`, the first straight
/// up — a regular polygon, or, with every other corner pulled in to
/// `inner` of the radius, a star. As in Keynote, the shape does not stretch
/// to fill the frame: a pentagon's base sits above the frame's bottom.
fn ring(count: f32, inner: Option<f32>, w: f32, h: f32) -> Vec<(f32, f32)> {
    // 3 to 100 corners: a corrupt count must not allocate without bound
    let corners = (3_u8..=100).rev().find(|n| f32::from(*n) <= count.round()).unwrap_or(3);
    let steps = if inner.is_some() { corners * 2 } else { corners };
    (0..steps)
        .map(|k| {
            let radius = if k % 2 == 1 { inner.unwrap_or(1.0) } else { 1.0 };
            let angle = f32::from(k) * std::f32::consts::TAU / f32::from(steps);
            (w / 2.0 * radius.mul_add(angle.sin(), 1.0), h / 2.0 * radius.mul_add(-angle.cos(), 1.0))
        })
        .collect()
}

/// Where a ray crosses a polygon: the edge it crosses, how far along that
/// edge, and the point.
type Crossing = (usize, f32, (f32, f32));

/// A callout's outline in its natural size `w`×`h`, clockwise: a rounded
/// rectangle (each corner flattened to 8 segments) with the stretch under
/// the tail swapped for the tail's tip. Measured in Keynote: the tail's
/// axis runs from the frame's centre (`center_tail`), or else from the
/// nearest point of the rectangle shrunk by the radius; its base is
/// `tail_size` either side of the axis where the axis leaves the outline.
fn callout_outline(callout: &schema::tsd::CalloutPathSourceArchive, w: f32, h: f32) -> Vec<(f32, f32)> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let radius = callout.corner_radius.unwrap_or(0.0).min(w.min(h) / 2.0).max(0.0);
    let steps = if radius > 0.0 { 8_u8 } else { 0 };
    let corners = [(w - radius, radius, -FRAC_PI_2), (w - radius, h - radius, 0.0), (radius, h - radius, FRAC_PI_2), (radius, radius, PI)];
    let ring: Vec<(f32, f32)> = corners
        .into_iter()
        .flat_map(|(cx, cy, from)| {
            (0..=steps).map(move |i| {
                let angle = f32::from(i).mul_add(FRAC_PI_2 / 8.0, from);
                (radius.mul_add(angle.cos(), cx), radius.mul_add(angle.sin(), cy))
            })
        })
        .collect();
    let tip = callout.tail_position.map_or((w / 2.0, h / 2.0), |p| (p.x, p.y));
    let nearest = (tip.0.max(radius).min(w - radius), tip.1.max(radius).min(h - radius));
    if (tip.0 - nearest.0).hypot(tip.1 - nearest.1) <= radius {
        return ring; // the tip is inside: no tail
    }
    let anchor = if callout.center_tail == Some(true) { (w / 2.0, h / 2.0) } else { nearest };
    let hit = |to: (f32, f32)| first_crossing(&ring, tip, to);
    let Some(axis) = hit(anchor) else { return ring };
    let (ax, ay) = (anchor.0 - tip.0, anchor.1 - tip.1);
    let across = callout.tail_size.unwrap_or(0.0) / ax.hypot(ay);
    let (nx, ny, base) = (-ay * across, ax * across, axis.2);
    let (Some(one), Some(other)) = (hit((base.0 + nx, base.1 + ny)), hit((base.0 - nx, base.1 - ny))) else {
        return ring;
    };
    // Walk the ring from one side of the tail round to the other, skipping
    // the stretch between them that holds the axis.
    let count = ring.len();
    // How far round the ring `to` lies from `from`: whole edges, then the
    // share of the last one; a point just behind `from` is a full lap on.
    let ahead = |from: Crossing, to: Crossing| {
        let edges = (to.0 + count - from.0) % count;
        (if edges == 0 && to.1 < from.1 { count } else { edges }, to.1)
    };
    let (from, to) = if ahead(one, axis) < ahead(one, other) { (other, one) } else { (one, other) };
    let mut passed = (to.0 + count - from.0) % count;
    if passed == 0 && to.1 <= from.1 {
        passed = count;
    }
    let mut outline = vec![from.2];
    outline.extend((1..=passed).map(|j| ring[(from.0 + j) % count]));
    outline.extend([to.2, tip]);
    outline
}

/// Where the ray from `from` through `to` first crosses the closed polygon
/// `ring`.
fn first_crossing(ring: &[(f32, f32)], from: (f32, f32), to: (f32, f32)) -> Option<Crossing> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    (0..ring.len())
        .filter_map(|edge| {
            let (start, end) = (ring[edge], ring[(edge + 1) % ring.len()]);
            let (ex, ey, fx, fy) = (end.0 - start.0, end.1 - start.1, start.0 - from.0, start.1 - from.1);
            let det = dx.mul_add(ey, -(dy * ex));
            let along_ray = fx.mul_add(ey, -(fy * ex)) / det;
            let along_edge = fx.mul_add(dy, -(fy * dx)) / det;
            (det != 0.0 && along_ray > 0.0 && (0.0..=1.0).contains(&along_edge)).then_some((along_ray, edge, along_edge))
        })
        .min_by(|p, q| p.0.total_cmp(&q.0))
        .map(|(along_ray, edge, along_edge)| {
            (edge, along_edge, (along_ray.mul_add(dx, from.0), along_ray.mul_add(dy, from.1)))
        })
}

/// A patterned stroke's dashes (pattern lengths are in stroke widths) and
/// its line cap, as SVG attributes.
fn dash_attrs(stroke: &schema::tsd::StrokeArchive, width: f32) -> String {
    use schema::tsd::stroke_archive::LineCap;
    use schema::tsd::stroke_pattern_archive::StrokePatternType;
    let mut attrs = Vec::new();
    if let Some(pattern) = stroke.pattern.as_ref().filter(|p| p.r#type == Some(StrokePatternType::TsdPattern as i32)) {
        let count = (pattern.count.unwrap_or(0) as usize).min(pattern.pattern.len());
        let dashes: Vec<String> = pattern.pattern[..count].iter().map(|dash| (dash * width).to_string()).collect();
        if pattern.pattern[..count].iter().any(|dash| *dash > 0.0) {
            attrs.push(format!(r#" stroke-dasharray="{}""#, dashes.join(" ")));
            if let Some(phase) = pattern.phase.filter(|p| *p != 0.0) {
                attrs.push(format!(r#" stroke-dashoffset="{}""#, phase * width));
            }
        }
    }
    match stroke.cap.and_then(|c| LineCap::try_from(c).ok()) {
        Some(LineCap::RoundCap) => attrs.push(r#" stroke-linecap="round""#.to_owned()),
        Some(LineCap::SquareCap) => attrs.push(r#" stroke-linecap="square""#.to_owned()),
        _ => {}
    }
    attrs.concat()
}

/// A gradient's stops as SVG `<stop>`s. A stop's `inflection` is where,
/// between it and the next stop, their colours mix half and half — an
/// extra stop.
fn gradient_stops(stops: &[schema::tsd::gradient_archive::GradientStop]) -> String {
    let black = schema::tsp::Color::default();
    let mut out = Vec::new();
    for (i, stop) in stops.iter().enumerate() {
        let color = stop.color.as_ref().unwrap_or(&black);
        let fraction = stop.fraction.unwrap_or(0.0);
        out.push(format!(r#"<stop offset="{fraction}" stop-color="{}"/>"#, css_color(color)));
        let inflection = stop.inflection.filter(|f| (f - 0.5).abs() > f32::EPSILON);
        if let (Some(next), Some(inflection)) = (stops.get(i + 1), inflection) {
            let other = next.color.as_ref().unwrap_or(&black);
            let half = |a: Option<f32>, b: Option<f32>, unset: f32| Some(f32::midpoint(a.unwrap_or(unset), b.unwrap_or(unset)));
            let mid = schema::tsp::Color {
                r: half(color.r, other.r, 0.0),
                g: half(color.g, other.g, 0.0),
                b: half(color.b, other.b, 0.0),
                a: half(color.a, other.a, 1.0),
                ..Default::default()
            };
            let at = inflection.mul_add(next.fraction.unwrap_or(0.0) - fraction, fraction);
            out.push(format!(r#"<stop offset="{at}" stop-color="{}"/>"#, css_color(&mid)));
        }
    }
    out.concat()
}

/// A gradient as an SVG paint server, and the `fill` attributes that use
/// it. With an angle (Keynote then ignores `transformgradient` — measured)
/// it spans the box. Linear: along `gradientangle` (radians,
/// counter-clockwise, y up), ends where the box projects onto that line.
/// Radial: from the box centre out to its corners. Without an angle,
/// `transformgradient`'s `start` and `end` (in `baseNaturalSize`, scaled to
/// the box) are a linear gradient's ends, or a radial one's centre and a
/// point on its rim.
fn gradient_paint(gradient: &schema::tsd::GradientArchive, x: f32, y: f32, w: f32, h: f32) -> (String, String) {
    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
    let id = format!("g{}", NEXT_ID.fetch_add(1, Ordering::Relaxed));
    let stops = gradient_stops(&gradient.stops);
    let ends = gradient.transformgradient.as_ref().filter(|_| gradient.anglegradient.is_none()).map(|transform| {
        let base = transform.base_natural_size.unwrap_or(schema::tsp::Size { width: w, height: h });
        let at = |point: Option<schema::tsp::Point>| {
            let point = point.unwrap_or_default();
            (point.x.mul_add(scale(w, base.width), x), point.y.mul_add(scale(h, base.height), y))
        };
        (at(transform.start), at(transform.end))
    });
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let radial = schema::tsd::gradient_archive::GradientType::Radial as i32;
    let definition = if gradient.r#type == Some(radial) {
        let ((cx, cy), radius) = ends.map_or_else(
            || ((cx, cy), w.hypot(h) / 2.0),
            |(start, end)| (start, (end.0 - start.0).hypot(end.1 - start.1)),
        );
        format!(r#"<defs><radialGradient id="{id}" gradientUnits="userSpaceOnUse" cx="{cx}" cy="{cy}" r="{radius}">{stops}</radialGradient></defs>"#)
    } else {
        let ((x1, y1), (x2, y2)) = ends.unwrap_or_else(|| {
            let angle = gradient.anglegradient.as_ref().and_then(|a| a.gradientangle).unwrap_or(0.0);
            let (dx, dy) = (angle.cos(), -angle.sin());
            let reach = f32::midpoint(w * dx.abs(), h * dy.abs());
            ((reach.mul_add(-dx, cx), reach.mul_add(-dy, cy)), (reach.mul_add(dx, cx), reach.mul_add(dy, cy)))
        });
        format!(r#"<defs><linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}">{stops}</linearGradient></defs>"#)
    };
    let opacity = gradient.opacity.filter(|value| *value < 1.0).map_or_else(String::new, |value| format!(r#" fill-opacity="{value}""#));
    (definition, format!(r#" fill="url(#{id})"{opacity}"#))
}

#[cfg(test)]
#[allow(clippy::unnecessary_wraps, reason = "company standard: every test returns a Result, even one with nothing to propagate")]
mod tests {
    use super::*;
    use schema::tsd::point_path_source_archive::PointPathSourceType as PointKind;
    use schema::tsd::scalar_path_source_archive::ScalarPathSourceType as ScalarKind;
    use std::error::Error;

    /// `render_shape` with no outline: the frame rectangle.
    fn render_shape_rect(
        geometry: &schema::tsd::GeometryArchive,
        fill: Option<&schema::tsd::FillArchive>,
        stroke: Option<&schema::tsd::StrokeArchive>,
        opacity: Option<f32>,
    ) -> String {
        render_shape(geometry, None, fill, stroke, opacity).0
    }

    fn geometry(x: f32, y: f32, w: f32, h: f32, angle: f32) -> schema::tsd::GeometryArchive {
        schema::tsd::GeometryArchive {
            position: Some(schema::tsp::Point { x, y }),
            size: Some(schema::tsp::Size { width: w, height: h }),
            angle: Some(angle),
            ..Default::default()
        }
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

    /// The value of the first `name="…"` attribute in `svg`.
    fn attribute<'a>(svg: &'a str, name: &str) -> Result<&'a str, Box<dyn Error>> {
        let marker = format!(r#" {name}=""#);
        let start = svg.find(&marker).ok_or_else(|| format!("no {name} in {svg}"))? + marker.len();
        let end = svg[start..].find('"').ok_or_else(|| format!("unclosed {name} in {svg}"))?;
        Ok(&svg[start..start + end])
    }

    /// The `d` of a shape's outline in a frame at the origin.
    fn outline_d(source: &schema::tsd::PathSourceArchive, w: f32, h: f32) -> Result<String, Box<dyn Error>> {
        let svg = render_shape(&geometry(0.0, 0.0, w, h, 0.0), Some(source), None, None, None).0;
        Ok(attribute(&svg, "d")?.to_owned())
    }

    /// The points of a `d` made only of `M`/`L`/`Z`.
    fn polygon_points(d: &str) -> Result<Vec<(f32, f32)>, Box<dyn Error>> {
        let numbers = d
            .split(|c: char| c == ' ' || c.is_ascii_alphabetic())
            .filter(|s| !s.is_empty())
            .map(str::parse::<f32>)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(numbers.chunks(2).map(|p| (p[0], p.get(1).copied().unwrap_or(f32::NAN))).collect())
    }

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-2 && (a.1 - b.1).abs() < 1e-2
    }

    const fn size(width: f32, height: f32) -> schema::tsp::Size {
        schema::tsp::Size { width, height }
    }

    fn point_source(kind: PointKind, x: f32, y: f32) -> schema::tsd::PathSourceArchive {
        schema::tsd::PathSourceArchive {
            point_path_source: Some(schema::tsd::PointPathSourceArchive {
                r#type: Some(kind as i32),
                point: Some(schema::tsp::Point { x, y }),
                natural_size: Some(size(200.0, 120.0)),
            }),
            ..Default::default()
        }
    }

    fn scalar_source(kind: ScalarKind, scalar: f32, natural: (f32, f32)) -> schema::tsd::PathSourceArchive {
        schema::tsd::PathSourceArchive {
            scalar_path_source: Some(schema::tsd::ScalarPathSourceArchive {
                r#type: Some(kind as i32),
                scalar: Some(scalar),
                natural_size: Some(size(natural.0, natural.1)),
            }),
            ..Default::default()
        }
    }

    fn callout(tip: (f32, f32), radius: f32, center_tail: bool) -> schema::tsd::PathSourceArchive {
        schema::tsd::PathSourceArchive {
            callout_path_source: Some(schema::tsd::CalloutPathSourceArchive {
                natural_size: Some(size(200.0, 120.0)),
                tail_position: Some(schema::tsp::Point { x: tip.0, y: tip.1 }),
                tail_size: Some(10.0),
                corner_radius: Some(radius),
                center_tail: Some(center_tail),
            }),
            ..Default::default()
        }
    }

    fn gradient_fill(gradient: schema::tsd::GradientArchive) -> schema::tsd::FillArchive {
        schema::tsd::FillArchive { gradient: Some(gradient), ..Default::default() }
    }

    fn gradient_stop(fraction: f32, red: f32, blue: f32, inflection: Option<f32>) -> schema::tsd::gradient_archive::GradientStop {
        schema::tsd::gradient_archive::GradientStop {
            color: Some(schema::tsp::Color { r: Some(red), g: Some(0.0), b: Some(blue), ..Default::default() }),
            fraction: Some(fraction),
            inflection,
        }
    }

    fn transform(start: (f32, f32), end: (f32, f32), base: (f32, f32)) -> schema::tsd::TransformGradientArchive {
        schema::tsd::TransformGradientArchive {
            start: Some(schema::tsp::Point { x: start.0, y: start.1 }),
            end: Some(schema::tsp::Point { x: end.0, y: end.1 }),
            base_natural_size: Some(size(base.0, base.1)),
        }
    }

    #[test]
    fn test_zero_height_line_is_a_path_scaled_to_the_frame() -> Result<(), Box<dyn Error>> {
        // a 20-wide natural line stretched to a 40-wide frame at (10, 5)
        let line = bezier(&[(1, &[(0.0, 0.0)]), (2, &[(20.0, 0.0)])], (20.0, 0.0));

        let svg = render_shape(&geometry(10.0, 5.0, 40.0, 0.0, 0.0), Some(&line), None, Some(&stroke(2.0)), None).0;

        assert!(svg.starts_with(r#"<path d="M10 5 L50 5" fill="none" stroke="#), "{svg}");
        Ok(())
    }

    #[test]
    fn test_bezier_curve_is_traced_and_closed() -> Result<(), Box<dyn Error>> {
        let blob = bezier(&[(1, &[(0.0, 0.0)]), (4, &[(1.0, 0.0), (2.0, 1.0), (2.0, 2.0)]), (5, &[])], (2.0, 2.0));

        assert_eq!(outline_d(&blob, 2.0, 2.0)?, "M0 0 C1 0 2 1 2 2 Z");
        Ok(())
    }

    #[test]
    fn test_flipped_outline_is_mirrored_about_its_centre() -> Result<(), Box<dyn Error>> {
        let mut line = bezier(&[(1, &[(0.0, 0.0)]), (2, &[(10.0, 0.0)])], (10.0, 0.0));
        line.horizontal_flip = Some(true);

        let svg = render_shape(&geometry(0.0, 0.0, 10.0, 0.0, 0.0), Some(&line), None, None, None).0;

        assert_eq!(attribute(&svg, "transform")?, "translate(5 0) scale(-1 1) translate(-5 -0)");
        Ok(())
    }

    #[test]
    fn test_rounded_rectangle_radius_is_capped_at_half_the_short_side() -> Result<(), Box<dyn Error>> {
        let rounded = schema::tsd::PathSourceArchive {
            scalar_path_source: Some(schema::tsd::ScalarPathSourceArchive { r#type: Some(0), scalar: Some(30.0), ..Default::default() }),
            ..Default::default()
        };

        let svg = render_shape(&geometry(0.0, 0.0, 100.0, 40.0, 0.0), Some(&rounded), None, None, None).0;

        assert_eq!((attribute(&svg, "rx")?, attribute(&svg, "ry")?), ("20", "20"));
        Ok(())
    }

    #[test]
    fn test_right_arrow_has_its_head_length_and_stem_edge() -> Result<(), Box<dyn Error>> {
        let d = outline_d(&point_source(PointKind::KTsdRightSingleArrow, 40.0, 0.25), 200.0, 120.0)?;

        assert_eq!(d, "M0 30 L160 30 L160 0 L200 60 L160 120 L160 90 L0 90 Z");
        Ok(())
    }

    #[test]
    fn test_left_arrow_is_the_right_arrow_mirrored() -> Result<(), Box<dyn Error>> {
        let d = outline_d(&point_source(PointKind::KTsdLeftSingleArrow, 40.0, 0.25), 200.0, 120.0)?;

        assert_eq!(d, "M200 30 L40 30 L40 0 L0 60 L40 120 L40 90 L200 90 Z");
        Ok(())
    }

    #[test]
    fn test_double_arrow_has_a_head_at_each_end() -> Result<(), Box<dyn Error>> {
        let d = outline_d(&point_source(PointKind::KTsdDoubleArrow, 40.0, 0.25), 200.0, 120.0)?;

        assert_eq!(d, "M0 60 L40 0 L40 30 L160 30 L160 0 L200 60 L160 120 L160 90 L40 90 L40 120 Z");
        Ok(())
    }

    #[test]
    fn test_star_sits_on_the_inscribed_ellipse_without_filling_the_frame() -> Result<(), Box<dyn Error>> {
        let points = polygon_points(&outline_d(&point_source(PointKind::KTsdStar, 5.0, 0.4), 200.0, 120.0)?)?;

        assert_eq!(points.len(), 10, "{points:?}");
        assert!(close(points[0], (100.0, 0.0)), "first ray straight up: {points:?}");
        assert!(close(points[5], (100.0, 84.0)), "inner corner at 0.4 of the radius: {points:?}");
        // the lower rays stop short of the frame's bottom, as in Keynote
        let lowest = points.iter().map(|p| p.1).fold(0.0, f32::max);
        assert!((lowest - 108.541).abs() < 1e-2, "lowest {lowest} of {points:?}");
        Ok(())
    }

    #[test]
    fn test_plus_has_bars_of_the_given_width_and_height() -> Result<(), Box<dyn Error>> {
        let d = outline_d(&point_source(PointKind::KTsdPlus, 60.0, 20.0), 200.0, 120.0)?;

        assert_eq!(d, "M70 0 L130 0 L130 50 L200 50 L200 70 L130 70 L130 120 L70 120 L70 70 L0 70 L0 50 L70 50 Z");
        Ok(())
    }

    #[test]
    fn test_regular_polygon_has_scalar_sides() -> Result<(), Box<dyn Error>> {
        let source = scalar_source(ScalarKind::KTsdRegularPolygon, 4.0, (100.0, 100.0));

        let points = polygon_points(&outline_d(&source, 100.0, 100.0)?)?;

        let diamond = [(50.0, 0.0), (100.0, 50.0), (50.0, 100.0), (0.0, 50.0)];
        assert!(points.len() == 4 && points.iter().zip(diamond).all(|(p, q)| close(*p, q)), "{points:?}");
        Ok(())
    }

    #[test]
    fn test_chevron_is_scalar_heights_deep_and_scaled_to_the_frame() -> Result<(), Box<dyn Error>> {
        // natural 100×60, depth 0.25 × 60 = 15, doubled into a 200×120 frame
        let d = outline_d(&scalar_source(ScalarKind::KTsdChevron, 0.25, (100.0, 60.0)), 200.0, 120.0)?;

        assert_eq!(d, "M0 0 L170 0 L200 60 L170 120 L0 120 L30 60 Z");
        Ok(())
    }

    #[test]
    fn test_callout_tail_is_spliced_into_the_outline() -> Result<(), Box<dyn Error>> {
        let d = outline_d(&callout((100.0, 200.0), 0.0, false), 200.0, 120.0)?;

        // the bottom edge gives way to the tail, ±10 about the axis
        assert_eq!(d, "M90 120 L0 120 L0 0 L200 0 L200 120 L110 120 L100 200 Z");
        Ok(())
    }

    #[test]
    fn test_centred_callout_tail_runs_from_the_frame_centre() -> Result<(), Box<dyn Error>> {
        // the tail's two sides where they leave the outline
        type Sides = ((f32, f32), (f32, f32));
        let base = |center_tail| -> Result<Sides, Box<dyn Error>> {
            let points = polygon_points(&outline_d(&callout((150.0, 200.0), 0.0, center_tail), 200.0, 120.0)?)?;
            match points.as_slice() {
                [first, .., side, tip] if close(*tip, (150.0, 200.0)) => Ok((*side, *first)),
                _ => Err(format!("no tail tip at the end of {points:?}").into()),
            }
        };

        // off the nearest edge: straight up from the tip
        let (a, b) = base(false)?;
        assert!(close(a, (160.0, 120.0)) && close(b, (140.0, 120.0)), "{a:?} {b:?}");
        // from the centre: its axis meets the edge at x ≈ 121.4, the sides
        // ±10 across the axis there
        let (a, b) = base(true)?;
        assert!(close(a, (131.619, 120.0)) && close(b, (110.344, 120.0)), "{a:?} {b:?}");
        Ok(())
    }

    #[test]
    fn test_callout_with_its_tip_inside_is_a_rounded_rectangle() -> Result<(), Box<dyn Error>> {
        let points = polygon_points(&outline_d(&callout((100.0, 60.0), 10.0, false), 200.0, 120.0)?)?;

        assert_eq!(points.len(), 36, "four corners of 9 points: {points:?}");
        assert!(close(points[0], (190.0, 0.0)) && close(points[8], (200.0, 10.0)), "{points:?}");
        Ok(())
    }

    #[test]
    fn test_editable_path_is_traced_node_to_node() -> Result<(), Box<dyn Error>> {
        use schema::tsd::editable_bezier_path_source_archive::{Node, Subpath};
        let node = |at: (f32, f32), inward: (f32, f32), outward: (f32, f32)| Node {
            in_control_point: schema::tsp::Point { x: inward.0, y: inward.1 },
            node_point: schema::tsp::Point { x: at.0, y: at.1 },
            out_control_point: schema::tsp::Point { x: outward.0, y: outward.1 },
            r#type: 1,
        };
        let sharp = |at| node(at, at, at);
        let source = schema::tsd::PathSourceArchive {
            editable_bezier_path_source: Some(schema::tsd::EditableBezierPathSourceArchive {
                subpaths: vec![
                    Subpath { nodes: vec![sharp((0.0, 0.0)), node((100.0, 0.0), (100.0, 0.0), (100.0, 50.0)), sharp((50.0, 100.0))], closed: true },
                    Subpath { nodes: vec![sharp((0.0, 90.0)), sharp((10.0, 90.0))], closed: false },
                ],
                natural_size: Some(size(100.0, 100.0)),
            }),
            ..Default::default()
        };

        let d = outline_d(&source, 100.0, 100.0)?;

        assert_eq!(d, "M0 0 C0 0 100 0 100 0 C100 50 50 100 50 100 C50 100 0 0 0 0 Z M0 90 C0 90 10 90 10 90");
        Ok(())
    }

    #[test]
    fn test_inflection_adds_a_half_and_half_stop() -> Result<(), Box<dyn Error>> {
        let fill = gradient_fill(schema::tsd::GradientArchive {
            stops: vec![gradient_stop(0.0, 1.0, 0.0, Some(0.25)), gradient_stop(1.0, 0.0, 1.0, Some(0.5))],
            ..Default::default()
        });

        let svg = render_shape_rect(&geometry(0.0, 0.0, 10.0, 10.0, 0.0), Some(&fill), None, None);

        let stops = r#"<stop offset="0" stop-color="rgb(255,0,0)"/><stop offset="0.25" stop-color="rgb(128,0,128)"/><stop offset="1" stop-color="rgb(0,0,255)"/>"#;
        assert!(svg.contains(stops), "{svg}");
        Ok(())
    }

    #[test]
    fn test_linear_gradient_runs_between_its_transform_points() -> Result<(), Box<dyn Error>> {
        // base 100×60 doubled into the 200×120 box at (10, 20)
        let fill = gradient_fill(schema::tsd::GradientArchive {
            stops: vec![gradient_stop(0.0, 1.0, 0.0, None), gradient_stop(1.0, 0.0, 1.0, None)],
            transformgradient: Some(transform((25.0, 15.0), (75.0, 45.0), (100.0, 60.0))),
            ..Default::default()
        });

        let svg = render_shape_rect(&geometry(10.0, 20.0, 200.0, 120.0, 0.0), Some(&fill), None, None);

        assert!(svg.contains(r#"x1="60" y1="50" x2="160" y2="110""#), "{svg}");
        Ok(())
    }

    #[test]
    fn test_radial_gradient_is_centred_on_its_transform_start() -> Result<(), Box<dyn Error>> {
        let fill = gradient_fill(schema::tsd::GradientArchive {
            r#type: Some(schema::tsd::gradient_archive::GradientType::Radial as i32),
            stops: vec![gradient_stop(0.0, 1.0, 0.0, None), gradient_stop(1.0, 0.0, 1.0, None)],
            transformgradient: Some(transform((50.0, 30.0), (80.0, 70.0), (200.0, 120.0))),
            ..Default::default()
        });

        let svg = render_shape_rect(&geometry(0.0, 0.0, 200.0, 120.0, 0.0), Some(&fill), None, None);

        assert!(svg.contains(r#"cx="50" cy="30" r="50""#), "{svg}");
        Ok(())
    }

    #[test]
    fn test_gradient_angle_wins_over_its_transform() -> Result<(), Box<dyn Error>> {
        let fill = gradient_fill(schema::tsd::GradientArchive {
            stops: vec![gradient_stop(0.0, 1.0, 0.0, None), gradient_stop(1.0, 0.0, 1.0, None)],
            anglegradient: Some(schema::tsd::AngleGradientArchive { gradientangle: Some(0.0) }),
            transformgradient: Some(transform((25.0, 15.0), (75.0, 45.0), (200.0, 120.0))),
            ..Default::default()
        });

        let svg = render_shape_rect(&geometry(0.0, 0.0, 200.0, 120.0, 0.0), Some(&fill), None, None);

        assert!(svg.contains(r#"x1="0" y1="60" x2="200" y2="60""#), "{svg}");
        Ok(())
    }

    #[test]
    fn test_patterned_stroke_dashes_in_stroke_widths() -> Result<(), Box<dyn Error>> {
        let dashed = schema::tsd::StrokeArchive {
            pattern: Some(schema::tsd::StrokePatternArchive {
                r#type: Some(schema::tsd::stroke_pattern_archive::StrokePatternType::TsdPattern as i32),
                count: Some(2),
                pattern: vec![4.0, 3.0, 0.0, 0.0],
                ..Default::default()
            }),
            ..stroke(2.0)
        };

        let svg = render_shape_rect(&geometry(0.0, 0.0, 10.0, 10.0, 0.0), None, Some(&dashed), None);

        assert_eq!(attribute(&svg, "stroke-dasharray")?, "8 6");
        Ok(())
    }

    #[test]
    fn test_unoutlined_shape_is_a_rect_at_its_position_and_size() -> Result<(), Box<dyn Error>> {
        let svg = render_shape_rect(&geometry(10.0, 20.0, 100.0, 50.0, 0.0), None, None, None);

        let attributes = ["x", "y", "width", "height"].map(|name| attribute(&svg, name).unwrap_or_default());
        assert_eq!(attributes, ["10", "20", "100", "50"], "{svg}");
        Ok(())
    }

    #[test]
    fn test_rotation_turns_about_the_shape_centre() -> Result<(), Box<dyn Error>> {
        let svg = render_shape_rect(&geometry(0.0, 0.0, 100.0, 50.0, 45.0), None, None, None);

        assert_eq!(attribute(&svg, "transform")?, "rotate(45 50 25)");
        Ok(())
    }

    #[test]
    fn test_solid_fill_colour_is_applied() -> Result<(), Box<dyn Error>> {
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

        let svg = render_shape_rect(&geometry(0.0, 0.0, 10.0, 10.0, 0.0), Some(&fill), None, None);

        assert_eq!(attribute(&svg, "fill")?, "rgb(255,0,0)");
        Ok(())
    }

    #[test]
    fn test_see_through_fill_and_shape_opacity_are_kept() -> Result<(), Box<dyn Error>> {
        let fill = schema::tsd::FillArchive {
            color: Some(schema::tsp::Color { r: Some(1.0), g: Some(0.0), b: Some(0.0), a: Some(0.25), ..Default::default() }),
            ..Default::default()
        };

        let svg = render_shape_rect(&geometry(0.0, 0.0, 10.0, 10.0, 0.0), Some(&fill), None, Some(0.5));

        assert_eq!((attribute(&svg, "fill")?, attribute(&svg, "opacity")?), ("rgba(255,0,0,0.25)", "0.5"));
        Ok(())
    }

    #[test]
    fn test_linear_gradient_runs_along_its_angle_across_the_box() -> Result<(), Box<dyn Error>> {
        let stop = |fraction: f32, red: f32| schema::tsd::gradient_archive::GradientStop {
            color: Some(schema::tsp::Color { r: Some(red), g: Some(0.0), b: Some(0.0), ..Default::default() }),
            fraction: Some(fraction),
            ..Default::default()
        };
        let fill = gradient_fill(schema::tsd::GradientArchive {
            stops: vec![stop(0.0, 1.0), stop(1.0, 0.0)],
            // 270°: straight down the slide
            anglegradient: Some(schema::tsd::AngleGradientArchive { gradientangle: Some(3.0 * std::f32::consts::FRAC_PI_2) }),
            ..Default::default()
        });

        let svg = render_shape_rect(&geometry(10.0, 20.0, 100.0, 40.0, 0.0), Some(&fill), None, None);

        // top to bottom through the box's centre column
        let ends = ["x1", "y1", "x2", "y2"]
            .iter()
            .map(|name| Ok(attribute(&svg, name)?.parse::<f32>()?))
            .collect::<Result<Vec<f32>, Box<dyn Error>>>()?;
        assert!(ends.iter().zip([60.0, 20.0, 60.0, 60.0]).all(|(got, want)| (got - want).abs() < 1e-3), "{ends:?}");
        assert!(svg.contains(r#"<stop offset="0" stop-color="rgb(255,0,0)"/><stop offset="1" stop-color="rgb(0,0,0)"/>"#), "{svg}");
        assert!(attribute(&svg, "fill")?.starts_with("url(#g"), "{svg}");
        Ok(())
    }

    #[test]
    fn test_shape_without_fill_is_explicitly_unfilled() -> Result<(), Box<dyn Error>> {
        // Not merely "no fill attribute": SVG defaults an omitted fill to
        // black, which would paint a solid box over every text placeholder.
        let svg = render_shape_rect(&geometry(0.0, 0.0, 10.0, 10.0, 0.0), None, None, None);

        assert_eq!(attribute(&svg, "fill")?, "none");
        Ok(())
    }

    #[test]
    fn test_fill_without_solid_colour_is_explicitly_unfilled() -> Result<(), Box<dyn Error>> {
        // A gradient or image fill: recognized as a fill, but with no solid
        // colour this renderer can use — still must not fall back to black.
        let fill = schema::tsd::FillArchive::default();

        let svg = render_shape_rect(&geometry(0.0, 0.0, 10.0, 10.0, 0.0), Some(&fill), None, None);

        assert_eq!(attribute(&svg, "fill")?, "none");
        Ok(())
    }

    #[test]
    fn test_empty_stroke_pattern_draws_no_stroke() -> Result<(), Box<dyn Error>> {
        let stroke = schema::tsd::StrokeArchive {
            color: Some(schema::tsp::Color::default()),
            pattern: Some(schema::tsd::StrokePatternArchive {
                r#type: Some(schema::tsd::stroke_pattern_archive::StrokePatternType::TsdEmptyPattern as i32),
                ..Default::default()
            }),
            ..Default::default()
        };

        let svg = render_shape_rect(&schema::tsd::GeometryArchive::default(), None, Some(&stroke), None);

        assert!(!svg.contains("stroke="), "{svg}");
        Ok(())
    }
}
