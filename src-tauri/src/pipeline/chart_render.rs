use crate::pipeline::PipelineError;
use charming::component::{Axis, Grid};
use charming::element::{AreaStyle, AxisLabel, AxisLine, AxisTick, Color, LineStyle, SplitLine};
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
    /// A value axis from 0 to the data maximum in this many equal steps.
    pub value_steps: Option<u32>,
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
        if let Some(steps) = style.value_steps {
            let max = spec.series.iter().flat_map(|(_, v)| v).fold(0.0f64, |m, v| m.max(*v));
            if max > 0.0 {
                // shortcut: the axis ends at the data maximum; Keynote may
                // round it up for some data — revisit when a deck shows it.
                y_axis = y_axis.min(0).max(max).interval(max / steps as f64);
            }
        }
        chart = chart.x_axis(x_axis).y_axis(y_axis);
    }
    // Keynote states its gaps relative to bar width; charming wants the bar
    // width itself, so solve one category = n bars + (n-1) bar gaps + one set gap.
    let bar_layout = match (style.bar_gaps, style.plot_insets) {
        (Some((bar_gap, set_gap)), Some([left, _, right, _])) if !spec.categories.is_empty() => {
            let category = (width as f64 - left - right) / spec.categories.len() as f64;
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
mod tests {
    use super::*;
    use image::ImageDecoder;

    #[test]
    fn render_chart_png_produces_a_decodable_png_for_a_bar_chart() {
        let spec = ChartSpec {
            kind: ChartKind::Bar,
            categories: vec!["Q1".into(), "Q2".into()],
            series: vec![("Выручка".into(), vec![10.0, 20.0])],
            style: ChartStyle::default(),
        };

        let png_bytes = render_chart_png(&spec, 400, 300).expect("bar chart should render");

        let decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(&png_bytes)).unwrap();
        assert_eq!(decoder.dimensions(), (400, 300));
    }

    #[test]
    fn render_chart_png_produces_a_decodable_png_for_every_chart_kind() {
        for kind in [ChartKind::Bar, ChartKind::Line, ChartKind::Pie, ChartKind::Scatter, ChartKind::Area] {
            let spec = ChartSpec {
                kind,
                categories: vec!["A".into(), "B".into()],
                series: vec![("s1".into(), vec![1.0, 2.0])],
                style: ChartStyle::default(),
            };
            assert!(render_chart_png(&spec, 100, 100).is_ok());
        }
    }

    #[test]
    fn render_chart_png_honours_a_keynote_style() {
        let spec = ChartSpec {
            kind: ChartKind::Bar,
            categories: vec!["A".into(), "B".into()],
            series: vec![("s1".into(), vec![1.0, 2.0])],
            style: ChartStyle {
                palette: vec!["#ff0000".into()],
                label_font: Some((20.0, "Helvetica Neue".into())),
                plot_insets: Some([40.0, 10.0, 10.0, 30.0]),
                bar_gaps: Some((10.0, 40.0)),
                value_steps: Some(4),
            },
        };

        let png = render_chart_png(&spec, 200, 140).expect("styled chart should render");

        let image = image::load_from_memory(&png).unwrap().to_rgba8();
        // the taller bar fills the plot to its top inset, in the palette color
        let red = image.pixels().filter(|p| p.0[0] > 200 && p.0[1] < 60 && p.0[2] < 60).count();
        assert!(red > 0, "the palette color must reach the bars");
    }
}
