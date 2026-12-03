//! A table on a slide: its `TST.TableInfoArchive`, model, tiles and styles
//! read out of the archive and laid out as one fill rectangle and one text
//! block per cell. The cell formats themselves live in `render::tables`.

use super::{geometry_box, merged, message_type, Renderer};
use crate::pipeline::keynote_native::render::shapes::{render_shape, SvgFragment};
use crate::pipeline::keynote_native::render::svg_doc::ConversionWarning;
use crate::pipeline::keynote_native::render::tables;
use crate::pipeline::keynote_native::render::text::{font_width, render_text_block, split_into_runs, Align, StyledRun, TextBox};
use crate::pipeline::keynote_native::schema;
use crate::pipeline::PipelineError;
use prost::Message;
use schema::tsk::FormattingSymbolsArchive;
use schema::tst::table_data_list::ListEntry;
use std::collections::HashMap;

/// Tables beyond these are not slide content, and their sizes come from the
/// file: a crafted row count would otherwise allocate gigabytes.
const MAX_TABLE_ROWS: u32 = 10_000;
const MAX_TABLE_COLUMNS: u32 = 1_000;

type Fragments = Vec<Result<SvgFragment, ConversionWarning>>;
type Cells = HashMap<(usize, usize), tables::Cell>;

/// What every cell of one table draws on, read once per table.
struct Table {
    id: u64,
    model: schema::tst::TableModelArchive,
    cells: Cells,
    strings: HashMap<u32, ListEntry>,
    styles: HashMap<u32, ListEntry>,
    formats: HashMap<u32, ListEntry>,
    locale: String,
    symbols: FormattingSymbolsArchive,
    banded_fill: Option<schema::tsd::FillArchive>,
}

/// A cell's box on the slide: left, top, width, height.
type CellBox = (f32, f32, f32, f32);

/// A table dimension from the model, in points. Table sizes are far inside
/// `f32`'s range.
#[allow(clippy::cast_possible_truncation, reason = "a table's row height or column width fits an f32")]
const fn points(size: f64) -> f32 {
    size as f32
}

