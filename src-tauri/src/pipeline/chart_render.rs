use crate::pipeline::PipelineError;
use charming::component::{Axis, Grid};
use charming::element::{AreaStyle, AxisLabel, AxisLine, AxisTick, AxisType, Color, LineStyle, SplitLine};
use charming::series::{Bar, Line, Pie, Scatter};
use charming::{Chart, ImageFormat, ImageRenderer};

/// Chart type, independent of the source format (pptx OOXML vs. Keynote
/// TSCH protobuf) that produced the underlying data.
pub enum ChartKind {
    Bar,
    Line,
    Pie,
    Scatter,
    Area,
}

/// Source-independent chart data: a shared set of x-axis categories plus
/// one or more named series of values. `Pie` charts use only the first
/// series, pairing each value with its matching category as (value, label).
pub struct ChartSpec {
    pub kind: ChartKind,
    pub categories: Vec<String>,
    pub series: Vec<(String, Vec<f64>)>,
    pub style: ChartStyle,
}

/// How the source draws the chart. The default leaves every choice to
/// charming, which is what the pptx overlay path wants.
#[derive(Default)]
pub struct ChartStyle {
    /// CSS colors cycled over series (pie: over slices); empty keeps
    /// charming's palette.
    pub palette: Vec<String>,
    /// Axis label size in px and font family.
    pub label_font: Option<(f64, String)>,
    /// Plot-area insets in px (left, top, right, bottom): the plot fills
    /// the image minus these, and axis labels sit inside them.
    pub plot_insets: Option<[f64; 4]>,
    /// Gaps in percent of a bar's width: between the bars of one category,
    /// and around each category's group (Keynote's inter-bar / inter-set gap).
    pub bar_gaps: Option<(f64, f64)>,
    /// Keynote's value axis; `None` leaves the range to charming.
    pub value_axis: Option<ValueAxis>,
}

/// A Keynote value axis: its step count and the bounds the user fixed.
pub struct ValueAxis {
    pub steps: u32,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// A log scale: decades, with charming's own range.
    pub log: bool,
}

/// Share of the axis maximum the data spread must exceed for Keynote to
/// start the axis at zero rather than float it near the data.
const KEYNOTE_ZERO_SPREAD: f64 = 0.165;

/// Keynote's automatic value axis as (min, max, step) — see
/// docs/superpowers/specs/2026-12-04-keynote-chart-axes-design.md;
/// `None` without finite data.
fn keynote_value_range(values: impl Iterator<Item = f64>, axis: &ValueAxis) -> Option<(f64, f64, f64)> {
    let (lo, hi) = values
        .filter(|v| v.is_finite())
        .fold(None, |r, v| Some(r.map_or((v, v), |(lo, hi): (f64, f64)| (lo.min(v), hi.max(v)))))?;
    let spread = hi - lo;
    let zero = |bound: f64| spread == 0.0 || spread > KEYNOTE_ZERO_SPREAD * bound.abs();
    let mut max = axis.max.unwrap_or_else(|| match round_up(hi, spread) {
        max if max < 0.0 && zero(max) => 0.0,
        max => max,
    });
    let mut min = axis.min.unwrap_or_else(|| match round_down(lo, spread) {
        min if min > 0.0 && zero(max) => 0.0,
        min => min,
    });
    match (axis.min, axis.max) {
        (Some(_), None) if min >= max => max = min + spread.min(10.0),
        (None, Some(_)) if max <= min => min = max - spread.min(10.0),
        _ => {}
    }
    if max <= min {
        return Some((min, min + f64::from(axis.steps), 1.0));
    }
    let n = f64::from(axis.steps);
    let step = match (axis.min, axis.max) {
        // across zero the larger side gets the steps; the other ends on a whole one
        (None, None) if min <= 0.0 && max >= 0.0 && max >= -min => {
            let step = max / n;
            min = (min / step).floor() * step;
            step
        }
        (None, None) if min <= 0.0 && max >= 0.0 => {
            let step = -min / n;
            max = (max / step).ceil() * step;
            step
        }
        _ => (max - min) / n,
    };
    Some((min, max, step))
}

