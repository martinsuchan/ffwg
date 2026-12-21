//! Port of `SheetWriter.cs`: a minimal .xlsx writer for the solver's tables
//! (ff1-results.xlsx, window-results.xlsx): typed cells, a frozen bold header, an
//! AutoFilter, and the same bytes for the same table, so a committed copy only
//! changes when its data does. One worksheet per [`Table`], in order.
//!
//! The XML parts are the same text C# writes. The zip around them is this
//! module's own (deflate by `miniz_oxide`), so the file's bytes differ from
//! C#'s while every part it holds is identical.

use std::io;
use std::path::Path;

use crate::format::{custom, n0};

/// How a column's cells are written and formatted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Integer,
    Decimal,
    Date,
    Percent,
}

/// One cell's value; a blank cell is `None` in the row.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    Int(i64),
    Float(f64),
}

impl From<&str> for Value {
    fn from(text: &str) -> Value {
        Value::Text(text.to_string())
    }
}

impl From<String> for Value {
    fn from(text: String) -> Value {
        Value::Text(text)
    }
}

impl From<i32> for Value {
    fn from(value: i32) -> Value {
        Value::Int(i64::from(value))
    }
}

impl From<i64> for Value {
    fn from(value: i64) -> Value {
        Value::Int(value)
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Value {
        Value::Float(value)
    }
}

// Style indices into cellXfs in styles.xml below.
pub const STYLE_TEXT: u32 = 0;
pub const STYLE_HEADER: u32 = 1;
pub const STYLE_INTEGER: u32 = 2;
pub const STYLE_DECIMAL: u32 = 3;
pub const STYLE_DATE: u32 = 4;
/// Integer on green (Excel's "good" fill).
pub const STYLE_GREEN: u32 = 5;
pub const STYLE_PERCENT: u32 = 6;
/// Text on green.
pub const STYLE_GREEN_TEXT: u32 = 7;

/// One worksheet. `green` picks the integer and text cells drawn on green, by
/// row and column index.
pub struct Table<'a> {
    pub name: &'a str,
    pub columns: &'a [(&'a str, Kind)],
    pub values: Vec<Vec<Option<Value>>>,
    pub green: Box<dyn Fn(usize, usize) -> bool + 'a>,
}

/// Writes atomically (temp file, then rename). Returns a warning if the file
/// could not be replaced (open in Excel), else `None`: the workbook is only a
/// view, so a locked copy must not cost a search its recorded result.
pub fn try_write(path: &Path, tables: &[Table]) -> Option<String> {
    let mut name = path.as_os_str().to_owned();
    name.push(".tmp");
    let temporary = Path::new(&name);
    let result = std::fs::write(temporary, write(tables)).and_then(|()| std::fs::rename(temporary, path));
    match result {
        Ok(()) => None,
        // .NET's UnauthorizedAccessException (ERROR_ACCESS_DENIED); every
        // other failure is its IOException.
        Err(e) if e.raw_os_error() == Some(5) && cfg!(windows) => {
            Some(format!("could not update {} - access denied", path.display()))
        }
        Err(_) => Some(format!(
            "could not update {} - it is probably open in Excel; the new workbook is at {}",
            path.display(),
            temporary.display()
        )),
    }
}

/// The workbook's bytes.
pub fn write(tables: &[Table]) -> Vec<u8> {
    let mut zip = ZipWriter::default();
    zip.add("[Content_Types].xml", &content_types(tables.len()));
    zip.add("_rels/.rels", ROOT_RELS);
    zip.add("xl/workbook.xml", &workbook(tables));
    zip.add("xl/_rels/workbook.xml.rels", &workbook_rels(tables.len()));
    zip.add("xl/styles.xml", STYLES);
    for (t, table) in tables.iter().enumerate() {
        zip.add(&format!("xl/worksheets/sheet{}.xml", t + 1), &sheet(table, t == 0));
    }

    zip.finish()
}

// ----------------------------------------------------------------- sheet --

