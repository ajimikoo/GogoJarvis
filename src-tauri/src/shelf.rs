//! Pengelola Drop Shelf (seret-lepas berkas bergaya AirDrop ke Dynamic Island).
//!
//! Memvalidasi path berkas biasa secara ketat (menolak path UNC jaringan, symlink,
//! direktori, dan berkas eksekusi) serta mengekstrak ringkasan teks aman dari berkas
//! teks/kode dan Office (DOCX, PPTX, XLSX) memakai batas ukuran anti zip-bomb.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use crate::overlay::ShelfItem;

pub const MAX_READ_BYTES: u64 = 10 * 1024 * 1024;
pub const MAX_TEXT_CHARS: usize = 24_000;

const TEXT_EXTS: &[&str] = &[
    "txt", "md", "markdown", "csv", "tsv", "json", "log", "xml", "yaml", "yml", "toml", "ini",
    "cfg", "conf", "html", "htm", "css", "js", "ts", "tsx", "jsx", "py", "rs", "go", "java", "c",
    "h", "cpp", "hpp", "cs", "php", "rb", "swift", "sql", "srt", "vtt",
];

const SAFE_SHELL_PREVIEW_EXTS: &[&str] = &[
    "txt", "md", "markdown", "csv", "tsv", "json", "log", "xml", "yaml", "yml", "toml", "pdf",
    "docx", "xlsx", "pptx", "png", "jpg", "jpeg", "webp", "gif", "svg", "mp3", "wav", "m4a",
];

pub fn format_size(bytes: u64) -> String {
    let kb = (bytes / 1024).max(1);
    if kb >= 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{kb} KB")
    }
}

pub fn validate_regular_file(path: &Path) -> Option<(PathBuf, String, u64)> {
    let raw = path.to_str()?;
    if raw.is_empty() || raw.starts_with("\\\\") || !path.is_absolute() {
        return None;
    }
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return None;
    }
    let name = path.file_name()?.to_str()?.trim().to_string();
    if name.is_empty() {
        return None;
    }
    Some((path.to_path_buf(), name, meta.len()))
}

pub fn build_shelf_items(paths: &[PathBuf]) -> Vec<ShelfItem> {
    paths
        .iter()
        .filter_map(|p| {
            let (clean, name, bytes) = validate_regular_file(p)?;
            Some(ShelfItem {
                path: clean,
                name,
                size_label: format_size(bytes),
            })
        })
        .take(24)
        .collect()
}

pub fn can_safe_open(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .is_some_and(|ext| SAFE_SHELL_PREVIEW_EXTS.contains(&ext.as_str()))
}

/// Ekstrak cuplikan teks aman untuk dibaca AI Jarvis; `None` untuk berkas biner/tak didukung.
pub fn extract_text_preview(path: &Path) -> Result<Option<String>, String> {
    let (clean, name, size) = validate_regular_file(path)
        .ok_or_else(|| "Berkas tidak valid atau tidak ditemukan.".to_string())?;
    let ext = clean
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_text = TEXT_EXTS.contains(&ext.as_str());
    let is_office = matches!(ext.as_str(), "docx" | "pptx" | "xlsx" | "xlsm");
    if !is_text && !is_office {
        return Ok(None);
    }
    if size > MAX_READ_BYTES {
        return Err(format!("{name} melebihi batas baca 10 MB."));
    }
    let bytes = std::fs::read(&clean).map_err(|_| format!("Tidak dapat membaca {name}."))?;
    let raw_text = match ext.as_str() {
        "docx" => docx_text(&bytes).ok_or_else(|| format!("Isi {name} tidak valid."))?,
        "pptx" => pptx_text(&bytes).ok_or_else(|| format!("Isi {name} tidak valid."))?,
        "xlsx" | "xlsm" => xlsx_text(&bytes).ok_or_else(|| format!("Isi {name} tidak valid."))?,
        _ => {
            if bytes.iter().take(1024).any(|&b| b == 0) {
                return Ok(None);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        }
    };
    let clipped: String = raw_text.chars().take(MAX_TEXT_CHARS).collect();
    if clipped.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some(clipped))
}