/// Keynote's rounding unit for `v` >= 0 against the data spread.
fn round_unit(v: f64, spread: f64) -> f64 {
    let r = spread.abs().min(v);
    let p = if r.is_normal() { 10f64.powf(r.log10().floor()) } else { 1.0 };
    let d = match (r / p).trunc() {
        m if m < 2.0 => 5.0,
        m if m < 5.0 => 2.0,
        _ => 1.0,
    };
    if p > v / d { p / d } else { p }
}

/// Up to a whole unit; a whole value stays.
fn round_up(v: f64, spread: f64) -> f64 {
    if v < 0.0 {
        return -round_down(-v, spread);
    }
    let unit = round_unit(v, spread);
    let whole = v - v % unit;
    (if whole < v { whole + unit } else { v }).max(0.0)
}

/// Down to a whole unit; a whole value drops one more, leaving room below
/// the lowest bar. Below 1 the check counts units, as Keynote does, so float
/// remainders decide the same way.
fn round_down(v: f64, spread: f64) -> f64 {
    if v < 0.0 {
        return -round_up(-v, spread);
    }
    let unit = round_unit(v, spread);
    let whole = v - v % unit;
    let exact = if unit < 1.0 { (whole / unit).trunc() >= (v / unit).trunc() } else { whole >= v };
    (if exact { whole - unit } else { whole }).max(0.0)
}

/// Builds a `charming::Chart` from `spec` and rasterizes it to PNG bytes of
/// exactly `width` x `height` pixels.
pub fn render_chart_png(spec: &ChartSpec, width: u32, height: u32) -> Result<Vec<u8>, PipelineError> {
    let style = &spec.style;
    let mut chart = Chart::new();
    if !style.palette.is_empty() {
        chart = chart.color(style.palette.iter().map(|c| Color::from(c.as_str())).collect());
    }
    if let Some([left, top, right, bottom]) = style.plot_insets {
        chart = chart.grid(Grid::new().left(left).top(top).right(right).bottom(bottom));
    }
    if !matches!(spec.kind, ChartKind::Pie) {
        // The original chart_overlay.rs Bar-only path always set both axes;
        // preserved here for behavior parity across all cartesian kinds.
        let mut x_axis = Axis::new().data(spec.categories.clone());
        let mut y_axis = Axis::new();
        if let Some((size, family)) = &style.label_font {
            let label = AxisLabel::new().font_size(*size).font_family(family.as_str()).color("#000000");
            x_axis = x_axis.axis_label(label.clone()).axis_tick(AxisTick::new().show(false));
            y_axis = y_axis
                .axis_label(label)
                .axis_line(AxisLine::new().show(true))
                .split_line(SplitLine::new().line_style(LineStyle::new().color("#c0c0c0")));
        }
        if let Some(axis) = &style.value_axis {
            if axis.log {
                y_axis = y_axis.type_(AxisType::Log);
            } else if let Some((min, max, step)) =
                keynote_value_range(spec.series.iter().flat_map(|(_, v)| v.iter().copied()), axis)
            {
                y_axis = y_axis.min(min).max(max).interval(step);
            }
        }
        chart = chart.x_axis(x_axis).y_axis(y_axis);
    }
    // Keynote states its gaps relative to bar width; charming wants the bar
    // width itself, so solve one category = n bars + (n-1) bar gaps + one set gap.
    #[allow(clippy::cast_precision_loss, reason = "a chart has far fewer than 2^52 categories or series")]
    let bar_layout = match (style.bar_gaps, style.plot_insets) {
        (Some((bar_gap, set_gap)), Some([left, _, right, _])) if !spec.categories.is_empty() => {
            let category = (f64::from(width) - left - right) / spec.categories.len() as f64;
            let n = spec.series.len().max(1) as f64;
            let bar_width = category / (n + (n - 1.0) * bar_gap / 100.0 + set_gap / 100.0);
            Some((bar_width, format!("{bar_gap}%")))
        }
        _ => None,
    };
    for (name, values) in &spec.series {
        // An empty series name (the pptx bar-chart path doesn't carry one)
        // is left unset rather than serialized as an empty legend label,
        // matching the original chart_overlay.rs behavior exactly.
        let name = if name.is_empty() { None } else { Some(name.as_str()) };
        chart = match spec.kind {
            ChartKind::Bar => {
                let mut s = Bar::new().data(values.clone());
                if let Some((bar_width, bar_gap)) = &bar_layout {
                    s = s.bar_width(*bar_width).bar_gap(bar_gap.as_str());
                }
                if let Some(name) = name {
                    s = s.name(name);
                }
                chart.series(s)
            }
            ChartKind::Line => {
                let mut s = Line::new().data(values.clone());
                if let Some(name) = name {
                    s = s.name(name);
                }
                chart.series(s)
            }
            ChartKind::Area => {
                let mut s = Line::new().area_style(AreaStyle::new()).data(values.clone());
                if let Some(name) = name {
                    s = s.name(name);
                }
                chart.series(s)
            }
            ChartKind::Scatter => {
                let mut s = Scatter::new().data(values.clone());
                if let Some(name) = name {
                    s = s.name(name);
                }
                chart.series(s)
            }
            ChartKind::Pie => {
                let mut s = Pie::new().data(
                    spec.categories
                        .iter()
                        .zip(values.iter())
                        .map(|(cat, val)| (*val, cat.clone()))
                        .collect::<Vec<_>>(),
                );
                if let Some(name) = name {
                    s = s.name(name);
                }
                chart.series(s)
            }
        };
    }

    let mut renderer = ImageRenderer::new(width, height);
    renderer
        .render_format(ImageFormat::Png, &chart)
        .map_err(|e| PipelineError::ChartRenderFailed(e.to_string()))
}