fn sheet(table: &Table, selected: bool) -> String {
    let columns = table.columns;
    let values = &table.values;
    let last_cell = format!("{}{}", column_name(columns.len() - 1), values.len() + 1);
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    xml.push_str("<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" ");
    xml.push_str("xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">");
    xml.push_str(&format!("<dimension ref=\"A1:{last_cell}\"/>"));

    // Header row frozen: the pane splits below row 1.
    xml.push_str(if selected {
        "<sheetViews><sheetView tabSelected=\"1\" workbookViewId=\"0\">"
    } else {
        "<sheetViews><sheetView workbookViewId=\"0\">"
    });
    xml.push_str("<pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/>");
    xml.push_str("<selection pane=\"bottomLeft\" activeCell=\"A2\" sqref=\"A2\"/>");
    xml.push_str("</sheetView></sheetViews>");
    xml.push_str("<sheetFormatPr defaultRowHeight=\"15\"/>");

    xml.push_str("<cols>");
    for (c, column) in columns.iter().enumerate() {
        let width = fit_width(*column, c, values);
        xml.push_str(&format!("<col min=\"{0}\" max=\"{0}\" width=\"{width}\" customWidth=\"1\"/>", c + 1));
    }

    xml.push_str("</cols><sheetData>");

    xml.push_str("<row r=\"1\">");
    for (c, column) in columns.iter().enumerate() {
        append_text(&mut xml, &format!("{}1", column_name(c)), column.0, STYLE_HEADER);
    }

    xml.push_str("</row>");

    for (r, row) in values.iter().enumerate() {
        let row_number = r + 2;
        xml.push_str(&format!("<row r=\"{row_number}\">"));
        for (c, column) in columns.iter().enumerate() {
            // A blank cell: "not applicable" reads as empty, as in the CSV.
            let Some(value) = &row[c] else { continue };
            let cell = format!("{}{row_number}", column_name(c));
            match column.1 {
                Kind::Text => {
                    let style = if (table.green)(r, c) { STYLE_GREEN_TEXT } else { STYLE_TEXT };
                    append_text(&mut xml, &cell, &text_of(value), style);
                }
                Kind::Integer => {
                    let style = if (table.green)(r, c) { STYLE_GREEN } else { STYLE_INTEGER };
                    append_number(&mut xml, &cell, &integer_of(value), style);
                }
                Kind::Decimal => append_number(&mut xml, &cell, &custom(float_of(value), 1, 3), STYLE_DECIMAL),
                // C# double.ToString(): shortest round trip, as Rust's Display.
                Kind::Date => append_number(&mut xml, &cell, &format!("{}", float_of(value)), STYLE_DATE),
                Kind::Percent => append_number(&mut xml, &cell, &custom(float_of(value), 0, 6), STYLE_PERCENT),
            }
        }

        xml.push_str("</row>");
    }

    xml.push_str("</sheetData>");
    xml.push_str(&format!("<autoFilter ref=\"A1:{last_cell}\"/>"));
    xml.push_str(
        "<pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/>",
    );
    xml.push_str("</worksheet>");
    xml
}

fn text_of(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        Value::Int(v) => v.to_string(),
        Value::Float(v) => format!("{v}"),
    }
}

fn integer_of(value: &Value) -> String {
    match value {
        Value::Int(v) => v.to_string(),
        Value::Float(v) => format!("{v}"),
        Value::Text(text) => text.clone(),
    }
}

fn float_of(value: &Value) -> f64 {
    match value {
        Value::Float(v) => *v,
        Value::Int(v) => *v as f64,
        Value::Text(_) => f64::NAN,
    }
}

/// An ISO date (`yyyy-MM-dd`) as an Excel date serial (days since
/// 1899-12-30), or `None`.
pub fn date_serial(recorded: &str) -> Option<f64> {
    let b = recorded.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }

    let digits = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = &recorded[range];
        part.bytes().all(|d| d.is_ascii_digit()).then(|| part.parse().ok())?
    };
    let (year, month, day) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        _ => return None,
    };
    if year < 1 || day < 1 || day > days_in_month {
        return None;
    }

    Some((days_from_civil(year, month, day) - days_from_civil(1899, 12, 30)) as f64)
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn fit_width(column: (&str, Kind), index: usize, values: &[Vec<Option<Value>>]) -> usize {
    // Header text plus room for the AutoFilter button; numbers measured as
    // displayed, with their thousands separators. Lengths in UTF-16 units, as C#.
    let mut longest = column.0.encode_utf16().count() + 3;
    for row in values {
        let length = match &row[index] {
            None => 0,
            Some(Value::Text(text)) => text.encode_utf16().count(),
            Some(Value::Int(v)) => n0(*v).len(),
            Some(Value::Float(_)) if column.1 == Kind::Date => 10,
            Some(Value::Float(d)) if column.1 == Kind::Percent => custom(d * 100.0, 1, 1).len() + 1,
            Some(Value::Float(d)) => grouped(&custom(*d, 1, 1)).len(),
        };
        longest = longest.max(length);
    }

    (longest + 2).min(60)
}