fn read_zip_entry(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Option<String> {
    const MAX_ENTRY_BYTES: u64 = 8 * 1024 * 1024;
    let file = zip.by_name(name).ok()?;
    if file.size() > MAX_ENTRY_BYTES {
        return None;
    }
    let mut out = String::new();
    file.take(MAX_ENTRY_BYTES).read_to_string(&mut out).ok()?;
    Some(out)
}

fn docx_text(bytes: &[u8]) -> Option<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    if zip.len() > 1024 {
        return None;
    }
    let xml = read_zip_entry(&mut zip, "word/document.xml")?;
    Some(xml_text(&xml, &["w:t"], &["/w:p"]))
}

fn pptx_text(bytes: &[u8]) -> Option<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    if zip.len() > 1024 {
        return None;
    }
    let mut slides: Vec<(u32, String)> = zip
        .file_names()
        .filter_map(|res| {
            let n = res.ok()?;
            let num = n
                .strip_prefix("ppt/slides/slide")?
                .strip_suffix(".xml")?
                .parse()
                .ok()?;
            Some((num, n.to_string()))
        })
        .collect();
    slides.sort();
    let mut out = Vec::new();
    for (num, name) in slides.iter().take(60) {
        if let Some(xml) = read_zip_entry(&mut zip, name) {
            let t = xml_text(&xml, &["a:t"], &["/a:p"]);
            if !t.trim().is_empty() {
                out.push(format!("[Slide {num}]\n{}", t.trim()));
            }
        }
    }
    Some(out.join("\n\n"))
}

#[derive(serde::Deserialize, Default)]
struct SpreadsheetString {
    #[serde(default)]
    t: String,
    #[serde(rename = "r", default)]
    runs: Vec<SpreadsheetRun>,
}

#[derive(serde::Deserialize)]
struct SpreadsheetRun {
    #[serde(default)]
    t: String,
}

impl SpreadsheetString {
    fn into_text(self) -> String {
        let mut text = self.t;
        for run in self.runs {
            text.push_str(&run.t);
        }
        text
    }
}

#[derive(serde::Deserialize)]
struct SharedStrings {
    #[serde(rename = "si", default)]
    entries: Vec<SpreadsheetString>,
}

#[derive(serde::Deserialize)]
struct Worksheet {
    #[serde(rename = "sheetData")]
    data: SheetData,
}

#[derive(serde::Deserialize)]
struct SheetData {
    #[serde(rename = "row", default)]
    rows: Vec<SheetRow>,
}

#[derive(serde::Deserialize)]
struct SheetRow {
    #[serde(rename = "c", default)]
    cells: Vec<SheetCell>,
}

#[derive(serde::Deserialize)]
struct SheetCell {
    #[serde(rename = "@r", default)]
    reference: String,
    #[serde(rename = "@t", default)]
    kind: String,
    #[serde(default)]
    v: String,
    #[serde(rename = "is", default)]
    inline: SpreadsheetString,
}

fn xlsx_text(bytes: &[u8]) -> Option<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    if zip.len() > 1024 {
        return None;
    }
    let shared = match read_zip_entry(&mut zip, "xl/sharedStrings.xml") {
        Some(xml) => quick_xml::de::from_str::<SharedStrings>(&xml)
            .ok()?
            .entries
            .into_iter()
            .map(SpreadsheetString::into_text)
            .collect::<Vec<_>>(),
        None => Vec::new(),
    };
    let mut sheets: Vec<_> = zip
        .file_names()
        .filter_map(|name| {
            let name = name.ok()?;
            let index = name
                .strip_prefix("xl/worksheets/sheet")?
                .strip_suffix(".xml")?;
            Some((index.parse::<u32>().ok()?, name.to_string()))
        })
        .collect();
    sheets.sort();
    let mut out = String::new();
    for (index, name) in sheets.into_iter().take(12) {
        let xml = read_zip_entry(&mut zip, &name)?;
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&format!("Sheet {index}\n"));
        append_sheet(&mut out, &xml, &shared)?;
        if out.len() >= MAX_TEXT_CHARS * 4 {
            break;
        }
    }
    Some(out)
}

