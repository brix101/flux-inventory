//! Excel exports of the list pages: one sheet of the rows the page shows, across every page.
//!
//! A list's export handler checks the request came from the Export button
//! ([`ensure_from_export_button`]), runs the page's own query (at most [`MAX_ROWS`] + 1 rows), refuses too
//! many with [`too_many`], builds the file with [`workbook`] inside `task::spawn_blocking`, then
//! writes its history entry with [`log`] and returns [`download`].

use std::borrow::Cow;

use laravel::http::{Download, Request};
use laravel::numeric::Decimal;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;
use laravel::validation::invalid;
use rust_xlsxwriter::{ExcelDateTime, Format, Workbook, Worksheet};

use crate::audit::{self, Record};
use crate::models::Company;

/// The most rows an export writes. Larger exports are refused until Sprint 23 queues them.
pub const MAX_ROWS: usize = 10_000;

/// One value of a row. Each kind has its own Excel number format.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    /// Always written as text, so `=1+1` or `00123` stay as typed.
    Text(String),
    /// An amount or total, 2 decimals (`#,##0.00`).
    Amount(Decimal),
    /// A unit price or cost, 4 decimals (`#,##0.0000`).
    Price(Decimal),
    /// A quantity, 3 decimals (`#,##0.000`).
    Quantity(Decimal),
    /// A whole number (`#,##0`).
    Count(i64),
    /// A moment, written as an Excel date in the timezone given to [`workbook`].
    DateTime(Timestamp),
    Empty,
}

impl Cell {
    /// Text, or an empty cell for `None`.
    pub fn text(value: Option<impl Into<String>>) -> Cell {
        value.map_or(Cell::Empty, |text| Cell::Text(text.into()))
    }
}

/// What a column holds, for its width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Amount,
    Price,
    Quantity,
    Count,
    DateTime,
}

/// A column's header and kind. Money headers carry the currency ("Sale price (PHP)") and date
/// headers the timezone ("Changed at (Asia/Manila)").
#[derive(Clone, Debug)]
pub struct Column {
    pub header: String,
    pub kind: Kind,
}

impl Column {
    pub fn new(header: impl Into<String>, kind: Kind) -> Self {
        Column {
            header: header.into(),
            kind,
        }
    }
}

/// A sheet: its tab name (at most 31 characters, no `[]:*?/\`), columns and rows.
#[derive(Clone, Debug)]
pub struct Sheet {
    pub name: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Cell>>,
}

/// The `.xlsx` file of the sheet: a bold, frozen header row, then one row per row. Dates are shown
/// in `timezone`. It's slow for big sheets, so call it inside `task::spawn_blocking`.
pub fn workbook(sheet: &Sheet, timezone: &TimeZone) -> laravel::Result<Vec<u8>> {
    let mut workbook = Workbook::new();
    let worksheet = workbook.add_worksheet();
    worksheet.set_name(&sheet.name)?;
    let formats = Formats::new();

    for (col, column) in (0u16..).zip(&sheet.columns) {
        worksheet.write_string_with_format(0, col, &column.header, &formats.header)?;
        worksheet.set_column_width(col, width(column.kind))?;
    }
    worksheet.set_freeze_panes(1, 0)?;

    for (row, cells) in (1u32..).zip(&sheet.rows) {
        for (col, cell) in (0u16..).zip(cells) {
            write(worksheet, row, col, cell, &formats, timezone)?;
        }
    }

    Ok(workbook.save_to_buffer()?)
}

struct Formats {
    header: Format,
    amount: Format,
    price: Format,
    quantity: Format,
    count: Format,
    datetime: Format,
}

impl Formats {
    fn new() -> Self {
        Formats {
            header: Format::new().set_bold(),
            amount: Format::new().set_num_format("#,##0.00"),
            price: Format::new().set_num_format("#,##0.0000"),
            quantity: Format::new().set_num_format("#,##0.000"),
            count: Format::new().set_num_format("#,##0"),
            datetime: Format::new().set_num_format("yyyy-mm-dd hh:mm"),
        }
    }
}

