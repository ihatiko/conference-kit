use crate::pipeline::chart_render::{ChartKind, ChartSpec, ChartStyle, ValueAxis};
use super::shapes::css_color;
use crate::pipeline::keynote_native::schema;
use schema::tsch::generated;

/// Reads a `TSCH.ChartArchive`/`TSCH.ChartGridArchive` pair into a
/// source-agnostic `ChartSpec`. `grid` is simply `chart.grid` — a directly
/// embedded message (`optional .TSCH.ChartGridArchive grid = 7`), not a
/// `TSP.Reference` needing resolution — and is passed separately only so the
/// borrow stays explicit.
pub fn extract_chart_spec(chart: &schema::tsch::ChartArchive, grid: &schema::tsch::ChartGridArchive) -> ChartSpec {
    let value = |row: usize, col: usize| {
        grid.grid_row
            .get(row)
            .and_then(|r| r.value.get(col))
            .and_then(|v| v.numeric_value)
            .unwrap_or(0.0)
    };
    let by_row = chart.series_direction == Some(schema::tsch::SeriesDirection::ByRow as i32);
    // By row: each data row is a series plotted across the column names.
    // Otherwise (by column, Keynote's default) the axes swap.
    let (categories, series_names) =
        if by_row { (&grid.column_name, &grid.row_name) } else { (&grid.row_name, &grid.column_name) };
    let series = series_names
        .iter()
        .enumerate()
        .map(|(s, name)| {
            let values = (0..categories.len())
                .map(|c| if by_row { value(s, c) } else { value(c, s) })
                .collect();
            (name.clone(), values)
        })
        .collect();
    let categories = categories.clone();

    ChartSpec { kind: map_chart_kind(chart), categories, series, style: ChartStyle::default() }
}

/// Maps `TSCH.ChartType` (see `TSCHArchives.Common.proto`) to the
/// source-agnostic `ChartKind`. Column and bar variants (including stacked,
/// multi-data, and bubble) render as `Bar`; `Mixed`/`TwoAxis` combine
/// multiple chart kinds in one plot with no single equivalent, so they also
/// fall back to `Bar`; `Undefined` falls back to `Bar` too.
fn map_chart_kind(chart: &schema::tsch::ChartArchive) -> ChartKind {
    use schema::tsch::ChartType;

    let chart_type = chart.chart_type.and_then(|value| ChartType::try_from(value).ok());

    match chart_type {
        Some(ChartType::LineChartType2D | ChartType::LineChartType3D) => ChartKind::Line,
        Some(ChartType::AreaChartType2D | ChartType::AreaChartType3D | ChartType::StackedAreaChartType2D | ChartType::StackedAreaChartType3D) => {
            ChartKind::Area
        }
        Some(ChartType::PieChartType2D | ChartType::PieChartType3D) => ChartKind::Pie,
        Some(ChartType::ScatterChartType2D | ChartType::MultiDataScatterChartType2D) => ChartKind::Scatter,
        _ => ChartKind::Bar,
    }
}

/// The color Keynote paints a series of `kind` with: its fill, or for a
/// line its stroke; the series' default fill when the kind has none.
pub fn series_color(kind: &ChartKind, style: &generated::ChartSeriesStyleArchive) -> Option<String> {
    let fill = |f: &Option<schema::tsd::FillArchive>| f.as_ref()?.color.as_ref().map(css_color);
    match kind {
        ChartKind::Bar => fill(&style.tschchartseriescolumnfill),
        ChartKind::Area => fill(&style.tschchartseriesareafill),
        ChartKind::Pie => fill(&style.tschchartseriespiefill),
        ChartKind::Scatter => fill(&style.tschchartseriesscattersymbolfill),
        ChartKind::Line => style.tschchartserieslinestroke.as_ref()?.color.as_ref().map(css_color),
    }
    .or_else(|| fill(&style.tschchartseriesdefaultfill))
}

/// Keynote's inter-bar and inter-set gaps, in percent of a bar's width.
pub fn bar_gaps(style: &generated::ChartStyleArchive) -> Option<(f64, f64)> {
    Some((
        f64::from(style.tschchartinfodefaultinterbargap?),
        f64::from(style.tschchartinfodefaultintersetgap?),
    ))
}

/// Index into `ChartArchive.paragraph_styles` for the value axis' labels.
pub fn value_label_style_index(style: &generated::ChartAxisStyleArchive) -> Option<usize> {
    style
        .tschchartaxisvaluelabelparagraphstyleindex
        .or(style.tschchartaxisdefaultlabelparagraphstyleindex)
        .and_then(|i| usize::try_from(i).ok())
}

/// Keynote's value axis step count when the axis sets none.
const KEYNOTE_VALUE_STEPS: u32 = 4;
/// More steps than any real axis; a crafted count must not ask charming
/// for millions of gridlines.
const MAX_VALUE_STEPS: u32 = 100;
/// `tschchartaxisvaluescale` of a log axis (1 linear, 3 percent), from
/// `TSCharts`' `p_selectAxisClassForScale:`.
const LOG_SCALE: i32 = 2;