fn append_sheet(out: &mut String, xml: &str, shared: &[String]) -> Option<()> {
    let sheet = quick_xml::de::from_str::<Worksheet>(xml).ok()?;
    for row in sheet.data.rows {
        let mut next_column = 0;
        for cell in row.cells {
            let column = cell
                .reference
                .bytes()
                .take_while(u8::is_ascii_uppercase)
                .fold(0usize, |n, ch| {
                    n.saturating_mul(26)
                        .saturating_add(usize::from(ch - b'A' + 1))
                });
            let column = column
                .checked_sub(1)
                .filter(|col| *col < 16_384)
                .unwrap_or(next_column);
            for _ in next_column..column {
                out.push('\t');
            }
            let value = match cell.kind.as_str() {
                "s" => cell
                    .v
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| shared.get(i))
                    .cloned()
                    .unwrap_or_default(),
                "inlineStr" => cell.inline.into_text(),
                "b" if cell.v == "1" => "TRUE".to_string(),
                "b" if cell.v == "0" => "FALSE".to_string(),
                _ => cell.v,
            };
            out.push_str(&value.replace(['\n', '\r', '\t'], " "));
            out.push('\t');
            next_column = column + 1;
            if out.len() >= MAX_TEXT_CHARS * 4 {
                return Some(());
            }
        }
        if next_column > 0 {
            out.pop();
            out.push('\n');
        }
    }
    Some(())
}

#[cfg(test)]
#[test]
fn xlsx_preserves_cell_positions_and_decodes_strings() {
    let shared = quick_xml::de::from_str::<SharedStrings>(
        r#"<sst><si><t>unused</t></si><si><r><t>Tea &amp; </t></r><r><t>coffee</t></r></si></sst>"#,
    )
    .unwrap()
    .entries
    .into_iter()
    .map(SpreadsheetString::into_text)
    .collect::<Vec<_>>();
    let mut text = String::new();
    append_sheet(
        &mut text,
        r#"<worksheet><sheetData><row><c r="A1" t="s"><v>1</v></c><c r="C1"><v>42</v></c></row><row><c r="A2" t="inlineStr"><is><t>Price</t></is></c><c r="B2" t="b"><v>1</v></c></row></sheetData></worksheet>"#,
        &shared,
    )
    .unwrap();
    assert_eq!(text, "Tea & coffee\t\t42\nPrice\tTRUE\n");
}

fn xml_text(xml: &str, text_tags: &[&str], break_tags: &[&str]) -> String {
    let mut out = String::new();
    let mut in_text = false;
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        if in_text {
            let chunk = &rest[..lt];
            out.push_str(
                &chunk
                    .replace("&amp;", "&")
                    .replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&quot;", "\"")
                    .replace("&apos;", "'"),
            );
        }
        let Some(gt) = rest[lt..].find('>') else {
            break;
        };
        let tag = rest[lt + 1..lt + gt].trim();
        let name = tag.split_whitespace().next().unwrap_or("");
        let clean_close = name.trim_end_matches('/');
        if text_tags.contains(&clean_close) && !tag.ends_with('/') {
            in_text = true;
        } else if name.starts_with('/') {
            in_text = false;
            if break_tags.contains(&name) && !out.ends_with('\n') {
                out.push('\n');
            }
        }
        rest = &rest[lt + gt + 1..];
        if out.len() >= MAX_TEXT_CHARS * 2 {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes_and_blocks_unc_or_executables() {
        assert_eq!(format_size(512), "1 KB");
        assert_eq!(format_size(420 * 1024), "420 KB");
        assert_eq!(format_size(1_572_864), "1.5 MB");
        assert!(validate_regular_file(Path::new(r"\\evil\share\file.txt")).is_none());
        assert!(validate_regular_file(Path::new("relative.txt")).is_none());
        assert!(can_safe_open(Path::new("laporan.pdf")));
        assert!(!can_safe_open(Path::new("virus.exe")));
        assert!(!can_safe_open(Path::new("run.bat")));
    }
}
