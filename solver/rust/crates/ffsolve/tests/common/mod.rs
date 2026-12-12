//! Shared helpers for the ffsolve integration tests.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ff_physics::Corpus;

/// A fresh directory under `%TEMP%\<prefix>...` (C# `Path.GetTempPath()` +
/// a GUID), deleted when dropped, so a test can never write over the real
/// record in solver/docs.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(parent: &str, prefix: &str) -> TempDir {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let unique = format!("{prefix}{}-{}-{nanos}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(parent).join(unique);
        std::fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// C# `TemporaryCorpus`: a throwaway corpus in the temp directory with an
/// empty level directory (the derived columns are then all zero).
#[allow(dead_code)]
pub fn temporary_corpus() -> (Corpus, TempDir) {
    let root = TempDir::new("ffsolve-tests", "");
    let levels = root.path().join("levels");
    std::fs::create_dir_all(&levels).unwrap();
    let corpus = Corpus::resolve(Some(&levels), Some(&root.path().join("solution"))).unwrap();
    (corpus, root)
}

/// `Assert.AreEqual(expected, actual, delta)`.
#[allow(dead_code)]
pub fn close(expected: f64, actual: f64, delta: f64) -> bool {
    (expected - actual).abs() <= delta
}

/// One cell of a worksheet part, as the C# tests read it with XDocument: its
/// style (`s`), type (`t`) and value (the `<v>` number or the inline text).
#[allow(dead_code)]
#[derive(Debug, Default)]
pub struct SheetCell {
    pub s: Option<String>,
    pub t: Option<String>,
    pub value: String,
}

/// A workbook part's text, by name.
#[allow(dead_code)]
pub fn xlsx_part(xlsx: &[u8], name: &str) -> String {
    let parts = ffsolve::sheet_writer::read_zip(xlsx).expect("the workbook should be a zip");
    let (_, data) = parts.into_iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("missing part {name}"));
    String::from_utf8(data).expect("parts are UTF-8")
}

/// Every `<c>` of a worksheet part by its reference (`A1`).
#[allow(dead_code)]
pub fn sheet_cells(sheet: &str) -> std::collections::HashMap<String, SheetCell> {
    let attribute = |tag: &str, name: &str| -> Option<String> {
        let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        Some(tag[start..start + tag[start..].find('"')?].to_string())
    };
    let unescape =
        |text: &str| text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&");
    let mut cells = std::collections::HashMap::new();
    for chunk in sheet.split("<c ").skip(1) {
        let tag_end = chunk.find('>').unwrap();
        let tag = format!(" {}", &chunk[..tag_end]);
        let body = &chunk[tag_end + 1..chunk.find("</c>").unwrap_or(tag_end + 1)];
        let inner = |open: &str, close: &str| {
            body.find(open).map(|i| {
                let from = i + body[i..].find('>').unwrap() + 1;
                unescape(&body[from..from + body[from..].find(close).unwrap()])
            })
        };
        let value = inner("<v", "</v>").or_else(|| inner("<t", "</t>")).unwrap_or_default();
        cells.insert(
            attribute(&tag, "r").unwrap(),
            SheetCell { s: attribute(&tag, "s"), t: attribute(&tag, "t"), value },
        );
    }

    cells
}
