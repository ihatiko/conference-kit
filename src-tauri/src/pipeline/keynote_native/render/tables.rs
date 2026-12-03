//! Keynote table cells, as Keynote 14 stores them (`TileRowInfo` storage
//! version 5), and their number formats. Layout documented in
//! `docs/superpowers/specs/2026-12-03-keynote-tables-and-chart-style-design.md`,
//! formats in `docs/superpowers/specs/2026-12-04-keynote-table-formats-design.md`.

use std::collections::HashMap;

use crate::pipeline::keynote_native::schema;
use schema::tsk::{FormatStructArchive, FormattingSymbolsArchive};

/// The value types a v5 cell's second byte names.
const NUMBER: u8 = 2;
const TEXT: u8 = 3;
const DATE: u8 = 5;
const BOOL: u8 = 6;
const DURATION: u8 = 7;
const CURRENCY: u8 = 10;

/// "No cell in this column" in a row's `u16` offset table.
const NO_CELL: u16 = 0xFFFF;

#[derive(Debug, PartialEq)]
pub enum CellValue {
    Empty,
    /// Key into the table's string `TableDataList`.
    Text(u32),
    Number(f64),
    /// Seconds since 2001-01-01 00:00, wall-clock time.
    Date(f64),
    /// Seconds.
    Duration(f64),
    /// A value type this renderer does not show: rich text, formula
    /// error — the type byte, for the warning.
    Unsupported(u8),
}

#[derive(Debug, PartialEq)]
#[allow(clippy::struct_field_names, reason = "`cell_style` pairs with `text_style`: Keynote's two style keys of a cell")]
pub struct Cell {
    pub value: CellValue,
    /// Keys into the table's style `TableDataList`.
    pub cell_style: Option<u32>,
    pub text_style: Option<u32>,
    /// Key into the table's format `TableDataList`, for the value's type.
    pub format: Option<u32>,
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
    // `take` hands back exactly `len` bytes, so these conversions always succeed.
    let u32_le = |b: &[u8]| Some(u32::from_le_bytes(b.try_into().ok()?));
    let f64_le = |b: &[u8]| Some(f64::from_le_bytes(b.try_into().ok()?));

    let decimal = take(0x1, 16)?.and_then(|b| Some(decimal128(b.try_into().ok()?)));
    let double = take(0x2, 8)?.and_then(f64_le);
    let date = take(0x4, 8)?.and_then(f64_le);
    let string = take(0x8, 4)?.and_then(u32_le);
    take(0x10, 4)?; // rich text
    let cell_style = take(0x20, 4)?.and_then(u32_le);
    let text_style = take(0x40, 4)?.and_then(u32_le);
    // conditional style, unused, formula, control, formula error, suggestion
    for flag in [0x80, 0x100, 0x200, 0x400, 0x800, 0x1000] {
        take(flag, 4)?;
    }
    let number_format = take(0x2000, 4)?.and_then(u32_le);
    let currency_format = take(0x4000, 4)?.and_then(u32_le);
    let date_format = take(0x8000, 4)?.and_then(u32_le);
    let duration_format = take(0x10000, 4)?.and_then(u32_le);

    let number = decimal.or(double);
    let (value, format) = match cell_type {
        0 => (CellValue::Empty, None),
        TEXT => (string.map_or(CellValue::Empty, CellValue::Text), None),
        NUMBER => (number.map_or(CellValue::Empty, CellValue::Number), number_format),
        CURRENCY => (number.map_or(CellValue::Empty, CellValue::Number), currency_format.or(number_format)),
        BOOL => (number.map_or(CellValue::Empty, CellValue::Number), None),
        DATE => (date.map_or(CellValue::Empty, CellValue::Date), date_format),
        DURATION => (number.map_or(CellValue::Empty, CellValue::Duration), duration_format),
        other => (CellValue::Unsupported(other), None),
    };
    Some(Cell { value, cell_style, text_style, format })
}

/// IEEE 754 decimal128 in the binary integer encoding, as Keynote writes
/// it: 113-bit coefficient, 14-bit exponent biased by 6176, sign on top.
fn decimal128(b: &[u8; 16]) -> f64 {
    let exponent = (i32::from(b[15] & 0x7F) << 7 | i32::from(b[14] >> 1)) - 6176;
    let coefficient = b[..14]
        .iter()
        .rev()
        .fold(f64::from(b[14] & 1), |acc, byte| acc.mul_add(256.0, f64::from(*byte)));
    let value = coefficient * 10f64.powi(exponent);
    if b[15] & 0x80 != 0 { -value } else { value }
}

/// Where each tile's rows start. `DataStore.rowTileTree` maps a tile's
/// first row (key) to its id (value); a tile not in it starts at
/// `tileid × tile_size`, how Keynote lays tiles out when none moved.
pub fn tile_first_rows(store: &schema::tst::DataStore) -> impl Fn(u32) -> usize {
    let tree: HashMap<u32, usize> =
        store.row_tile_tree.iter().flat_map(|t| &t.nodes).map(|n| (n.value, n.key as usize)).collect();
    let tile_size = store.tiles.tile_size.unwrap_or(256) as usize;
    move |tileid| tree.get(&tileid).copied().unwrap_or(tileid as usize * tile_size)
}