#[cfg(test)]
#[allow(clippy::unnecessary_wraps, reason = "rust-testing: every test returns Result, even one with nothing to propagate")]
mod tests {
    use super::*;
    use image::ImageDecoder;

    #[test]
    fn test_render_chart_png_produces_a_decodable_png_for_a_bar_chart() -> Result<(), Box<dyn std::error::Error>> {
        let spec = ChartSpec {
            kind: ChartKind::Bar,
            categories: vec!["Q1".into(), "Q2".into()],
            series: vec![("Выручка".into(), vec![10.0, 20.0])],
            style: ChartStyle::default(),
        };

        let png_bytes = render_chart_png(&spec, 400, 300)?;

        let decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(&png_bytes))?;
        assert_eq!(decoder.dimensions(), (400, 300));
        Ok(())
    }

    #[test]
    fn test_render_chart_png_produces_a_decodable_png_for_every_chart_kind() -> Result<(), Box<dyn std::error::Error>> {
        for kind in [ChartKind::Bar, ChartKind::Line, ChartKind::Pie, ChartKind::Scatter, ChartKind::Area] {
            let spec = ChartSpec {
                kind,
                categories: vec!["A".into(), "B".into()],
                series: vec![("s1".into(), vec![1.0, 2.0])],
                style: ChartStyle::default(),
            };
            render_chart_png(&spec, 100, 100)?;
        }
        Ok(())
    }

    #[test]
    fn test_render_chart_png_honours_a_keynote_style() -> Result<(), Box<dyn std::error::Error>> {
        let spec = ChartSpec {
            kind: ChartKind::Bar,
            categories: vec!["A".into(), "B".into()],
            series: vec![("s1".into(), vec![1.0, 2.0])],
            style: ChartStyle {
                palette: vec!["#ff0000".into()],
                label_font: Some((20.0, "Helvetica Neue".into())),
                plot_insets: Some([40.0, 10.0, 10.0, 30.0]),
                bar_gaps: Some((10.0, 40.0)),
                value_axis: Some(ValueAxis { steps: 4, min: None, max: None, log: false }),
            },
        };

        let png = render_chart_png(&spec, 200, 140)?;

        let image = image::load_from_memory(&png)?.to_rgba8();
        // the taller bar fills the plot to its top inset, in the palette color
        let red = image.pixels().filter(|p| p.0[0] > 200 && p.0[1] < 60 && p.0[2] < 60).count();
        assert!(red > 0, "the palette color must reach the bars, got {red} red pixels");
        Ok(())
    }

    fn axis(min: Option<f64>, max: Option<f64>) -> ValueAxis {
        ValueAxis { steps: 4, min, max, log: false }
    }

    /// Each case is a two-bar column chart Keynote 14 exported to PDF, with
    /// the axis labels it printed.
    #[test]
    fn test_keynote_value_range_matches_keynote_exports() -> Result<(), Box<dyn std::error::Error>> {
        let cases: &[([f64; 2], [f64; 3])] = &[
            ([37.0, 20.0], [0.0, 38.0, 9.5]),
            ([37.0, 0.0], [0.0, 40.0, 10.0]),
            ([37.0, 30.0], [0.0, 37.0, 9.25]),
            ([37.0, 28.0], [0.0, 37.0, 9.25]),
            ([37.0, 27.0], [0.0, 38.0, 9.5]),
            ([37.0, 17.0], [0.0, 40.0, 10.0]),
            ([37.0, 37.0], [0.0, 37.0, 9.25]),
            ([37.0, 35.0], [34.0, 37.0, 0.75]),
            ([37.0, 36.0], [35.0, 37.0, 0.5]),
            ([82.0, 10.0], [0.0, 90.0, 22.5]),
            ([83.0, 71.0], [70.0, 90.0, 5.0]),
            ([83.0, 80.0], [79.0, 83.0, 1.0]),
            ([7.3, 2.0], [0.0, 8.0, 2.0]),
            ([1234.0, 500.0], [0.0, 1300.0, 325.0]),
            ([1234.0, 1200.0], [1190.0, 1240.0, 12.5]),
            ([0.42, 0.1], [0.0, 0.5, 0.125]),
            ([101.0, 50.0], [0.0, 110.0, 27.5]),
            ([5.0, 3.0], [0.0, 5.0, 1.25]),
            ([19.0, 4.0], [0.0, 20.0, 5.0]),
            ([610.0, 100.0], [0.0, 700.0, 175.0]),
            ([-3.0, 70.0], [-17.5, 70.0, 17.5]),
            ([-30.0, 7.0], [-30.0, 7.5, 7.5]),
            ([-80.0, 20.0], [-80.0, 20.0, 20.0]),
            ([-12.0, -45.0], [-50.0, 0.0, 12.5]),
        ];
        for (data, expected) in cases {
            let (min, max, step) = keynote_value_range(data.iter().copied(), &axis(None, None))
                .ok_or_else(|| format!("{data:?}: no value range"))?;
            let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
            assert!(
                close(min, expected[0]) && close(max, expected[1]) && close(step, expected[2]),
                "{data:?}: got {:?}, Keynote shows {expected:?}",
                (min, max, step)
            );
        }
        Ok(())
    }

    #[test]
    fn test_keynote_value_range_takes_user_bounds_and_steps() -> Result<(), Box<dyn std::error::Error>> {
        let values = || [37.0, 20.0].into_iter();
        assert_eq!(keynote_value_range(values(), &axis(Some(10.0), Some(50.0))), Some((10.0, 50.0, 10.0)));
        assert_eq!(keynote_value_range(values(), &axis(None, Some(60.0))), Some((0.0, 60.0, 15.0)));
        // a user minimum past the data puts the maximum just above it
        assert_eq!(keynote_value_range(values(), &axis(Some(40.0), None)), Some((40.0, 50.0, 2.5)));
        let five = ValueAxis { steps: 5, ..axis(None, None) };
        assert_eq!(keynote_value_range(values(), &five), Some((0.0, 38.0, 7.6)));
        assert_eq!(keynote_value_range([0.0, 0.0].into_iter(), &axis(None, None)), Some((0.0, 4.0, 1.0)));
        assert_eq!(keynote_value_range([f64::NAN].into_iter(), &axis(None, None)), None);
        Ok(())
    }
}