/// The value axis settings of a (resolved) axis non-style.
pub fn value_axis(props: &generated::ChartAxisNonStyleArchive) -> ValueAxis {
    let bound = |n: &Option<schema::tsch::ChartsNsNumberDoubleArchive>| {
        n.as_ref()?.number_archive.filter(|v| v.is_finite())
    };
    ValueAxis {
        steps: props
            .tschchartaxisvaluenumberofmajorgridlines
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| (1..=MAX_VALUE_STEPS).contains(n))
            .unwrap_or(KEYNOTE_VALUE_STEPS),
        min: bound(&props.tschchartaxisdefaultusermin),
        max: bound(&props.tschchartaxisdefaultusermax),
        log: props.tschchartaxisvaluescale == Some(LOG_SCALE),
    }
}

#[cfg(test)]
#[allow(clippy::unnecessary_wraps, reason = "team testing standard: every test returns Result, even one with no fallible step")]
mod tests {
    use super::*;

    fn grid_value(v: f64) -> schema::tsch::chart_grid_archive::grid_row::GridValue {
        schema::tsch::chart_grid_archive::grid_row::GridValue { numeric_value: Some(v), date_value: None }
    }

    #[test]
    fn test_extract_chart_spec_reads_row_names_as_categories_and_one_series_per_column() -> Result<(), Box<dyn std::error::Error>> {
        let grid = schema::tsch::ChartGridArchive {
            row_name: vec!["Q1".into(), "Q2".into()],
            column_name: vec!["Выручка".into(), "Прибыль".into()],
            grid_row: vec![
                schema::tsch::chart_grid_archive::GridRow { value: vec![grid_value(100.0), grid_value(20.0)] },
                schema::tsch::chart_grid_archive::GridRow { value: vec![grid_value(150.0), grid_value(30.0)] },
            ],
        };
        let chart = schema::tsch::ChartArchive::default(); // chart_type left default => Bar

        let spec = extract_chart_spec(&chart, &grid);

        assert_eq!(spec.categories, vec!["Q1", "Q2"]);
        assert_eq!(
            spec.series,
            vec![("Выручка".to_string(), vec![100.0, 150.0]), ("Прибыль".to_string(), vec![20.0, 30.0]),]
        );
        assert!(matches!(spec.kind, ChartKind::Bar));
        Ok(())
    }

    #[test]
    fn test_extract_chart_spec_reads_one_series_per_row_when_the_chart_is_grouped_by_row() -> Result<(), Box<dyn std::error::Error>> {
        let grid = schema::tsch::ChartGridArchive {
            row_name: vec!["2024".into(), "2025".into()],
            column_name: vec!["A".into(), "B".into(), "C".into()],
            grid_row: vec![
                schema::tsch::chart_grid_archive::GridRow { value: vec![grid_value(1.0), grid_value(2.0), grid_value(3.0)] },
                schema::tsch::chart_grid_archive::GridRow { value: vec![grid_value(4.0), grid_value(5.0), grid_value(6.0)] },
            ],
        };
        let chart = schema::tsch::ChartArchive {
            series_direction: Some(schema::tsch::SeriesDirection::ByRow as i32),
            ..Default::default()
        };

        let spec = extract_chart_spec(&chart, &grid);

        assert_eq!(spec.categories, vec!["A", "B", "C"]);
        assert_eq!(
            spec.series,
            vec![("2024".to_string(), vec![1.0, 2.0, 3.0]), ("2025".to_string(), vec![4.0, 5.0, 6.0])]
        );
        Ok(())
    }

    #[test]
    fn test_extract_chart_spec_handles_a_single_series_grid_the_same_way() -> Result<(), Box<dyn std::error::Error>> {
        let grid = schema::tsch::ChartGridArchive {
            row_name: vec!["A".into()],
            column_name: vec!["s1".into()],
            grid_row: vec![schema::tsch::chart_grid_archive::GridRow { value: vec![grid_value(5.0)] }],
        };

        let spec = extract_chart_spec(&schema::tsch::ChartArchive::default(), &grid);

        assert_eq!(spec.series, vec![("s1".to_string(), vec![5.0])]);
        Ok(())
    }

    #[test]
    fn test_extract_chart_spec_does_not_panic_when_a_row_is_missing_a_value_for_a_column() -> Result<(), Box<dyn std::error::Error>> {
        // More columns than a given row has values for (ragged grid_row).
        let grid = schema::tsch::ChartGridArchive {
            row_name: vec!["Q1".into()],
            column_name: vec!["s1".into(), "s2".into()],
            grid_row: vec![schema::tsch::chart_grid_archive::GridRow { value: vec![grid_value(1.0)] }],
        };

        let spec = extract_chart_spec(&schema::tsch::ChartArchive::default(), &grid);

        assert_eq!(spec.series, vec![("s1".to_string(), vec![1.0]), ("s2".to_string(), vec![0.0]),]);
        Ok(())
    }