/// `FormatStructArchive.format_type` values this renderer formats.
const DECIMAL_FORMAT: u32 = 256;
const CURRENCY_FORMAT: u32 = 257;
const PERCENT_FORMAT: u32 = 258;
const SCIENTIFIC_FORMAT: u32 = 259;
const FRACTION_FORMAT: u32 = 262;
/// `decimal_places` for Keynote's "Auto".
const AUTO_PLACES: u32 = 253;
/// More than Keynote offers; bounds a `decimal_places` read from the file.
const MAX_PLACES: u32 = 20;

/// A number as its format shows it, and whether the format paints it red.
/// Without a format (or one this renderer does not know): the shortest
/// plain form, "10", "2.5".
pub fn format_number(
    value: f64,
    format: Option<&FormatStructArchive>,
    symbols: &FormattingSymbolsArchive,
) -> (String, bool) {
    let plain = (format!("{value}"), false);
    let Some(format) = format.filter(|_| value.is_finite()) else { return plain };
    let places = format.decimal_places.filter(|&p| p != AUTO_PLACES).map(|p| p.min(MAX_PLACES) as usize);
    let grouped = format.show_thousands_separator();
    let magnitude = value.abs();
    let text = match format.format_type {
        DECIMAL_FORMAT => decimal(magnitude, places, grouped, symbols),
        CURRENCY_FORMAT => {
            // an accounting symbol at the cell's edge is drawn by the table
            let symbol = if accounting_symbol(format, symbols).is_some() { "" } else { currency_symbol(format, symbols) };
            affixed(&decimal(magnitude, places, grouped, symbols), symbols.currency_pattern(), symbol).trim().to_owned()
        }
        PERCENT_FORMAT => affixed(&decimal(magnitude * 100.0, places, grouped, symbols), symbols.percent_pattern(), ""),
        SCIENTIFIC_FORMAT => scientific(magnitude, places, symbols),
        FRACTION_FORMAT => fraction(magnitude, format.fraction_accuracy()),
        _ => return plain,
    };
    let brackets =
        format.negative_style() >= 2 || format.format_type == CURRENCY_FORMAT && format.use_accounting_style();
    let text = match (value < 0.0, brackets) {
        (false, _) => text,
        (true, true) => format!("({text})"),
        (true, false) => format!("{}{text}", symbols.minus_sign()),
    };
    (text, value < 0.0 && format.negative_style() % 2 == 1)
}

fn currency_symbol<'s>(format: &'s FormatStructArchive, symbols: &'s FormattingSymbolsArchive) -> &'s str {
    let code = format.currency_code();
    symbols.currency_symbols.iter().find(|c| c.code == code).map_or(code, |c| c.symbol.as_str())
}

/// The currency symbol an accounting format puts at the cell's left edge,
/// the number staying at the right: where the deck's language writes the
/// symbol before the number ("$ … 1,234.50"). Where it follows the number
/// ("1 234,50 ₽") it stays beside it, as Keynote shows it.
pub fn accounting_symbol(format: &FormatStructArchive, symbols: &FormattingSymbolsArchive) -> Option<String> {
    let pattern = symbols.currency_pattern().split(';').next().unwrap_or_default();
    let leads = pattern.find('¤').is_some_and(|at| pattern.find(['#', '0']).is_some_and(|number| at < number));
    (format.format_type == CURRENCY_FORMAT && format.use_accounting_style() && leads)
        .then(|| currency_symbol(format, symbols).to_owned())
}

/// `value` (not negative) with `places` decimals (`None`: as many as it
/// has), in the deck locale's separators.
fn decimal(value: f64, places: Option<usize>, grouped: bool, symbols: &FormattingSymbolsArchive) -> String {
    let plain = places.map_or_else(|| format!("{value}"), |places| format!("{value:.places$}"));
    let (integer, fraction) = plain.split_once('.').map_or((plain.as_str(), None), |(i, f)| (i, Some(f)));
    let mut out = String::new();
    for (i, digit) in integer.chars().enumerate() {
        if grouped && i > 0 && (integer.len() - i) % 3 == 0 {
            out.push_str(symbols.grouping_separator());
        }
        out.push(digit);
    }
    if let Some(fraction) = fraction {
        out.push_str(symbols.decimal_separator());
        out.push_str(fraction);
    }
    out
}

/// `number` between an ICU pattern's prefix and suffix ("¤#,##0.00": "¤"
/// before; "#,##0 %": " %" after), `¤` replaced by `currency`.
fn affixed(number: &str, pattern: &str, currency: &str) -> String {
    let pattern = pattern.split(';').next().unwrap_or_default();
    let start = pattern.find(['#', '0']).unwrap_or(pattern.len());
    let end = pattern.rfind(['#', '0']).map_or(start, |i| i + 1);
    format!("{}{number}{}", &pattern[..start], &pattern[end..]).replace('¤', currency)
}