/// `1234.5` as `1,234.5` (C#'s `#,##0.0`, given the `0.0` digits).
fn grouped(plain: &str) -> String {
    let (sign, rest) = plain.strip_prefix('-').map_or(("", plain), |r| ("-", r));
    let (whole, fraction) = rest.split_once('.').unwrap_or((rest, ""));
    let whole = whole.parse::<i64>().map_or_else(|_| whole.to_string(), n0);
    if fraction.is_empty() { format!("{sign}{whole}") } else { format!("{sign}{whole}.{fraction}") }
}

fn append_text(xml: &mut String, cell: &str, text: &str, style: u32) {
    xml.push_str(&format!("<c r=\"{cell}\" t=\"inlineStr\""));
    if style != 0 {
        xml.push_str(&format!(" s=\"{style}\""));
    }

    xml.push_str("><is><t xml:space=\"preserve\">");
    xml.push_str(&escape(text));
    xml.push_str("</t></is></c>");
}

fn append_number(xml: &mut String, cell: &str, number: &str, style: u32) {
    xml.push_str(&format!("<c r=\"{cell}\" s=\"{style}\"><v>{number}</v></c>"));
}

/// `0` -> `A`, `25` -> `Z`, `26` -> `AA`.
pub fn column_name(index: usize) -> String {
    let mut name = Vec::new();
    let mut i = index + 1;
    while i > 0 {
        name.push(b'A' + ((i - 1) % 26) as u8);
        i = (i - 1) / 26;
    }

    name.reverse();
    String::from_utf8(name).unwrap_or_default()
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            // XML 1.0 forbids most control characters outright.
            _ if ch >= ' ' || matches!(ch, '\t' | '\n' | '\r') => escaped.push(ch),
            _ => {}
        }
    }

    escaped
}

// ----------------------------------------------------------- fixed parts --

fn workbook(tables: &[Table]) -> String {
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    xml.push_str("<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" ");
    xml.push_str("xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">");
    xml.push_str("<bookViews><workbookView/></bookViews><sheets>");
    for (t, table) in tables.iter().enumerate() {
        xml.push_str(&format!("<sheet name=\"{}\" sheetId=\"{1}\" r:id=\"rId{1}\"/>", escape(table.name), t + 1));
    }

    // Excel keeps an AutoFilter's range in this hidden name; without it the
    // filter still works, but Excel rewrites the file on first save.
    xml.push_str("</sheets><definedNames>");
    for (t, table) in tables.iter().enumerate() {
        xml.push_str(&format!("<definedName name=\"_xlnm._FilterDatabase\" localSheetId=\"{t}\" hidden=\"1\">"));
        xml.push_str(&format!(
            "{}!$A$1:${}${}</definedName>",
            table.name,
            column_name(table.columns.len() - 1),
            table.values.len() + 1
        ));
    }

    xml.push_str("</definedNames></workbook>");
    xml
}

fn content_types(sheets: usize) -> String {
    let mut xml = String::from(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
        "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">",
        "<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>",
        "<Default Extension=\"xml\" ContentType=\"application/xml\"/>",
        "<Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>",
    ));
    for t in 1..=sheets {
        xml.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{t}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        ));
    }

    xml.push_str("<Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>");
    xml.push_str("</Types>");
    xml
}

