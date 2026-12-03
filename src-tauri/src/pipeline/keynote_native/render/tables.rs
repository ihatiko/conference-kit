//! Keynote table cells, as Keynote 14 stores them (`TileRowInfo` storage
//! version 5). Layout documented in
//! `docs/superpowers/specs/2026-12-03-keynote-tables-and-chart-style-design.md`.

/// The value types a v5 cell's second byte names.
const NUMBER: u8 = 2;
const TEXT: u8 = 3;
const BOOL: u8 = 6;
const CURRENCY: u8 = 10;

/// "No cell in this column" in a row's `u16` offset table.
const NO_CELL: u16 = 0xFFFF;

#[derive(Debug, PartialEq)]
pub enum CellValue {
    Empty,
    /// Key into the table's string `TableDataList`.
    Text(u32),
    Number(f64),
    /// A value type this renderer does not show: date, duration, rich
    /// text, formula error — the type byte, for the warning.
    Unsupported(u8),
}

#[derive(Debug, PartialEq)]
pub struct Cell {
    pub value: CellValue,
    /// Keys into the table's style `TableDataList`.
    pub cell_style: Option<u32>,
    pub text_style: Option<u32>,
}

/// One row's cells as `(column, cell)`, from its `cell_offsets` (`u16` LE
/// per column) into `buffer`. A cell that does not parse is left out.
pub fn row_cells(offsets: &[u8], buffer: &[u8]) -> Vec<(usize, Cell)> {
    offsets
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .enumerate()
        .filter(|(_, offset)| *offset != NO_CELL)
        .filter_map(|(column, offset)| Some((column, parse_cell(buffer.get(offset as usize..)?)?)))
        .collect()
}

/// A v5 cell: version byte, type byte, six unused bytes, `u32` LE flags,
/// then one field per set flag, in flag order. `None` when the bytes run out.
pub fn parse_cell(bytes: &[u8]) -> Option<Cell> {
    let cell_type = *bytes.get(1)?;
    let flags = u32::from_le_bytes(bytes.get(8..12)?.try_into().ok()?);
    let mut at = 12;
    let mut take = |flag: u32, len: usize| -> Option<Option<&[u8]>> {
        if flags & flag == 0 {
            return Some(None);
        }
        let field = bytes.get(at..at + len)?;
        at += len;
        Some(Some(field))
    };
    let u32_le = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());

    let decimal = take(0x1, 16)?.map(|b| decimal128(b.try_into().unwrap()));
    let double = take(0x2, 8)?.map(|b| f64::from_le_bytes(b.try_into().unwrap()));
    take(0x4, 8)?; // date
    let string = take(0x8, 4)?.map(u32_le);
    take(0x10, 4)?; // rich text
    let cell_style = take(0x20, 4)?.map(u32_le);
    let text_style = take(0x40, 4)?.map(u32_le);

    let value = match cell_type {
        0 => CellValue::Empty,
        TEXT => string.map_or(CellValue::Empty, CellValue::Text),
        NUMBER | CURRENCY | BOOL => decimal.or(double).map_or(CellValue::Empty, CellValue::Number),
        other => CellValue::Unsupported(other),
    };
    Some(Cell { value, cell_style, text_style })
}

/// IEEE 754 decimal128 in the binary integer encoding, as Keynote writes
/// it: 113-bit coefficient, 14-bit exponent biased by 6176, sign on top.
fn decimal128(b: &[u8; 16]) -> f64 {
    let exponent = (((b[15] & 0x7F) as i32) << 7 | (b[14] >> 1) as i32) - 6176;
    let coefficient = b[..14]
        .iter()
        .rev()
        .fold((b[14] & 1) as f64, |acc, byte| acc * 256.0 + *byte as f64);
    let value = coefficient * 10f64.powi(exponent);
    if b[15] & 0x80 != 0 { -value } else { value }
}

/// shortcut: shortest plain form ("10", "2.5"), ignoring the cell's number
/// format — upgrade when a real deck shows currency, percent or dates.
pub fn format_number(value: f64) -> String {
    format!("{value}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(cell_type: u8, flags: u32, fields: &[u8]) -> Vec<u8> {
        let mut bytes = vec![5, cell_type, 0, 0, 0, 0, 0, 0];
        bytes.extend(flags.to_le_bytes());
        bytes.extend(fields);
        bytes
    }

    #[test]
    fn parse_cell_reads_a_string_key_and_skips_the_suggest_and_format_ids() {
        // "Имя" in the table.key fixture: flags 0x21008.
        let bytes = cell(TEXT, 0x21008, &[1, 0, 0, 0, 5, 0, 0, 0, 1, 0, 0, 0]);

        assert_eq!(
            parse_cell(&bytes),
            Some(Cell { value: CellValue::Text(1), cell_style: None, text_style: None })
        );
    }

    #[test]
    fn parse_cell_decodes_a_decimal128_number() {
        // 10 in the table.key fixture: coefficient 10, exponent bits 0x3040.
        let mut d128 = [0u8; 16];
        d128[0] = 10;
        d128[14] = 0x40;
        d128[15] = 0x30;
        let bytes = cell(NUMBER, 0x3001, &[d128.as_slice(), &[1, 0, 0, 0, 2, 0, 0, 0]].concat());

        assert_eq!(parse_cell(&bytes).unwrap().value, CellValue::Number(10.0));
    }

    #[test]
    fn decimal128_applies_exponent_and_sign() {
        let mut d128 = [0u8; 16];
        d128[0] = 25;
        // exponent 6176 - 1 = 6175 -> bits 0x303E, sign bit set
        d128[14] = 0x3E;
        d128[15] = 0x30 | 0x80;

        assert_eq!(decimal128(&d128), -2.5);
    }

    #[test]
    fn parse_cell_reads_a_double_and_the_cell_and_text_style_keys() {
        let fields = [2.5f64.to_le_bytes().as_slice(), &[7, 0, 0, 0], &[9, 0, 0, 0]].concat();
        let bytes = cell(NUMBER, 0x2 | 0x20 | 0x40, &fields);

        assert_eq!(
            parse_cell(&bytes),
            Some(Cell { value: CellValue::Number(2.5), cell_style: Some(7), text_style: Some(9) })
        );
    }

    #[test]
    fn parse_cell_reports_a_date_as_unsupported() {
        let bytes = cell(5, 0x4, &0f64.to_le_bytes());

        assert_eq!(parse_cell(&bytes).unwrap().value, CellValue::Unsupported(5));
    }

    #[test]
    fn parse_cell_is_none_for_a_truncated_cell() {
        assert_eq!(parse_cell(&cell(TEXT, 0x8, &[1, 0])), None);
    }

    #[test]
    fn row_cells_skips_empty_columns() {
        let first = cell(TEXT, 0x8, &[1, 0, 0, 0]);
        let second = cell(TEXT, 0x8, &[2, 0, 0, 0]);
        let buffer = [first.clone(), second].concat();
        let offsets = [0u16, NO_CELL, first.len() as u16]
            .iter()
            .flat_map(|o| o.to_le_bytes())
            .collect::<Vec<_>>();

        let cells: Vec<_> = row_cells(&offsets, &buffer).into_iter().map(|(c, cell)| (c, cell.value)).collect();

        assert_eq!(cells, vec![(0, CellValue::Text(1)), (2, CellValue::Text(2))]);
    }

    #[test]
    fn format_number_uses_the_shortest_plain_form() {
        assert_eq!(format_number(10.0), "10");
        assert_eq!(format_number(2.5), "2.5");
    }
}