/// "1.23E+04": the mantissa in the locale's decimal separator, a signed
/// exponent of at least two digits.
fn scientific(value: f64, places: Option<usize>, symbols: &FormattingSymbolsArchive) -> String {
    let plain = places.map_or_else(|| format!("{value:e}"), |places| format!("{value:.places$e}"));
    let (mantissa, exponent) = plain.split_once('e').unwrap_or((&plain, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let sign = if exponent < 0 { symbols.minus_sign() } else { "+" };
    let mantissa = mantissa.replace('.', symbols.decimal_separator());
    format!("{mantissa}{}{sign}{:02}", symbols.exponent_symbol(), exponent.abs())
}

/// "1 1/2". `accuracy` 0xFFFFFFFF/…FE/…FD: the closest fraction with a
/// denominator of up to 1/2/3 digits; otherwise the denominator itself,
/// unreduced, as Keynote shows "Quarters" (2/4).
#[allow(clippy::float_cmp, reason = "the numerator is rounded to a whole number, so exact equality is the intent")]
fn fraction(value: f64, accuracy: u32) -> String {
    let whole = value.trunc();
    let part = value - whole;
    let (numerator, denominator) = if accuracy >= 0xFFFF_FFFD {
        let max = 10u32.pow(u32::MAX - accuracy + 1) - 1;
        let error = |&(n, d): &(f64, u32)| (part - n / f64::from(d)).abs();
        let candidate = |d: u32| ((part * f64::from(d)).round(), d);
        // Keeps the first of equals: the smallest, reduced, denominator.
        (2..=max).map(candidate).fold(candidate(1), |best, c| if error(&c).total_cmp(&error(&best)).is_lt() { c } else { best })
    } else {
        let d = accuracy.clamp(1, 1000);
        ((part * f64::from(d)).round(), d)
    };
    if numerator == 0.0 {
        format!("{whole}")
    } else if numerator == f64::from(denominator) {
        format!("{}", whole + 1.0)
    } else if whole == 0.0 {
        format!("{numerator}/{denominator}")
    } else {
        format!("{whole} {numerator}/{denominator}")
    }
}

/// Days from 1970-01-01 to 2001-01-01, Keynote's date epoch.
const EPOCH_DAYS: i64 = 11_323;
const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
    "December",
];
const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// A date cell by its format's ICU pattern ("d MMM y", "h:mm a"), the
/// locale's short date pattern when it has none. Time zones print nothing:
/// Keynote stores the wall-clock time.
#[allow(clippy::cast_possible_truncation, reason = "`seconds` is bounded to ±3e14 above and the weekday is 0..7")]
pub fn format_date(seconds: f64, format: Option<&FormatStructArchive>, symbols: &FormattingSymbolsArchive) -> String {
    // Beyond ±10 million years a date is garbage, and the day arithmetic overflows.
    if !seconds.is_finite() || seconds.abs() > 3e14 {
        return format!("{seconds}");
    }
    let pattern = format.and_then(|f| f.date_time_format.as_deref()).unwrap_or_else(|| symbols.short_date_pattern());
    let seconds = seconds.floor() as i64;
    let days = seconds.div_euclid(86_400);
    let (hour, minute, second) = (seconds.rem_euclid(86_400) / 3600, seconds.rem_euclid(3600) / 60, seconds.rem_euclid(60));
    let (year, month, day) = civil_from_days(days + EPOCH_DAYS);
    let month_index = month as usize - 1;
    let weekday = (days + 1).rem_euclid(7) as usize; // 2001-01-01 was a Monday
    let name = |names: &[String], i: usize, fallback: &str| names.get(i).cloned().unwrap_or_else(|| fallback.into());
    let short = |s: &str| s.chars().take(3).collect::<String>();

    let mut out = String::new();
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' {
            // 'quoted literal'; '' is a quote, inside or outside one
            if chars.next_if_eq(&'\'').is_some() {
                out.push('\'');
                continue;
            }
            while let Some(q) = chars.next() {
                if q != '\'' {
                    out.push(q);
                } else if chars.next_if_eq(&'\'').is_some() {
                    out.push('\'');
                } else {
                    break;
                }
            }
            continue;
        }
        if !c.is_ascii_alphabetic() {
            out.push(c);
            continue;
        }
        let mut n = 1;
        while chars.next_if_eq(&c).is_some() {
            n += 1;
        }
        let field = match (c, n) {
            ('y', 2) => format!("{:02}", year.rem_euclid(100)),
            ('y', _) => format!("{year:0n$}"),
            ('M' | 'L', 1 | 2) => format!("{month:0n$}"),
            ('M', 3) => name(&symbols.short_month_names, month_index, &short(MONTHS[month_index])),
            ('L', 3) => name(&symbols.standalone_short_month_names, month_index, &short(MONTHS[month_index])),
            ('M', _) => name(&symbols.month_names, month_index, MONTHS[month_index]),
            ('L', _) => name(&symbols.standalone_month_names, month_index, MONTHS[month_index]),
            ('d', _) => format!("{day:0n$}"),
            ('E', 1..=3) => name(&symbols.short_weekday_names, weekday, &short(WEEKDAYS[weekday])),
            ('E', _) => name(&symbols.weekday_names, weekday, WEEKDAYS[weekday]),
            ('a', _) => (if hour < 12 { symbols.am_symbol() } else { symbols.pm_symbol() }).to_string(),
            ('h', _) => format!("{:0n$}", (hour + 11) % 12 + 1),
            ('H', _) => format!("{hour:0n$}"),
            ('m', _) => format!("{minute:0n$}"),
            ('s', _) => format!("{second:0n$}"),
            ('z' | 'Z' | 'v' | 'V' | 'O' | 'X' | 'x', _) => String::new(),
            _ => c.to_string().repeat(n),
        };
        out.push_str(&field);
    }
    out.trim().to_string()
}

