//! File yang diseret ke Dynamic Island: cek format sebelum dilepas, lalu ambil isinya di PC
//! (tanpa internet) supaya bisa ditanyakan ke AI.
//!
//! Format yang diterima: PDF, DOCX, XLSX, PPTX, file teks/kode, dan gambar (khusus Gemini).
//! Format Office lama (DOC/XLS/PPT), PDF hasil scan, arsip, program, dan media ditolak.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

/// Batas ukuran file yang diterima.
pub const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// Batas gambar yang dikirim ke Gemini.
pub const MAX_IMAGE_BYTES: u64 = 4 * 1024 * 1024;
/// Batas teks yang dikirim ke AI (karakter).
pub const MAX_TEXT_CHARS: usize = 60_000;

const TEXT_EXTS: &[&str] = &[
    "txt", "md", "markdown", "csv", "tsv", "json", "log", "xml", "yaml", "yml", "toml", "ini",
    "cfg", "conf", "env", "html", "htm", "css", "js", "mjs", "cjs", "ts", "tsx", "jsx", "py", "rs",
    "go", "java", "kt", "kts", "c", "h", "cpp", "hpp", "cc", "cs", "php", "rb", "swift", "dart",
    "lua", "sql", "sh", "bash", "ps1", "bat", "cmd", "vue", "svelte", "srt", "vtt",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Docx,
    Xlsx,
    Pptx,
    Text,
    Image(&'static str),
}

impl Kind {
    /// Label pendek di lencana file pada pulau.
    pub fn badge(self) -> &'static str {
        match self {
            Kind::Pdf => "PDF",
            Kind::Docx => "DOC",
            Kind::Xlsx => "XLS",
            Kind::Pptx => "PPT",
            Kind::Text => "TXT",
            Kind::Image(_) => "IMG",
        }
    }
}

/// Jenis file dari ekstensinya; `None` = belum bisa dibaca.
pub fn kind(path: &Path) -> Option<Kind> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => Some(Kind::Pdf),
        "docx" => Some(Kind::Docx),
        "xlsx" | "xlsm" => Some(Kind::Xlsx),
        "pptx" => Some(Kind::Pptx),
        "png" => Some(Kind::Image("image/png")),
        "jpg" | "jpeg" => Some(Kind::Image("image/jpeg")),
        "webp" => Some(Kind::Image("image/webp")),
        e if TEXT_EXTS.contains(&e) => Some(Kind::Text),
        _ => None,
    }
}

/// Tampilan pulau saat file diseret di atasnya.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hover {
    /// File bisa dilepas (garis Cobalt); `false` = garis abu dan lepas diabaikan.
    pub ok: bool,
    pub title: String,
    pub detail: String,
    /// Lencana file: "PDF", "DOC", ... atau "?" untuk format yang ditolak.
    pub badge: &'static str,
}

/// Hal yang dibutuhkan pengecekan dari pengaturan.
#[derive(Debug, Clone, Copy)]
pub struct Ready {
    /// Ada penyedia AI dengan API key.
    pub ai: bool,
    /// Penyedia AI bisa membaca gambar (Gemini).
    pub images: bool,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string()
}

/// Nilai file yang sedang diseret, sebelum dilepas.
pub fn hover(paths: &[PathBuf], ready: Ready, en: bool) -> Hover {
    let t = |id: &str, en_text: &str| {
        if en {
            en_text.to_string()
        } else {
            id.to_string()
        }
    };
    let no = |title: String, detail: String| Hover {
        ok: false,
        title,
        detail,
        badge: "?",
    };
    let Some(path) = paths.first() else {
        return no(t("Seret file", "Drag a file"), String::new());
    };
    let name = file_name(path);
    if paths.len() > 1 {
        return no(
            t("Satu file saja", "One file at a time"),
            t(
                &format!("{} file diseret", paths.len()),
                &format!("{} files dragged", paths.len()),
            ),
        );
    }
    if path.is_dir() {
        return no(
            t("Folder belum bisa dibaca", "Folders aren't supported"),
            name,
        );
    }
    let Some(k) = kind(path) else {
        return no(
            t(
                "Format ini belum bisa dibaca",
                "This format isn't supported",
            ),
            t(
                &format!("{name} tidak bisa dibaca"),
                &format!("{name} can't be read"),
            ),
        );
    };
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut out = Hover {
        ok: true,
        title: t("Lepas di sini", "Drop here"),
        detail: name.clone(),
        badge: k.badge(),
    };
    if !ready.ai {
        out.ok = false;
        out.title = t("Isi API key dulu", "Add an API key first");
        out.detail = t("Pengaturan > Model AI", "Settings > AI Model");
    } else if size > MAX_FILE_BYTES {
        out.ok = false;
        out.title = t("File lebih dari 20 MB", "File is over 20 MB");
    } else if matches!(k, Kind::Image(_)) && !ready.images {
        out.ok = false;
        out.title = t("Gambar butuh Gemini", "Images need Gemini");
    } else if matches!(k, Kind::Image(_)) && size > MAX_IMAGE_BYTES {
        out.ok = false;
        out.title = t("Gambar lebih dari 4 MB", "Image is over 4 MB");
    }
    out
}

