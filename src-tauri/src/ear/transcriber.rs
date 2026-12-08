//! Speech-to-text lokal dengan whisper.cpp (lewat whisper-rs).

use std::path::Path;
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

pub struct Transcriber {
    // `state` meminjam data dari `_ctx` secara internal; urutan field menjaga `state` di-drop dulu.
    state: WhisperState,
    _ctx: WhisperContext,
    threads: i32,
}

impl Transcriber {
    pub fn load(model: &Path, use_gpu: bool) -> Result<Self, String> {
        let mut params = WhisperContextParameters::default();
        params.use_gpu(use_gpu);
        let ctx = WhisperContext::new_with_params(model, params).map_err(|e| {
            crate::i18n::trf(
                "model_load_failed",
                &[("name", "Whisper"), ("detail", &e.to_string())],
            )
        })?;
        let state = ctx.create_state().map_err(|e| {
            crate::i18n::trf(
                "model_prepare_failed",
                &[("name", "Whisper"), ("detail", &e.to_string())],
            )
        })?;
        // Setengah dari thread logis ≈ jumlah core fisik; thread hyperthreading hampir
        // tidak mempercepat Whisper tapi membuat pemakaian CPU terlihat tinggi.
        let threads = std::thread::available_parallelism()
            .map(|n| (n.get() / 2).clamp(2, 6))
            .unwrap_or(4) as i32;
        Ok(Self {
            state,
            _ctx: ctx,
            threads,
        })
    }

    /// `language`: kode ISO ("id", "en") atau "auto".
    ///
    /// Prompt kamus opsional hanya dikirim bila audio asli cukup panjang (`>= 1` detik) agar
    /// Whisper tidak berhalusinasi mengulang isi prompt saat menangkap bising singkat.
    pub fn transcribe(
        &mut self,
        audio: &[f32],
        language: &str,
        initial_prompt: Option<&str>,
    ) -> Result<String, String> {
        let enough_speech = audio.len() >= 16_000;
        // Whisper butuh minimal ~1 detik; tambahkan hening agar ucapan pendek tetap terbaca.
        let mut padded;
        let audio = if audio.len() < 16_000 {
            padded = audio.to_vec();
            padded.resize(16_000 + 1_600, 0.0);
            &padded[..]
        } else {
            audio
        };

        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_n_threads(self.threads);
        params.set_language(Some(language));
        let applied_prompt = if enough_speech {
            initial_prompt.map(str::trim).filter(|p| !p.is_empty())
        } else {
            None
        };
        if let Some(prompt) = applied_prompt {
            params.set_initial_prompt(prompt);
        }
        // Buang hasil yang kemungkinan besar bukan ucapan (bising, musik, hening).
        params.set_no_speech_thold(NO_SPEECH);
        params.set_logprob_thold(-1.0);
        params.set_temperature_inc(0.0);
        params.set_no_context(true);
        // Encoder Whisper selalu mengolah jendela 30 detik. Untuk perintah suara yang
        // hanya beberapa detik itu buang tenaga: batasi konteks sesuai panjang audio
        // (50 frame per detik) plus cadangan. Jauh lebih ringan di CPU.
        params.set_audio_ctx(audio_ctx(audio.len()));
        params.set_single_segment(true);
        params.set_no_timestamps(true);
        params.set_suppress_blank(true);
        params.set_suppress_nst(true);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);

        self.state
            .full(params, audio)
            .map_err(|e| format!("Transkripsi gagal: {e}"))?;

        let mut text = String::new();
        for seg in self.state.as_iter() {
            if seg.no_speech_probability() > NO_SPEECH {
                continue;
            }
            if let Ok(s) = seg.to_str_lossy() {
                text.push_str(&s);
            }
        }
        let text = clean(&text);
        Ok(
            if is_hallucination(&text) || is_prompt_echo(&text, applied_prompt) {
                String::new()
            } else {
                text
            },
        )
    }
}