/// Year, month (1–12), day for days since 1970-01-01 (Howard Hinnant's
/// `civil_from_days`).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "the algorithm bounds day to 1..=31 and month to 1..=12")]
const fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (yoe + era * 400 + if month <= 2 { 1 } else { 0 }, month, day)
}

/// Duration units as `duration_unit_largest`/`_smallest` name them:
/// flag, seconds, short and long label.
const DURATION_UNITS: [(u32, f64, &str, &str); 6] = [
    (1, 604_800.0, "w", "week"),
    (2, 86_400.0, "d", "day"),
    (4, 3600.0, "h", "hour"),
    (8, 60.0, "m", "minute"),
    (16, 1.0, "s", "second"),
    (32, 0.001, "ms", "millisecond"),
];
const MILLISECOND: u32 = 32;

/// A duration in its format's units and style: 0 "1:02:03", 1 "1h 2m 3s",
/// 2 "1 hour 2 minutes 3 seconds". Without a format: automatic units, style 1.
/// Unit labels are in the deck's language (`locale`, e.g. `ru_RU`), worded
/// by macOS's own formatters as Keynote's are.
#[allow(clippy::float_cmp, reason = "`amount` is rounded to a whole number, so exact equality is the intent")]
pub fn format_duration(seconds: f64, format: Option<&FormatStructArchive>, locale: &str) -> String {
    if !seconds.is_finite() {
        return format!("{seconds}");
    }
    let value = seconds.abs();
    let style = format.map_or(1, FormatStructArchive::duration_style);
    let (largest, smallest) = match format {
        Some(f) if !f.use_automatic_duration_units() && f.duration_unit_largest() != 0 => {
            (f.duration_unit_largest(), f.duration_unit_smallest().max(f.duration_unit_largest()))
        }
        _ => auto_units(value),
    };
    let mut rest = value;
    let mut out = String::from(if seconds < 0.0 { "-" } else { "" });
    let units = DURATION_UNITS.iter().filter(|u| (largest..=smallest).contains(&u.0));
    for (i, &(unit, size, short, long)) in units.enumerate() {
        let amount = if unit == smallest { (rest / size).round() } else { (rest / size).floor() };
        rest = amount.mul_add(-size, rest);
        if i > 0 {
            out.push_str(match style {
                0 if unit == MILLISECOND => ".",
                0 => ":",
                _ => " ",
            });
        }
        let label = match style {
            0 if i == 0 => format!("{amount}"),
            0 if unit == MILLISECOND => format!("{amount:03}"),
            0 => format!("{amount:02}"),
            style => unit_label(amount, unit, style == 1, locale)
                .unwrap_or_else(|| if style == 1 { format!("{amount}{short}") } else { format!("{amount} {long}{}", if amount == 1.0 { "" } else { "s" }) }),
        };
        out.push_str(&label);
    }
    out
}