fn write(
    worksheet: &mut Worksheet,
    row: u32,
    col: u16,
    cell: &Cell,
    formats: &Formats,
    timezone: &TimeZone,
) -> laravel::Result<()> {
    match cell {
        Cell::Text(text) => {
            worksheet.write_string(row, col, fit_in_cell(text).as_ref())?;
        }
        Cell::Amount(value) => {
            worksheet.write_number_with_format(row, col, number(value)?, &formats.amount)?;
        }
        Cell::Price(value) => {
            worksheet.write_number_with_format(row, col, number(value)?, &formats.price)?;
        }
        Cell::Quantity(value) => {
            worksheet.write_number_with_format(row, col, number(value)?, &formats.quantity)?;
        }
        Cell::Count(value) => {
            // Counts of rows stay far below 2^53, where every whole number is exact.
            #[allow(clippy::cast_precision_loss)]
            worksheet.write_number_with_format(row, col, *value as f64, &formats.count)?;
        }
        Cell::DateTime(moment) => {
            worksheet.write_datetime_with_format(row, col, excel_datetime(*moment, timezone)?, &formats.datetime)?;
        }
        Cell::Empty => {}
    }
    Ok(())
}

/// The most UTF-16 units Excel keeps in one cell.
const MAX_CELL_TEXT: usize = 32_767;

/// The text, cut to fit Excel's cell limit and ending in "…" when cut, so one long value can't fail
/// the whole file.
fn fit_in_cell(text: &str) -> Cow<'_, str> {
    if text.encode_utf16().count() <= MAX_CELL_TEXT {
        return Cow::Borrowed(text);
    }
    let mut units = '…'.len_utf16();
    let mut cut: String = text
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= MAX_CELL_TEXT
        })
        .collect();
    cut.push('…');
    Cow::Owned(cut)
}

/// The double nearest to the decimal, read from its exact text: no arithmetic on the way.
fn number(value: &Decimal) -> laravel::Result<f64> {
    Ok(value.to_string().parse::<f64>()?)
}

fn excel_datetime(moment: Timestamp, timezone: &TimeZone) -> laravel::Result<ExcelDateTime> {
    let local = moment.to_zoned_datetime(timezone.clone());
    let year = u16::try_from(local.year())?;
    let (month, day) = (u8::try_from(local.month())?, u8::try_from(local.day())?);
    let (hour, minute, second) = (
        u16::try_from(local.hour())?,
        u8::try_from(local.minute())?,
        local.second(),
    );
    Ok(ExcelDateTime::from_ymd(year, month, day)?.and_hms(hour, minute, second)?)
}

fn width(kind: Kind) -> f64 {
    match kind {
        Kind::Text => 28.0,
        Kind::Amount | Kind::Price => 16.0,
        Kind::Quantity => 14.0,
        Kind::Count => 10.0,
        Kind::DateTime => 18.0,
    }
}

/// Refuses an export the Export button didn't ask for: it fetches the file from the app's own page
/// asking for JSON (errors come back as JSON). A link or form on another site can't, so it can't
/// make a signed-in browser write a `data.exported` entry or run a large export.
pub fn ensure_from_export_button(request: &Request) -> laravel::Result<()> {
    let site = request.header("sec-fetch-site");
    let from_another_site = site.is_some_and(|site| site != "same-origin");
    let asked_here = request.wants_json() || site == Some("same-origin");
    if from_another_site || !asked_here {
        laravel::abort!(403, "Use the Export button on the list.");
    }
    Ok(())
}

/// Refuses an export of more than [`MAX_ROWS`] rows (the list query fetches one more to know).
pub fn too_many(rows: usize) -> laravel::Result<()> {
    if rows > MAX_ROWS {
        invalid!(export => "More than 10,000 rows. Narrow the filters.");
    }
    Ok(())
}

/// Writes the `data.exported` entry in the company's Audit log: the list, its filters in words and
/// the row count. Call it once the file is built, so a refused or failed export logs nothing.
pub async fn log(company: &Company, list: &str, filters: &str, rows: usize) -> laravel::Result<()> {
    let record = Record::new("company", company.id, company.name.clone(), Some(company.id));
    audit::transaction(async || {
        for (field, value) in [
            ("List", list.to_owned()),
            ("Filters", filters.to_owned()),
            ("Rows", rows.to_string()),
        ] {
            audit::change(record.clone(), "data.exported", field, None, Some(value)).await?;
        }
        Ok(())
    })
    .await
}

/// The file as a download named after the list, the company and today's date in its timezone
/// (`products-alpha-2026-12-07.xlsx`). Never cached: it holds the company's data.
pub fn download(list: &str, company: &Company, bytes: Vec<u8>) -> Download {
    let today = laravel::now()
        .timestamp()
        .to_zoned_datetime(timezone(company))
        .strftime("%Y-%m-%d");
    Download::new(format!("{list}-{}-{today}.xlsx", company.code), bytes).with_header("cache-control", "no-store")
}

/// The company's timezone, for the dates of [`workbook`] and their header.
pub fn timezone(company: &Company) -> TimeZone {
    TimeZone::get(&company.timezone).unwrap_or(TimeZone::UTC)
}