const ROOT_RELS: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
    "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>",
    "</Relationships>",
);

fn workbook_rels(sheets: usize) -> String {
    let mut xml = String::from(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    ));
    for t in 1..=sheets {
        xml.push_str(&format!(
            "<Relationship Id=\"rId{t}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{t}.xml\"/>"
        ));
    }

    xml.push_str(&format!(
        "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
        sheets + 1
    ));
    xml.push_str("</Relationships>");
    xml
}

// cellXfs: 0 default, 1 header (bold, blue-grey fill), 2 integer "#,##0" (built-in 3),
// 3 decimal "#,##0.0", 4 date "yyyy-mm-dd", 5 integer on green (Excel's "good" fill), 6 percent "0.0%",
// 7 text on green. Number formats only fix the shape;
// Excel shows the separators of the viewer's locale (a space and a comma in Czech).
const STYLES: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
    "<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
    "<numFmts count=\"3\"><numFmt numFmtId=\"164\" formatCode=\"#,##0.0\"/><numFmt numFmtId=\"165\" formatCode=\"yyyy\\-mm\\-dd\"/><numFmt numFmtId=\"166\" formatCode=\"0.0%\"/></numFmts>",
    "<fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/><family val=\"2\"/></font>",
    "<font><b/><sz val=\"11\"/><name val=\"Calibri\"/><family val=\"2\"/></font></fonts>",
    "<fills count=\"4\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill>",
    "<fill><patternFill patternType=\"solid\"><fgColor rgb=\"FFD9E1F2\"/><bgColor indexed=\"64\"/></patternFill></fill>",
    "<fill><patternFill patternType=\"solid\"><fgColor rgb=\"FFC6EFCE\"/><bgColor indexed=\"64\"/></patternFill></fill></fills>",
    "<borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders>",
    "<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>",
    "<cellXfs count=\"8\">",
    "<xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>",
    "<xf numFmtId=\"0\" fontId=\"1\" fillId=\"2\" borderId=\"0\" xfId=\"0\" applyFont=\"1\" applyFill=\"1\"/>",
    "<xf numFmtId=\"3\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>",
    "<xf numFmtId=\"164\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>",
    "<xf numFmtId=\"165\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>",
    "<xf numFmtId=\"3\" fontId=\"0\" fillId=\"3\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\" applyFill=\"1\"/>",
    "<xf numFmtId=\"166\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>",
    "<xf numFmtId=\"0\" fontId=\"0\" fillId=\"3\" borderId=\"0\" xfId=\"0\" applyFill=\"1\"/>",
    "</cellXfs>",
    "<cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles>",
    "</styleSheet>",
);

// ------------------------------------------------------------------- zip --

/// 2000-01-01 00:00 as an MS-DOS date (C# sets every entry's LastWriteTime to
/// it, so the bytes depend only on the content).
const DOS_DATE: u16 = (20 << 9) | (1 << 5) | 1;
const DOS_TIME: u16 = 0;

/// A deflate level that `miniz_oxide` accepts (0-10); 9 is zlib's best.
const LEVEL: u8 = 9;

/// The smallest zip that Excel opens: deflated entries, sizes in the local
/// headers (no data descriptors), no zip64 (the tables are far below 4 GiB).
#[derive(Default)]
struct ZipWriter {
    bytes: Vec<u8>,
    central: Vec<u8>,
    entries: u16,
}

impl ZipWriter {
    fn add(&mut self, name: &str, content: &str) {
        let data = content.as_bytes();
        let packed = miniz_oxide::deflate::compress_to_vec(data, LEVEL);
        let crc = crc32(data);
        let offset = self.bytes.len() as u32;

        let header = |out: &mut Vec<u8>, central: bool| {
            if central {
                out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
                out.extend_from_slice(&20u16.to_le_bytes()); // made by: 2.0, MS-DOS
            } else {
                out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            }

            out.extend_from_slice(&20u16.to_le_bytes()); // needed to extract: 2.0
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&8u16.to_le_bytes()); // deflate
            out.extend_from_slice(&DOS_TIME.to_le_bytes());
            out.extend_from_slice(&DOS_DATE.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra field
            if central {
                out.extend_from_slice(&0u16.to_le_bytes()); // comment
                out.extend_from_slice(&0u16.to_le_bytes()); // disk
                out.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
                out.extend_from_slice(&0u32.to_le_bytes()); // external attributes
                out.extend_from_slice(&offset.to_le_bytes());
            }

            out.extend_from_slice(name.as_bytes());
        };
        header(&mut self.bytes, false);
        header(&mut self.central, true);
        self.bytes.extend_from_slice(&packed);
        self.entries += 1;
    }