/// `amount` of one duration unit worded in `locale`: abbreviated ("1 ч")
/// or in full ("1 час"); `None` off macOS or when the formatter declines.
#[cfg(target_os = "macos")]
#[allow(unsafe_code, reason = "Foundation's formatters are Objective-C")]
fn unit_label(amount: f64, unit: u32, abbreviated: bool, locale: &str) -> Option<String> {
    use objc2::AllocAnyThread;
    use objc2_foundation::{
        NSCalendar, NSCalendarIdentifierGregorian, NSCalendarUnit, NSDateComponentsFormatter,
        NSDateComponentsFormatterUnitsStyle, NSFormattingUnitStyle, NSLocale, NSMeasurement,
        NSMeasurementFormatter, NSMeasurementFormatterUnitOptions, NSString, NSUnitDuration,
    };
    let locale = NSLocale::localeWithLocaleIdentifier(&NSString::from_str(locale));
    if unit == MILLISECOND {
        let formatter = NSMeasurementFormatter::new();
        formatter.setLocale(Some(&locale));
        formatter.setUnitOptions(NSMeasurementFormatterUnitOptions::ProvidedUnit);
        formatter.setUnitStyle(if abbreviated { NSFormattingUnitStyle::Short } else { NSFormattingUnitStyle::Long });
        let milliseconds = NSUnitDuration::milliseconds();
        let unit: &objc2_foundation::NSUnit = &milliseconds;
        let measurement = NSMeasurement::<objc2_foundation::NSUnit>::initWithDoubleValue_unit(NSMeasurement::alloc(), amount, unit);
        // SAFETY: the type parameter only exists on the Rust side: both are
        // the same NSMeasurement object.
        let untyped = unsafe { &*(&raw const *measurement).cast::<NSMeasurement>() };
        // SAFETY: the measurement holds a duration, a unit this formatter formats.
        return Some(unsafe { formatter.stringFromMeasurement(untyped) }.to_string());
    }
    let (calendar_unit, size) = match unit {
        1 => (NSCalendarUnit::WeekOfMonth, 604_800.0),
        2 => (NSCalendarUnit::Day, 86_400.0),
        4 => (NSCalendarUnit::Hour, 3600.0),
        8 => (NSCalendarUnit::Minute, 60.0),
        _ => (NSCalendarUnit::Second, 1.0),
    };
    // SAFETY: a constant Foundation provides.
    let calendar = NSCalendar::calendarWithIdentifier(unsafe { NSCalendarIdentifierGregorian })?;
    calendar.setLocale(Some(&locale));
    let formatter = NSDateComponentsFormatter::new();
    formatter.setCalendar(Some(&calendar));
    formatter.setAllowedUnits(calendar_unit);
    formatter.setUnitsStyle(if abbreviated {
        NSDateComponentsFormatterUnitsStyle::Abbreviated
    } else {
        NSDateComponentsFormatterUnitsStyle::Full
    });
    formatter.stringFromTimeInterval(amount * size).map(|s| s.to_string())
}

#[cfg(not(target_os = "macos"))]
fn unit_label(_: f64, _: u32, _: bool, _: &str) -> Option<String> {
    None
}

/// Keynote's "Automatic" units: from the largest unit the value reaches
/// down to the largest unit that divides it.
fn auto_units(value: f64) -> (u32, u32) {
    if value == 0.0 {
        return (2, 2);
    }
    let largest = DURATION_UNITS.iter().find(|u| value >= u.1).map_or(MILLISECOND, |u| u.0);
    let smallest = DURATION_UNITS[..5].iter().find(|u| value % u.1 == 0.0).map_or(MILLISECOND, |u| u.0);
    (largest, smallest.max(largest))
}

#[cfg(test)]
#[allow(clippy::unnecessary_wraps, reason = "team testing standard: every test returns Result, even one with no fallible step")]
mod tests {
    use super::*;
    use schema::tsk::formatting_symbols_archive::CurrencySymbol;

    fn cell(cell_type: u8, flags: u32, fields: &[u8]) -> Vec<u8> {
        let mut bytes = vec![5, cell_type, 0, 0, 0, 0, 0, 0];
        bytes.extend(flags.to_le_bytes());
        bytes.extend(fields);
        bytes
    }

    fn ids(ids: &[u32]) -> Vec<u8> {
        ids.iter().flat_map(|id| id.to_le_bytes()).collect()
    }

    /// The symbols of the `ru_RU` `table.key` fixture that formatting reads.
    fn ru() -> FormattingSymbolsArchive {
        let names = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        FormattingSymbolsArchive {
            month_names: names("января февраля марта апреля мая июня июля августа сентября октября ноября декабря"),
            short_month_names: names("янв. февр. марта апр. мая июня июля авг. сент. окт. нояб. дек."),
            weekday_names: names("воскресенье понедельник вторник среда четверг пятница суббота"),
            short_date_pattern: Some("dd.MM.y".into()),
            decimal_separator: Some(",".into()),
            grouping_separator: Some("\u{a0}".into()),
            percent_pattern: Some("#,##0\u{a0}%".into()),
            currency_pattern: Some("#,##0.00\u{a0}¤".into()),
            currency_symbols: vec![CurrencySymbol { code: "RUB".into(), symbol: "₽".into() }],
            ..Default::default()
        }
    }

    fn en() -> FormattingSymbolsArchive {
        FormattingSymbolsArchive {
            currency_symbols: vec![CurrencySymbol { code: "USD".into(), symbol: "$".into() }],
            ..Default::default()
        }
    }

    fn number_format(format_type: u32) -> FormatStructArchive {
        FormatStructArchive { format_type, ..Default::default() }
    }

    fn text(value: f64, format: &FormatStructArchive, symbols: &FormattingSymbolsArchive) -> String {
        format_number(value, Some(format), symbols).0
    }

