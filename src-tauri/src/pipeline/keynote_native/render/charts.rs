use crate::pipeline::chart_render::{ChartKind, ChartSpec};
use crate::pipeline::keynote_native::schema;

/// Reads a `TSCH.ChartArchive`/`TSCH.ChartGridArchive` pair into a
/// source-agnostic `ChartSpec`. `grid` is the archive `chart.grid` resolves
/// to via its `TSP.Reference`; resolving that reference is the caller's job
/// (a later task wires this into the object-graph walk), not this function's.
// #[allow(dead_code)]: not called outside tests yet — Task 13 wires it into
// the conversion pipeline.
#[allow(dead_code)]
pub fn extract_chart_spec(chart: &schema::tsch::ChartArchive, grid: &schema::tsch::ChartGridArchive) -> ChartSpec {
    let categories = grid.row_name.clone();

    let series = grid
        .column_name
        .iter()
        .enumerate()
        .map(|(col_idx, name)| {
            let values = grid
                .grid_row
                .iter()
                .map(|row| row.value.get(col_idx).and_then(|v| v.numeric_value).unwrap_or(0.0))
                .collect();
            (name.clone(), values)
        })
        .collect();

    ChartSpec { kind: map_chart_kind(chart), categories, series }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn grid_value(v: f64) -> schema::tsch::chart_grid_archive::grid_row::GridValue {
        schema::tsch::chart_grid_archive::grid_row::GridValue { numeric_value: Some(v), date_value: None }
    }

    #[test]
    fn extract_chart_spec_reads_row_names_as_categories_and_one_series_per_column() {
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
    }

    #[test]
    fn extract_chart_spec_handles_a_single_series_grid_the_same_way() {
        let grid = schema::tsch::ChartGridArchive {
            row_name: vec!["A".into()],
            column_name: vec!["s1".into()],
            grid_row: vec![schema::tsch::chart_grid_archive::GridRow { value: vec![grid_value(5.0)] }],
        };

        let spec = extract_chart_spec(&schema::tsch::ChartArchive::default(), &grid);

        assert_eq!(spec.series, vec![("s1".to_string(), vec![5.0])]);
    }

    #[test]
    fn extract_chart_spec_does_not_panic_when_a_row_is_missing_a_value_for_a_column() {
        // More columns than a given row has values for (ragged grid_row).
        let grid = schema::tsch::ChartGridArchive {
            row_name: vec!["Q1".into()],
            column_name: vec!["s1".into(), "s2".into()],
            grid_row: vec![schema::tsch::chart_grid_archive::GridRow { value: vec![grid_value(1.0)] }],
        };

        let spec = extract_chart_spec(&schema::tsch::ChartArchive::default(), &grid);

        assert_eq!(spec.series, vec![("s1".to_string(), vec![1.0]), ("s2".to_string(), vec![0.0]),]);
    }

    #[test]
    fn extract_chart_spec_does_not_panic_when_there_are_more_categories_than_columns() {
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
    }

    #[test]
    fn map_chart_kind_maps_line_area_pie_and_scatter_types() {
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
    }
}