/// Isi file yang sudah dibaca.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub name: String,
    pub kind: Kind,
    pub body: Body,
    /// Halaman (PDF), slide (PPTX), atau sheet (XLSX).
    pub parts: Option<usize>,
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub enum Body {
    Text(String),
    Image { mime: &'static str, base64: String },
}

impl Loaded {
    /// "Laporan.pdf · 12 halaman"
    pub fn label(&self, en: bool) -> String {
        let unit = match (self.kind, en) {
            (Kind::Pdf, false) => "halaman",
            (Kind::Pdf, true) => "pages",
            (Kind::Pptx, false) => "slide",
            (Kind::Pptx, true) => "slides",
            (Kind::Xlsx, false) => "sheet",
            (Kind::Xlsx, true) => "sheets",
            _ => return self.name.clone(),
        };
        match self.parts {
            Some(n) if n > 0 => format!("{} · {n} {unit}", self.name),
            _ => self.name.clone(),
        }
    }
}

/// Baca file di PC. Pesan galat siap ditampilkan dan diucapkan.
pub fn load(path: &Path, en: bool) -> Result<Loaded, String> {
    let name = file_name(path);
    let msg = |id: String, en_text: String| if en { en_text } else { id };
    let k = kind(path).ok_or_else(|| {
        msg(
            format!("Format {name} belum bisa dibaca."),
            format!("{name} isn't a supported format."),
        )
    })?;
    let meta = std::fs::metadata(path).map_err(|_| {
        msg(
            format!("File {name} tidak bisa dibuka."),
            format!("Couldn't open {name}."),
        )
    })?;
    if meta.len() > MAX_FILE_BYTES {
        return Err(msg(
            format!("{name} lebih dari 20 MB."),
            format!("{name} is over 20 MB."),
        ));
    }
    let bytes = std::fs::read(path).map_err(|_| {
        msg(
            format!("File {name} tidak bisa dibaca."),
            format!("Couldn't read {name}."),
        )
    })?;
    let corrupt = || {
        msg(
            format!(
                "Isi {name} tidak bisa dibaca. Mungkin filenya rusak atau terkunci kata sandi."
            ),
            format!("Couldn't read {name}. It may be damaged or password protected."),
        )
    };
    let (text, parts) = match k {
        Kind::Image(mime) => {
            if bytes.len() as u64 > MAX_IMAGE_BYTES {
                return Err(msg(
                    format!("Gambar {name} lebih dari 4 MB."),
                    format!("Image {name} is over 4 MB."),
                ));
            }
            return Ok(Loaded {
                name,
                kind: k,
                body: Body::Image {
                    mime,
                    base64: crate::brain::encode_base64(&bytes),
                },
                parts: None,
                truncated: false,
            });
        }
        Kind::Text => {
            if bytes.iter().take(1024).any(|&b| b == 0) {
                return Err(corrupt());
            }
            (String::from_utf8_lossy(&bytes).into_owned(), None)
        }
        Kind::Docx => (docx_text(&bytes).ok_or_else(corrupt)?, None),
        Kind::Pptx => {
            let (text, n) = pptx_text(&bytes).ok_or_else(corrupt)?;
            (text, Some(n))
        }
        Kind::Xlsx => {
            let (text, n) = xlsx_text(&bytes).ok_or_else(corrupt)?;
            (text, Some(n))
        }
        Kind::Pdf => {
            let pages = pdf_pages(&bytes).ok_or_else(corrupt)?;
            let n = pages.len();
            let text = pages
                .iter()
                .enumerate()
                .filter(|(_, p)| !p.trim().is_empty())
                .map(|(i, p)| format!("[Halaman {}]\n{}", i + 1, p.trim()))
                .collect::<Vec<_>>()
                .join("\n\n");
            (text, Some(n))
        }
    };
    if text.trim().is_empty() {
        return Err(if k == Kind::Pdf {
            msg(
                format!("{name} sepertinya hasil scan, jadi tidak ada teks yang bisa dibaca."),
                format!("{name} looks like a scan, so there's no text to read."),
            )
        } else {
            msg(format!("{name} kosong."), format!("{name} is empty."))
        });
    }
    let (text, truncated) = clip(&text, MAX_TEXT_CHARS);
    Ok(Loaded {
        name,
        kind: k,
        body: Body::Text(text),
        parts,
        truncated,
    })
}

fn clip(text: &str, max: usize) -> (String, bool) {
    match text.char_indices().nth(max) {
        Some((cut, _)) => (text[..cut].to_string(), true),
        None => (text.to_string(), false),
    }
}

fn zip_entry(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Option<String> {
    let mut file = zip.by_name(name).ok()?;
    let mut out = String::new();
    file.read_to_string(&mut out).ok()?;
    Some(out)
}

fn docx_text(bytes: &[u8]) -> Option<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let xml = zip_entry(&mut zip, "word/document.xml")?;
    Some(xml_text(&xml, "w"))
}

fn pptx_text(bytes: &[u8]) -> Option<(String, usize)> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut slides: Vec<(u32, String)> = zip
        .file_names()
        .filter_map(|n| {
            let n = n.ok()?;
            let num = n
                .strip_prefix("ppt/slides/slide")?
                .strip_suffix(".xml")?
                .parse()
                .ok()?;
            Some((num, n.to_string()))
        })
        .collect();
    if slides.is_empty() {
        return None;
    }
    slides.sort();
    let mut out = Vec::new();
    for (num, name) in &slides {
        let xml = zip_entry(&mut zip, name)?;
        let text = xml_text(&xml, "a");
        if !text.trim().is_empty() {
            out.push(format!("[Slide {num}]\n{}", text.trim()));
        }
    }
    Some((out.join("\n\n"), slides.len()))
}