    #[test]
    fn test_parse_cell_reads_a_string_key_and_skips_the_suggest_and_format_ids() -> Result<(), Box<dyn std::error::Error>> {
        // "Имя" in the table.key fixture: flags 0x21008.
        let bytes = cell(TEXT, 0x21008, &[1, 0, 0, 0, 5, 0, 0, 0, 1, 0, 0, 0]);

        assert_eq!(
            parse_cell(&bytes),
            Some(Cell { value: CellValue::Text(1), cell_style: None, text_style: None, format: None })
        );
        Ok(())
    }

    #[test]
    fn test_parse_cell_decodes_a_decimal128_number_and_its_number_format() -> Result<(), Box<dyn std::error::Error>> {
        // 10 in the table.key fixture: coefficient 10, exponent bits 0x3040;
        // suggestion 1, number format 2.
        let mut d128 = [0u8; 16];
        d128[0] = 10;
        d128[14] = 0x40;
        d128[15] = 0x30;
        let bytes = cell(NUMBER, 0x3001, &[d128.as_slice(), &ids(&[1, 2])].concat());

        let parsed = parse_cell(&bytes).ok_or("cell did not parse")?;
        assert_eq!((parsed.value, parsed.format), (CellValue::Number(10.0), Some(2)));
        Ok(())
    }

    #[test]
    fn test_parse_cell_takes_the_format_id_of_the_cells_value_type() -> Result<(), Box<dyn std::error::Error>> {
        let currency = cell(CURRENCY, 0x2 | 0x2000 | 0x4000, &[2.5f64.to_le_bytes().as_slice(), &ids(&[3, 4])].concat());
        let date = cell(DATE, 0x4 | 0x40 | 0x8000, &[1.0f64.to_le_bytes().as_slice(), &ids(&[9, 6])].concat());
        let duration = cell(DURATION, 0x2 | 0x10000, &[60.0f64.to_le_bytes().as_slice(), &ids(&[7])].concat());

        let currency = parse_cell(&currency).ok_or("cell did not parse")?;
        assert_eq!((currency.value, currency.format), (CellValue::Number(2.5), Some(4)));
        assert_eq!(
            parse_cell(&date),
            Some(Cell { value: CellValue::Date(1.0), cell_style: None, text_style: Some(9), format: Some(6) })
        );
        let duration = parse_cell(&duration).ok_or("cell did not parse")?;
        assert_eq!((duration.value, duration.format), (CellValue::Duration(60.0), Some(7)));
        Ok(())
    }

    #[test]
    fn test_decimal128_applies_exponent_and_sign() -> Result<(), Box<dyn std::error::Error>> {
        let mut d128 = [0u8; 16];
        d128[0] = 25;
        // exponent 6176 - 1 = 6175 -> bits 0x303E, sign bit set
        d128[14] = 0x3E;
        d128[15] = 0x30 | 0x80;

        assert_eq!(decimal128(&d128), -2.5);
        Ok(())
    }

    #[test]
    fn test_parse_cell_reads_a_double_and_the_cell_and_text_style_keys() -> Result<(), Box<dyn std::error::Error>> {
        let fields = [2.5f64.to_le_bytes().as_slice(), &[7, 0, 0, 0], &[9, 0, 0, 0]].concat();
        let bytes = cell(NUMBER, 0x2 | 0x20 | 0x40, &fields);

        assert_eq!(
            parse_cell(&bytes),
            Some(Cell { value: CellValue::Number(2.5), cell_style: Some(7), text_style: Some(9), format: None })
        );
        Ok(())
    }

    #[test]
    fn test_parse_cell_reports_rich_text_as_unsupported() -> Result<(), Box<dyn std::error::Error>> {
        let bytes = cell(9, 0x10, &[1, 0, 0, 0]);

        assert_eq!(parse_cell(&bytes).ok_or("cell did not parse")?.value, CellValue::Unsupported(9));
        Ok(())
    }

