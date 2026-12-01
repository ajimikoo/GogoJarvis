use std::fs;
use std::path::Path;

/// Inti jaringan saraf yang sama dengan yang dipakai aplikasi (hanya `std`).
#[allow(dead_code)]
#[path = "src/hands/intent_net.rs"]
mod intent_net;

/// Latih pengenal perintah lokal dari `data/skills/*.txt` dan simpan bobotnya di
/// OUT_DIR; `src/hands/guess.rs` menanamnya lewat `include_bytes!`.
fn train_intents() {
    let dir = Path::new("data/skills");
    println!("cargo:rerun-if-changed=data/skills");
    println!("cargo:rerun-if-changed=src/hands/intent_net.rs");
    let mut files: Vec<_> = fs::read_dir(dir)
        .expect("data/skills")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "txt"))
        .collect();
    files.sort();
    let mut samples = Vec::new();
    for path in &files {
        println!("cargo:rerun-if-changed={}", path.display());
        let label = path.file_stem().unwrap().to_string_lossy();
        let text = fs::read_to_string(path).expect("contoh perintah");
        samples.extend(intent_net::parse_examples(&text, &label));
    }
    let model = intent_net::Model::train(&samples, &intent_net::Config::default());
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("intent_model.bin");
    fs::write(out, model.to_bytes()).expect("tulis intent_model.bin");
}

fn main() {
    train_intents();
    tauri_build::build();
    // m.u.d.a / tauri-runtime-wry mengimpor TaskDialogIndirect dari comctl32 v6 yang hanya
    // dimuat via manifest [[bin]], sehingga binary test --lib perlu delay-load comctl32.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-lib=delayimp");
        println!("cargo:rustc-link-arg=/DELAYLOAD:comctl32.dll");
    }
}