    #[test]
    fn test_extract_chart_spec_does_not_panic_when_there_are_more_categories_than_columns() -> Result<(), Box<dyn std::error::Error>> {
        let grid = schema::tsch::ChartGridArchive {
            row_name: vec!["Q1".into(), "Q2".into(), "Q3".into()],
            column_name: vec!["s1".into()],
            grid_row: vec![
                schema::tsch::chart_grid_archive::GridRow { value: vec![grid_value(1.0)] },
                schema::tsch::chart_grid_archive::GridRow { value: vec![grid_value(2.0)] },
                schema::tsch::chart_grid_archive::GridRow { value: vec![grid_value(3.0)] },
            ],
        };

        let spec = extract_chart_spec(&schema::tsch::ChartArchive::default(), &grid);

        assert_eq!(spec.categories, vec!["Q1", "Q2", "Q3"]);
        assert_eq!(spec.series, vec![("s1".to_string(), vec![1.0, 2.0, 3.0])]);
        Ok(())
    }

    #[test]
    fn test_map_chart_kind_maps_line_area_pie_and_scatter_types() -> Result<(), Box<dyn std::error::Error>> {
        use schema::tsch::ChartType;

        let kind_for = |chart_type: ChartType| {
            let chart = schema::tsch::ChartArchive { chart_type: Some(chart_type as i32), ..Default::default() };
            extract_chart_spec(&chart, &schema::tsch::ChartGridArchive::default()).kind
        };

        assert!(matches!(kind_for(ChartType::LineChartType2D), ChartKind::Line));
        assert!(matches!(kind_for(ChartType::AreaChartType2D), ChartKind::Area));
        assert!(matches!(kind_for(ChartType::PieChartType2D), ChartKind::Pie));
        assert!(matches!(kind_for(ChartType::ScatterChartType2D), ChartKind::Scatter));
        assert!(matches!(kind_for(ChartType::ColumnChartType2D), ChartKind::Bar));
        Ok(())
    }

    fn fill(r: f32, g: f32, b: f32) -> schema::tsd::FillArchive {
        schema::tsd::FillArchive {
            color: Some(schema::tsp::Color { r: Some(r), g: Some(g), b: Some(b), ..Default::default() }),
            ..Default::default()
        }
    }

    #[test]
    fn test_series_color_takes_the_fill_for_the_chart_kind_and_falls_back_to_the_default() -> Result<(), Box<dyn std::error::Error>> {
        let style = generated::ChartSeriesStyleArchive {
            tschchartseriescolumnfill: Some(fill(1.0, 0.0, 0.0)),
            tschchartseriesdefaultfill: Some(fill(0.0, 0.0, 1.0)),
            ..Default::default()
        };

        assert_eq!(series_color(&ChartKind::Bar, &style).as_deref(), Some("rgb(255,0,0)"));
        assert_eq!(series_color(&ChartKind::Pie, &style).as_deref(), Some("rgb(0,0,255)"));
        Ok(())
    }

    #[test]
    fn test_value_label_style_index_prefers_the_value_axis_index() -> Result<(), Box<dyn std::error::Error>> {
        let style = generated::ChartAxisStyleArchive {
            tschchartaxisvaluelabelparagraphstyleindex: Some(5),
            tschchartaxisdefaultlabelparagraphstyleindex: Some(3),
            ..Default::default()
        };

        assert_eq!(value_label_style_index(&style), Some(5));
        Ok(())
    }

    #[test]
    fn test_value_axis_reads_steps_bounds_and_scale_and_defaults_to_four_steps() -> Result<(), Box<dyn std::error::Error>> {
        let number = |v: f64| Some(schema::tsch::ChartsNsNumberDoubleArchive { number_archive: Some(v) });
        let props = generated::ChartAxisNonStyleArchive {
            tschchartaxisvaluenumberofmajorgridlines: Some(5),
            tschchartaxisdefaultusermin: number(-10.0),
            tschchartaxisdefaultusermax: number(f64::INFINITY),
            tschchartaxisvaluescale: Some(LOG_SCALE),
            ..Default::default()
        };

        let axis = value_axis(&props);
        assert_eq!((axis.steps, axis.min, axis.max, axis.log), (5, Some(-10.0), None, true));

        let unset = value_axis(&generated::ChartAxisNonStyleArchive {
            tschchartaxisvaluenumberofmajorgridlines: Some(1_000_000),
            ..Default::default()
        });
        assert_eq!((unset.steps, unset.min, unset.max, unset.log), (KEYNOTE_VALUE_STEPS, None, None, false));
        Ok(())
    }
}