fn xlsx_text(bytes: &[u8]) -> Option<(String, usize)> {
    use calamine::{Reader, Xlsx};
    let mut book: Xlsx<_> = calamine::open_workbook_from_rs(Cursor::new(bytes)).ok()?;
    let names = book.sheet_names().to_vec();
    let mut out = String::new();
    for name in &names {
        let Ok(range) = book.worksheet_range(name) else {
            continue;
        };
        out.push_str(&format!("[Sheet {name}]\n"));
        for row in range.rows() {
            let cells: Vec<String> = row.iter().map(|c| c.to_string()).collect();
            if cells.iter().all(|c| c.trim().is_empty()) {
                continue;
            }
            out.push_str(cells.join("\t").trim_end());
            out.push('\n');
            if out.len() > MAX_TEXT_CHARS * 4 {
                break;
            }
        }
        out.push('\n');
    }
    Some((out, names.len()))
}

/// Teks per halaman PDF. Pustaka PDF bisa panik pada file aneh, jadi dijaga.
fn pdf_pages(bytes: &[u8]) -> Option<Vec<String>> {
    std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem_by_pages(bytes).ok())
        .ok()
        .flatten()
}

/// Teks dari XML Office: isi `<ns:t>`, `</ns:p>` = baris baru, `<ns:tab/>` = tab,
/// `<ns:br/>` = baris baru.
fn xml_text(xml: &str, ns: &str) -> String {
    let t_open = format!("{ns}:t");
    let p_close = format!("/{ns}:p");
    let tab = format!("{ns}:tab");
    let br = format!("{ns}:br");
    let mut out = String::new();
    let mut in_text = false;
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        if in_text {
            out.push_str(&unescape(&rest[..lt]));
        }
        let Some(gt) = rest[lt..].find('>') else {
            break;
        };
        let tag = &rest[lt + 1..lt + gt];
        let name = tag
            .trim_end_matches('/')
            .split(|c: char| c.is_whitespace())
            .next()
            .unwrap_or("");
        if name == t_open && !tag.ends_with('/') {
            in_text = true;
        } else if name == format!("/{t_open}") {
            in_text = false;
        } else if name == p_close {
            out.push('\n');
        } else if name == tab {
            out.push('\t');
        } else if name == br {
            out.push('\n');
        }
        rest = &rest[lt + gt + 1..];
    }
    out
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp..];
        let Some(semi) = after.find(';').filter(|&i| i <= 10) else {
            out.push('&');
            rest = &after[1..];
            continue;
        };
        let ent = &after[1..semi];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &after[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_with(files: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, body) in files {
                z.start_file(*name, opts).unwrap();
                z.write_all(body.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn kinds_by_extension() {
        assert_eq!(kind(Path::new("a/Laporan.PDF")), Some(Kind::Pdf));
        assert_eq!(kind(Path::new("x.docx")), Some(Kind::Docx));
        assert_eq!(kind(Path::new("x.xlsx")), Some(Kind::Xlsx));
        assert_eq!(kind(Path::new("x.pptx")), Some(Kind::Pptx));
        assert_eq!(kind(Path::new("main.rs")), Some(Kind::Text));
        assert_eq!(kind(Path::new("shot.jpg")), Some(Kind::Image("image/jpeg")));
        assert_eq!(kind(Path::new("lama.doc")), None);
        assert_eq!(kind(Path::new("backup.zip")), None);
        assert_eq!(kind(Path::new("setup.exe")), None);
        assert_eq!(kind(Path::new("tanpa-ekstensi")), None);
    }

    #[test]
    fn hover_messages() {
        let ready = Ready {
            ai: true,
            images: false,
        };
        let h = hover(&[PathBuf::from("backup.zip")], ready, false);
        assert!(!h.ok);
        assert_eq!(h.title, "Format ini belum bisa dibaca");
        assert_eq!(h.badge, "?");

        let h = hover(&[PathBuf::from("Laporan.pdf")], ready, false);
        assert!(h.ok);
        assert_eq!(h.title, "Lepas di sini");
        assert_eq!(h.detail, "Laporan.pdf");
        assert_eq!(h.badge, "PDF");

        let h = hover(&[PathBuf::from("a.png")], ready, false);
        assert!(!h.ok);
        assert_eq!(h.title, "Gambar butuh Gemini");

        let two = [PathBuf::from("a.pdf"), PathBuf::from("b.pdf")];
        assert!(!hover(&two, ready, false).ok);

        let no_ai = Ready {
            ai: false,
            images: true,
        };
        let h = hover(&[PathBuf::from("a.pdf")], no_ai, false);
        assert!(!h.ok);
        assert_eq!(h.title, "Isi API key dulu");
    }

    #[test]
    fn office_xml_text() {
        let xml = r#"<w:document><w:body><w:p><w:r><w:t>Halo</w:t></w:r><w:r><w:t xml:space="preserve"> Kak &amp; Andi</w:t></w:r></w:p><w:p><w:r><w:t>A</w:t><w:tab/><w:t>B</w:t></w:r></w:p><w:p><w:r><w:t/></w:r></w:p></w:body></w:document>"#;
        assert_eq!(xml_text(xml, "w"), "Halo Kak & Andi\nA\tB\n\n");
        assert_eq!(unescape("x &#233; &#x41; &bogus; & y"), "x é A &bogus; & y");
    }

    #[test]
    fn reads_docx_and_pptx() {
        let dir = std::env::temp_dir().join(format!("gogo-drop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let docx = dir.join("Notulen.docx");
        std::fs::write(
            &docx,
            zip_with(&[(
                "word/document.xml",
                "<w:document><w:p><w:r><w:t>Rapat jam 9</w:t></w:r></w:p></w:document>",
            )]),
        )
        .unwrap();
        let loaded = load(&docx, false).unwrap();
        match &loaded.body {
            Body::Text(t) => assert_eq!(t.trim(), "Rapat jam 9"),
            Body::Image { .. } => panic!("bukan gambar"),
        }
        assert_eq!(loaded.label(false), "Notulen.docx");

        let pptx = dir.join("Pitch.pptx");
        std::fs::write(
            &pptx,
            zip_with(&[
                (
                    "ppt/slides/slide10.xml",
                    "<p:sld><a:p><a:r><a:t>Penutup</a:t></a:r></a:p></p:sld>",
                ),
                (
                    "ppt/slides/slide2.xml",
                    "<p:sld><a:p><a:r><a:t>Masalah</a:t></a:r></a:p></p:sld>",
                ),
                (
                    "ppt/slides/slide1.xml",
                    "<p:sld><a:p><a:r><a:t>Judul</a:t></a:r></a:p></p:sld>",
                ),
            ]),
        )
        .unwrap();
        let loaded = load(&pptx, false).unwrap();
        let Body::Text(t) = &loaded.body else {
            panic!("bukan teks")
        };
        assert_eq!(
            t,
            "[Slide 1]\nJudul\n\n[Slide 2]\nMasalah\n\n[Slide 10]\nPenutup"
        );
        assert_eq!(loaded.label(false), "Pitch.pptx · 3 slide");

        let broken = dir.join("Rusak.docx");
        std::fs::write(&broken, b"bukan zip").unwrap();
        assert!(load(&broken, false).is_err());

        let txt = dir.join("catatan.txt");
        std::fs::write(&txt, "x".repeat(MAX_TEXT_CHARS + 10)).unwrap();
        let loaded = load(&txt, false).unwrap();
        assert!(loaded.truncated);

        let empty = dir.join("kosong.md");
        std::fs::write(&empty, "  \n").unwrap();
        assert!(load(&empty, false).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clip_counts_chars() {
        assert_eq!(clip("ééé", 2), ("éé".to_string(), true));
        assert_eq!(clip("ab", 2), ("ab".to_string(), false));
    }
}