impl Renderer<'_> {
    /// A table as one fill rectangle and one text block per cell. Cell
    /// values this renderer cannot show are skipped with a warning; a model
    /// that does not decode is a failed conversion.
    pub(super) fn render_table(&self, id: u64, out: &mut Fragments) -> Result<(), PipelineError> {
        let failed = |what: String| PipelineError::KeynoteRenderFailed(format!("table {id}: {what}"));
        let info = self
            .decode_as::<schema::tst::TableInfoArchive>(id, message_type::TABLE_INFO)
            .ok_or_else(|| failed("not a decodable TST.TableInfoArchive".into()))?;
        let model = self
            .decode_as::<schema::tst::TableModelArchive>(info.table_model.identifier, message_type::TABLE_MODEL)
            .ok_or_else(|| failed("model is not a decodable TST.TableModelArchive".into()))?;
        if model.number_of_rows > MAX_TABLE_ROWS || model.number_of_columns > MAX_TABLE_COLUMNS {
            return Err(failed(format!(
                "a {}×{} table is beyond what a slide can show",
                model.number_of_rows, model.number_of_columns
            )));
        }
        let Some(cells) = self.table_cells(id, &model.data_store)? else {
            out.push(Err(ConversionWarning(format!(
                "table {id} stores cells in a pre-Keynote-14 format; the table is skipped"
            ))));
            return Ok(());
        };

        let store = &model.data_store;
        let (table_x, table_y, _, _) = geometry_box(info.super_.geometry.as_ref());
        let row_sizes = self.header_sizes(
            store.row_headers.buckets.iter().map(|r| r.identifier),
            model.number_of_rows,
            points(model.default_row_height),
        );
        let column_sizes =
            self.header_sizes([store.column_headers.identifier], model.number_of_columns, points(model.default_column_width));
        let offsets = |sizes: &[f32], origin: f32| {
            sizes.iter().scan(origin, |at, size| Some(std::mem::replace(at, *at + size))).collect::<Vec<_>>()
        };
        let (row_tops, column_lefts) = (offsets(&row_sizes, table_y), offsets(&column_sizes, table_x));

        let document = self
            .by_id
            .values()
            .find(|m| m.message_type == message_type::DOCUMENT)
            .and_then(|m| schema::kn::DocumentArchive::decode(m.payload.as_slice()).ok())
            .map(|d| d.super_.super_);
        let table = Table {
            id,
            strings: self.data_list(store.string_table.identifier),
            styles: self.data_list(store.style_table.identifier),
            formats: self.data_list(store.cell_format_table.as_ref().unwrap_or(&store.format_table).identifier),
            locale: document.as_ref().and_then(|d| d.locale_identifier.clone()).unwrap_or_else(|| "en_US".into()),
            symbols: document.and_then(|d| d.formatting_symbols).unwrap_or_default(),
            banded_fill: self
                .inherited(model.table_style.identifier, |m| {
                    (m.message_type == message_type::TABLE_STYLE).then_some(())?;
                    let style = schema::tst::TableStyleArchive::decode(m.payload.as_slice()).ok()?;
                    Some((style.super_.parent.map(|r| r.identifier), style.table_properties))
                })
                .filter(|p| p.banded_rows == Some(true))
                .and_then(|p| p.banded_fill),
            cells,
            model,
        };
        for (row, (&top, &height)) in row_tops.iter().zip(&row_sizes).enumerate() {
            for (column, (&left, &width)) in column_lefts.iter().zip(&column_sizes).enumerate() {
                self.render_cell(&table, (row, column), (left, top, width, height), out);
            }
        }
        Ok(())
    }

    /// Every stored cell by (row, column); `None` when a row keeps its
    /// cells in a format older than Keynote 14.
    fn table_cells(
        &self,
        id: u64,
        store: &schema::tst::DataStore,
    ) -> Result<Option<Cells>, PipelineError> {
        let tile_first_row = tables::tile_first_rows(store);
        let mut cells = HashMap::new();
        for tile_ref in &store.tiles.tiles {
            let tile = self.decode_as::<schema::tst::Tile>(tile_ref.tile.identifier, message_type::TILE).ok_or_else(|| {
                PipelineError::KeynoteRenderFailed(format!(
                    "table {id}: tile {} is not a decodable TST.Tile",
                    tile_ref.tile.identifier
                ))
            })?;
            for row in &tile.row_infos {
                let (Some(buffer), Some(row_offsets)) = (&row.cell_storage_buffer_v5, &row.cell_offsets_v5) else {
                    return Ok(None);
                };
                let row_index = tile_first_row(tile_ref.tileid) + row.tile_row_index as usize;
                for (column, cell) in tables::row_cells(row_offsets, buffer) {
                    cells.insert((row_index, column), cell);
                }
            }
        }
        Ok(Some(cells))
    }

    /// One cell: its fill, then its value as its format shows it.
    fn render_cell(&self, table: &Table, (row, column): (usize, usize), (left, top, width, height): CellBox, out: &mut Fragments) {
        let model = &table.model;
        let header_rows = model.number_of_header_rows.unwrap_or(0) as usize;
        let header_columns = model.number_of_header_columns.unwrap_or(0) as usize;
        let footer_start = (model.number_of_rows as usize).saturating_sub(model.number_of_footer_rows.unwrap_or(0) as usize);
        let (zone_cell, zone_text) = if row < header_rows {
            (&model.header_row_style, &model.header_row_text_style)
        } else if column < header_columns {
            (&model.header_column_style, &model.header_column_text_style)
        } else if row >= footer_start {
            (&model.footer_row_style, &model.footer_row_text_style)
        } else {
            (&model.body_cell_style, &model.body_text_style)
        };
        let body = row >= header_rows && column >= header_columns && row < footer_start;
        let cell = table.cells.get(&(row, column));
        let own = |key: Option<u32>| key.and_then(|k| table.styles.get(&k)).and_then(|e| e.reference.as_ref());

        let mut cell_props = merged([
            self.cell_style(zone_cell.identifier),
            own(cell.and_then(|c| c.cell_style)).and_then(|r| self.cell_style(r.identifier)),
        ])
        .unwrap_or_default();
        if body && (row - header_rows) % 2 == 1 {
            if let Some(fill) = &table.banded_fill {
                cell_props.cell_fill = Some(fill.clone());
            }
        }
        let area = schema::tsd::GeometryArchive {
            position: Some(schema::tsp::Point { x: left, y: top }),
            size: Some(schema::tsp::Size { width, height }),
            ..Default::default()
        };
        out.push(Ok(render_shape(&area, None, cell_props.cell_fill.as_ref(), None, None)));

        let format = cell.and_then(|c| c.format).and_then(|k| table.formats.get(&k)).and_then(|e| e.format.as_ref());
        let (text, red) = match cell.map(|c| &c.value) {
            Some(tables::CellValue::Text(key)) => {
                (table.strings.get(key).and_then(|e| e.string.clone()).unwrap_or_default(), false)
            }
            Some(tables::CellValue::Number(value)) => tables::format_number(*value, format, &table.symbols),
            Some(tables::CellValue::Date(seconds)) => (tables::format_date(*seconds, format, &table.symbols), false),
            Some(tables::CellValue::Duration(seconds)) => (tables::format_duration(*seconds, format, &table.locale), false),
            Some(tables::CellValue::Unsupported(kind)) => {
                out.push(Err(ConversionWarning(format!(
                    "table {} cell ({row}, {column}) has value type {kind}, which is not rendered",
                    table.id
                ))));
                return;
            }
            Some(tables::CellValue::Empty) | None => return,
        };
        let text_style = own(cell.and_then(|c| c.text_style)).unwrap_or(zone_text).identifier;
        let padding = cell_props.padding.unwrap_or_default();
        let (pad_left, pad_top) = (padding.left.unwrap_or(0.0), padding.top.unwrap_or(0.0));
        let text_area = TextBox {
            x: left + pad_left,
            y: top + pad_top,
            width: width - pad_left - padding.right.unwrap_or(0.0),
            height: height - pad_top - padding.bottom.unwrap_or(0.0),
            valign: Align::from_vertical(cell_props.vertical_alignment),
        };
        // An accounting format holds its currency symbol at the cell's
        // left edge and the number at the right.
        let edge = match (cell.map(|c| &c.value), format) {
            (Some(tables::CellValue::Number(_)), Some(format)) => tables::accounting_symbol(format, &table.symbols),
            _ => None,
        };
        let cell_style = |align: Option<Align>| {
            let mut style = self.run_style(&StyledRun { text: "", para_ref: Some(text_style), char_ref: None });
            if let Some(align) = align {
                style.align = align;
            }
            style
        };
        if let Some(symbol) = &edge {
            out.push(Ok(render_text_block(
                &split_into_runs(symbol, None, None),
                |_| cell_style(Some(Align::Start)),
                &text_area,
                &font_width,
            )));
        }
        let runs = split_into_runs(&text, None, None);
        out.push(Ok(render_text_block(
            &runs,
            |_| {
                let mut style = cell_style(edge.as_ref().map(|_| Align::End));
                if red {
                    style.chars.get_or_insert_default().font_color = Some(schema::tsp::Color {
                        model: schema::tsp::color::ColorModel::Rgb as i32,
                        r: Some(1.0),
                        g: Some(0.0),
                        b: Some(0.0),
                        ..Default::default()
                    });
                }
                style
            },
            &text_area,
            &font_width,
        )));
    }

    /// Row heights or column widths: each bucket's recorded sizes, the
    /// table default for any index without one.
    fn header_sizes(&self, buckets: impl IntoIterator<Item = u64>, count: u32, default: f32) -> Vec<f32> {
        let mut sizes = vec![default; count as usize];
        for bucket in buckets {
            let Some(bucket) = self.decode_as::<schema::tst::HeaderStorageBucket>(bucket, message_type::HEADER_STORAGE_BUCKET)
            else {
                continue;
            };
            for header in bucket.headers {
                if let Some(size) = sizes.get_mut(header.index as usize).filter(|_| header.size > 0.0) {
                    *size = header.size;
                }
            }
        }
        sizes
    }

    fn data_list(&self, id: u64) -> HashMap<u32, ListEntry> {
        self.decode_as::<schema::tst::TableDataList>(id, message_type::TABLE_DATA_LIST)
            .map_or_else(HashMap::new, |list| list.entries.into_iter().map(|e| (e.key, e)).collect())
    }

    fn cell_style(&self, id: u64) -> Option<schema::tst::CellStylePropertiesArchive> {
        self.inherited(id, |m| {
            (m.message_type == message_type::CELL_STYLE).then_some(())?;
            let style = schema::tst::CellStyleArchive::decode(m.payload.as_slice()).ok()?;
            Some((style.super_.parent.map(|r| r.identifier), style.cell_properties))
        })
    }
}
