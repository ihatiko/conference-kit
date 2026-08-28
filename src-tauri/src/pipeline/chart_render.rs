use crate::pipeline::PipelineError;
use charming::component::Axis;
use charming::element::AreaStyle;
use charming::series::{Bar, Line, Pie, Scatter};
use charming::{Chart, ImageFormat, ImageRenderer};

/// Chart type, independent of the source format (pptx OOXML vs. Keynote
/// TSCH protobuf) that produced the underlying data.
// Only `Bar` is constructed today (chart_overlay.rs); the rest exist for
// the Keynote TSCH chart extractor landing in a later task.
#[allow(dead_code)]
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
}

/// Builds a `charming::Chart` from `spec` and rasterizes it to PNG bytes of
/// exactly `width` x `height` pixels.
pub fn render_chart_png(spec: &ChartSpec, width: u32, height: u32) -> Result<Vec<u8>, PipelineError> {
    let mut chart = Chart::new();
    if !matches!(spec.kind, ChartKind::Pie) {
        // The original chart_overlay.rs Bar-only path always set both axes;
        // preserved here for behavior parity across all cartesian kinds.
        chart = chart
            .x_axis(Axis::new().data(spec.categories.clone()))
            .y_axis(Axis::new());
    }
    for (name, values) in &spec.series {
        // An empty series name (the pptx bar-chart path doesn't carry one)
        // is left unset rather than serialized as an empty legend label,
        // matching the original chart_overlay.rs behavior exactly.
        let name = if name.is_empty() { None } else { Some(name.as_str()) };
        chart = match spec.kind {
            ChartKind::Bar => {
                let mut s = Bar::new().data(values.clone());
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
        .map_err(|e| PipelineError::PptxConversionFailed(format!("chart render failed: {e}")))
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
            };
            assert!(render_chart_png(&spec, 100, 100).is_ok());
        }
    }
}