/// Peluang "bukan ucapan" di atas ini dianggap hening/bising.
/// Konteks encoder untuk `samples` (16 kHz): 1 frame = 20 ms, minimum ~7,7 dtk agar akurasi
/// tidak turun, maksimum 1500 (30 dtk, nilai bawaan Whisper).
fn audio_ctx(samples: usize) -> i32 {
    let frames = samples / 320;
    (frames + 128).clamp(384, 1500) as i32
}

pub const NO_SPEECH: f32 = 0.75;

/// Kalimat yang sering dikarang Whisper dari hening atau bising (bahasa Indonesia/Inggris).
pub fn is_hallucination(text: &str) -> bool {
    let t: String = text
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect();
    let t = t.trim();
    const KNOWN: [&str; 10] = [
        "terima kasih",
        "terima kasih sudah menonton",
        "terima kasih telah menonton",
        "sampai jumpa",
        "thank you",
        "thanks for watching",
        "thank you for watching",
        "you",
        "hmm",
        "subtitle by",
    ];
    t.is_empty() || KNOWN.iter().any(|k| t == *k || t.starts_with("subtitle"))
}

/// True kalau hasil STT sekadar memantulkan kembali prompt kamus alih-alih ucapan nyata.
pub fn is_prompt_echo(text: &str, prompt: Option<&str>) -> bool {
    let Some(prompt) = prompt.map(str::trim).filter(|p| !p.is_empty()) else {
        return false;
    };
    let clean_text = text.trim().trim_end_matches(['.', ',', ':', ' ']);
    let clean_prompt = prompt.trim_end_matches(['.', ',', ':', ' ']);
    if clean_text.is_empty() {
        return false;
    }
    let low = clean_text.to_lowercase();
    let prompt_low = clean_prompt.to_lowercase();
    for prefix in [
        "ejaan khusus:",
        "custom spelling:",
        "daftar ejaan istilah/nama bila terdengar:",
    ] {
        if low == prefix.trim_end_matches(':') || low.starts_with(prefix) {
            return true;
        }
        if let Some(rest) = prompt_low.strip_prefix(prefix) {
            let body = rest.trim();
            return body.split(',').count() >= 3 && low == body;
        }
    }
    prompt_low.split(',').count() >= 3 && low == prompt_low
}

/// Buang penanda non-ucapan Whisper seperti "[BLANK_AUDIO]" atau "(musik)".
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut depth, mut in_star) = (0usize, false);
    for c in text.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            '*' => in_star = !in_star,
            _ if depth == 0 && !in_star => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::{audio_ctx, clean, is_hallucination};

    #[test]
    fn audio_ctx_scales_with_length() {
        assert_eq!(audio_ctx(16_000), 384);
        assert_eq!(audio_ctx(16_000 * 10), 628);
        assert_eq!(audio_ctx(16_000 * 40), 1500);
    }

    #[test]
    fn drops_common_hallucinations() {
        assert!(is_hallucination("Terima kasih."));
        assert!(is_hallucination("Hmm?"));
        assert!(!is_hallucination("Jarvis, buka Chrome."));
    }

    #[test]
    fn strips_markers() {
        assert_eq!(clean(" [BLANK_AUDIO] "), "");
        assert_eq!(clean("(musik) Jarvis, buka Chrome"), "Jarvis, buka Chrome");
        assert_eq!(clean("*batuk* halo"), "halo");
    }

    #[test]
    fn drops_prompt_echo() {
        let p = Some("Ejaan khusus: Budi, GogoJarvis, Rust");
        assert!(super::is_prompt_echo(
            "Ejaan khusus: Budi, GogoJarvis, Rust.",
            p
        ));
        assert!(super::is_prompt_echo("Budi, GogoJarvis, Rust", p));
        assert!(!super::is_prompt_echo("Kirim pesan ke Budi", p));

        // Satu istilah asli (mis. dikte "TypeScript.") tidak boleh dibuang sebagai pantulan prompt.
        let single_en = Some("Custom spelling: TypeScript");
        assert!(!super::is_prompt_echo("TypeScript.", single_en));
        assert!(super::is_prompt_echo(
            "Custom spelling: TypeScript.",
            single_en
        ));
        assert!(!super::is_prompt_echo("TypeScript.", Some("TypeScript")));
    }
}