    #[test]
    fn test_parse_cell_is_none_for_a_truncated_cell() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(parse_cell(&cell(TEXT, 0x8, &[1, 0])), None);
        assert_eq!(parse_cell(&cell(NUMBER, 0x2000, &[1, 0])), None);
        Ok(())
    }

    #[test]
    fn test_row_cells_skips_empty_columns() -> Result<(), Box<dyn std::error::Error>> {
        let first = cell(TEXT, 0x8, &[1, 0, 0, 0]);
        let second = cell(TEXT, 0x8, &[2, 0, 0, 0]);
        let buffer = [first.clone(), second].concat();
        let offsets = [0u16, NO_CELL, u16::try_from(first.len())?]
            .iter()
            .flat_map(|o| o.to_le_bytes())
            .collect::<Vec<_>>();

        let cells: Vec<_> = row_cells(&offsets, &buffer).into_iter().map(|(c, cell)| (c, cell.value)).collect();

        assert_eq!(cells, vec![(0, CellValue::Text(1)), (2, CellValue::Text(2))]);
        Ok(())
    }

    #[test]
    fn test_tile_rows_start_where_the_row_tile_tree_says() -> Result<(), Box<dyn std::error::Error>> {
        let store = schema::tst::DataStore {
            row_tile_tree: Some(schema::tst::TableRbTree {
                nodes: vec![
                    schema::tst::table_rb_tree::Node { key: 0, value: 0 },
                    schema::tst::table_rb_tree::Node { key: 300, value: 1 },
                ],
            }),
            ..Default::default()
        };

        let first_row = tile_first_rows(&store);

        assert_eq!((first_row(0), first_row(1)), (0, 300));
        assert_eq!(first_row(2), 512, "a tile missing from the tree falls back to tileid × 256");
        Ok(())
    }

    #[test]
    fn test_tile_rows_without_a_tree_are_tileid_times_the_tile_size() -> Result<(), Box<dyn std::error::Error>> {
        let mut store = schema::tst::DataStore::default();
        assert_eq!(tile_first_rows(&store)(2), 512);

        store.tiles.tile_size = Some(100);
        assert_eq!(tile_first_rows(&store)(2), 200);
        Ok(())
    }

    #[test]
    fn test_format_number_without_a_format_uses_the_shortest_plain_form() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(format_number(10.0, None, &ru()), ("10".into(), false));
        assert_eq!(format_number(2.5, None, &ru()), ("2.5".into(), false));
        assert_eq!(format_number(2.5, Some(&number_format(271)), &ru()), ("2.5".into(), false), "custom format");
        Ok(())
    }

    #[test]
    fn test_a_decimal_format_applies_places_grouping_and_the_locale_separators() -> Result<(), Box<dyn std::error::Error>> {
        let format = FormatStructArchive {
            decimal_places: Some(2),
            show_thousands_separator: Some(true),
            ..number_format(DECIMAL_FORMAT)
        };
        let auto = FormatStructArchive { decimal_places: Some(AUTO_PLACES), ..number_format(DECIMAL_FORMAT) };

        assert_eq!(text(1_234_567.891, &format, &en()), "1,234,567.89");
        assert_eq!(text(1234.5, &format, &ru()), "1\u{a0}234,50");
        assert_eq!(text(123.0, &format, &en()), "123.00");
        assert_eq!(text(2.5, &auto, &ru()), "2,5");
        assert_eq!(text(10.0, &auto, &ru()), "10");
        Ok(())
    }

    #[test]
    fn test_negative_styles_are_minus_red_and_brackets() -> Result<(), Box<dyn std::error::Error>> {
        let style = |negative_style| FormatStructArchive { negative_style: Some(negative_style), ..number_format(DECIMAL_FORMAT) };

        assert_eq!(format_number(-5.0, Some(&style(0)), &en()), ("-5".into(), false));
        assert_eq!(format_number(-5.0, Some(&style(1)), &en()), ("-5".into(), true));
        assert_eq!(format_number(-5.0, Some(&style(2)), &en()), ("(5)".into(), false));
        assert_eq!(format_number(-5.0, Some(&style(3)), &en()), ("(5)".into(), true));
        assert_eq!(format_number(5.0, Some(&style(3)), &en()), ("5".into(), false));
        Ok(())
    }

    #[test]
    fn test_a_currency_format_places_the_symbol_by_the_locale_pattern() -> Result<(), Box<dyn std::error::Error>> {
        let currency = |code: &str| FormatStructArchive {
            decimal_places: Some(2),
            show_thousands_separator: Some(true),
            currency_code: Some(code.into()),
            ..number_format(CURRENCY_FORMAT)
        };
        let accounting = FormatStructArchive { use_accounting_style: Some(true), ..currency("USD") };

        assert_eq!(text(1234.5, &currency("USD"), &en()), "$1,234.50");
        assert_eq!(text(-3.0, &currency("USD"), &en()), "-$3.00");
        assert_eq!(text(1234.5, &currency("RUB"), &ru()), "1\u{a0}234,50\u{a0}₽");
        assert_eq!(text(1.0, &currency("CHF"), &en()), "CHF1.00", "no symbol: the code");
        // accounting: the symbol goes to the cell's left edge, the number keeps the right
        assert_eq!(text(-3.0, &accounting, &en()), "(3.00)");
        assert_eq!(accounting_symbol(&accounting, &en()).as_deref(), Some("$"));
        let rub = FormatStructArchive { use_accounting_style: Some(true), ..currency("RUB") };
        assert_eq!(accounting_symbol(&rub, &ru()), None, "a symbol after the number stays beside it");
        assert_eq!(text(-3.0, &rub, &ru()), "(3,00\u{a0}₽)");
        Ok(())
    }

    #[test]
    fn test_a_percent_format_scales_by_100_in_the_locale_pattern() -> Result<(), Box<dyn std::error::Error>> {
        let format = FormatStructArchive { decimal_places: Some(1), ..number_format(PERCENT_FORMAT) };
        let whole = FormatStructArchive { decimal_places: Some(0), ..number_format(PERCENT_FORMAT) };

        assert_eq!(text(0.125, &format, &en()), "12.5%");
        assert_eq!(text(0.126, &whole, &ru()), "13\u{a0}%");
        Ok(())
    }

    #[test]
    fn test_a_scientific_format_writes_a_signed_two_digit_exponent() -> Result<(), Box<dyn std::error::Error>> {
        let format = FormatStructArchive { decimal_places: Some(2), ..number_format(SCIENTIFIC_FORMAT) };

        assert_eq!(text(12345.0, &format, &en()), "1.23E+04");
        assert_eq!(text(0.00123, &format, &ru()), "1,23E-03");
        assert_eq!(text(-12345.0, &format, &en()), "-1.23E+04");
        Ok(())
    }

    #[test]
    fn test_a_fraction_format_uses_its_denominator_or_digit_limit() -> Result<(), Box<dyn std::error::Error>> {
        let accuracy = |a| FormatStructArchive { fraction_accuracy: Some(a), ..number_format(FRACTION_FORMAT) };

        assert_eq!(text(1.5, &accuracy(4), &en()), "1 2/4", "quarters stay unreduced");
        assert_eq!(text(0.5, &accuracy(2), &en()), "1/2");
        assert_eq!(text(2.0, &accuracy(2), &en()), "2");
        assert_eq!(text(0.333, &accuracy(0xFFFF_FFFF), &en()), "1/3", "up to one digit");
        assert_eq!(text(0.314, &accuracy(0xFFFF_FFFE), &en()), "27/86", "up to two digits");
        assert_eq!(text(1.999, &accuracy(0xFFFF_FFFF), &en()), "2");
        assert_eq!(text(-1.5, &accuracy(2), &en()), "-1 1/2");
        Ok(())
    }

    #[test]
    fn test_a_date_format_follows_its_icu_pattern_in_the_deck_language() -> Result<(), Box<dyn std::error::Error>> {
        let pattern = |p: &str| FormatStructArchive { date_time_format: Some(p.into()), ..number_format(261) };
        let dec_4_2026 = 818_035_200.0;
        let feb_1_2001_afternoon = f64::from(31 * 86_400 + 13 * 3600 + 5 * 60 + 9);

        assert_eq!(format_date(0.0, Some(&pattern("MMM d, y")), &en()), "Jan 1, 2001");
        assert_eq!(format_date(dec_4_2026, Some(&pattern("d MMMM y\u{202f}'г'.")), &ru()), "4 декабря 2026\u{202f}г.");
        assert_eq!(format_date(dec_4_2026, Some(&pattern("EEEE, d MMM yy")), &ru()), "пятница, 4 дек. 26");
        assert_eq!(format_date(dec_4_2026, Some(&pattern("EEE M/d")), &en()), "Fri 12/4");
        assert_eq!(format_date(feb_1_2001_afternoon, Some(&pattern("h:mm:ss a")), &en()), "1:05:09 PM");
        assert_eq!(format_date(feb_1_2001_afternoon, Some(&pattern("HH:mm 'o''clock' z")), &en()), "13:05 o'clock");
        assert_eq!(format_date(-31_708_800.0, None, &ru()), "31.12.1999", "before the epoch, locale's short date");
        assert_eq!(format_date(-31_708_800.0, None, &en()), "12/31/99");
        assert_eq!(format_date(1e300, None, &en()), format!("{}", 1e300), "out of range: plain");
        Ok(())
    }

    #[test]
    fn test_a_duration_format_uses_its_units_and_style() -> Result<(), Box<dyn std::error::Error>> {
        let duration = |style, largest, smallest| FormatStructArchive {
            duration_style: Some(style),
            duration_unit_largest: Some(largest),
            duration_unit_smallest: Some(smallest),
            ..number_format(268)
        };
        let auto = FormatStructArchive { use_automatic_duration_units: Some(true), ..duration(2, 4, 16) };

        assert_eq!(format_duration(3723.0, Some(&duration(0, 4, 16)), "en_US"), "1:02:03");
        assert_eq!(format_duration(3723.0, Some(&duration(1, 4, 16)), "en_US"), "1h 2m 3s");
        assert_eq!(format_duration(3723.0, Some(&duration(2, 4, 16)), "en_US"), "1 hour 2 minutes 3 seconds");
        assert_eq!(format_duration(3.5, Some(&duration(0, 16, 32)), "en_US"), "3.500");
        assert_eq!(format_duration(-90.0, Some(&duration(1, 8, 8)), "en_US"), "-2m");
        assert_eq!(format_duration(90.0, None, "en_US"), "1m 30s");
        assert_eq!(format_duration(7200.0, Some(&auto), "en_US"), "2 hours");
        assert_eq!(format_duration(3723.0, Some(&duration(2, 4, 16)), "ru_RU"), "1 час 2 минуты 3 секунды");
        assert_eq!(format_duration(3.5, Some(&duration(2, 16, 32)), "ru_RU"), "3 секунды 500 миллисекунд");
        Ok(())
    }
}