    fn finish(mut self) -> Vec<u8> {
        let offset = self.bytes.len() as u32;
        self.bytes.extend_from_slice(&self.central);
        self.bytes.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        self.bytes.extend_from_slice(&0u16.to_le_bytes()); // this disk
        self.bytes.extend_from_slice(&0u16.to_le_bytes()); // disk with the directory
        self.bytes.extend_from_slice(&self.entries.to_le_bytes());
        self.bytes.extend_from_slice(&self.entries.to_le_bytes());
        self.bytes.extend_from_slice(&(self.central.len() as u32).to_le_bytes());
        self.bytes.extend_from_slice(&offset.to_le_bytes());
        self.bytes.extend_from_slice(&0u16.to_le_bytes()); // comment
        self.bytes
    }
}

/// CRC-32 (IEEE 802.3, reflected), as zip stores it.
fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = [0u32; 256];
        for (n, entry) in table.iter_mut().enumerate() {
            let mut c = n as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            *entry = c;
        }
        table
    });
    !data.iter().fold(!0u32, |c, &b| table[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8))
}

/// The parts of a zip, by name, in directory order: what the tests read back
/// (from this writer or from C#'s `ZipArchive`). Stored and deflated entries;
/// read through the central directory, so data descriptors do not matter.
pub fn read_zip(bytes: &[u8]) -> io::Result<Vec<(String, Vec<u8>)>> {
    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, format!("not a zip this reader handles: {what}"));
    let u16_at = |at: usize| -> io::Result<u16> {
        bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| bad("truncated"))
    };
    let u32_at = |at: usize| -> io::Result<u32> {
        bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| bad("truncated"))
    };

    let end = (0..=bytes.len().saturating_sub(22))
        .rev()
        .find(|&at| bytes[at..].starts_with(&0x0605_4b50u32.to_le_bytes()))
        .ok_or_else(|| bad("no end of central directory"))?;
    let count = u16_at(end + 10)? as usize;
    let mut at = u32_at(end + 16)? as usize;
    let mut parts = Vec::with_capacity(count);
    for _ in 0..count {
        if u32_at(at)? != 0x0201_4b50 {
            return Err(bad("central directory entry"));
        }

        let method = u16_at(at + 10)?;
        let packed_len = u32_at(at + 20)? as usize;
        let name_len = u16_at(at + 28)? as usize;
        let skip = name_len + u16_at(at + 30)? as usize + u16_at(at + 32)? as usize;
        let local = u32_at(at + 42)? as usize;
        let name =
            String::from_utf8_lossy(bytes.get(at + 46..at + 46 + name_len).ok_or_else(|| bad("name"))?).into_owned();
        at += 46 + skip;

        let start = local + 30 + u16_at(local + 26)? as usize + u16_at(local + 28)? as usize;
        let packed = bytes.get(start..start + packed_len).ok_or_else(|| bad("entry data"))?;
        let data = match method {
            0 => packed.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec(packed).map_err(|_| bad("deflate stream"))?,
            _ => return Err(bad("compression method")),
        };
        parts.push((name, data));
    }

    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_of_check_string() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn date_serials_match_excel() {
        assert_eq!(date_serial("2026-08-15"), Some(46249.0));
        assert_eq!(date_serial("1900-03-01"), Some(61.0));
        assert_eq!(date_serial("2026-02-30"), None);
        assert_eq!(date_serial(""), None);
    }

    #[test]
    fn column_names() {
        assert_eq!(column_name(0), "A");
        assert_eq!(column_name(25), "Z");
        assert_eq!(column_name(26), "AA");
    }
}
