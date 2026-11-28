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
        let ctx = WhisperContext::new_with_params(model, params)
            .map_err(|e| format!("Model Whisper gagal dimuat: {e}"))?;
        let state = ctx
            .create_state()
            .map_err(|e| format!("Model Whisper gagal disiapkan: {e}"))?;
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().min(8))
            .unwrap_or(4) as i32;
        Ok(Self {
            state,
            _ctx: ctx,
            threads,
        })
    }

    /// `language`: kode ISO ("id", "en") atau "auto".
    ///
    /// Sengaja tanpa initial prompt: dengan prompt berisi contoh perintah, Whisper
    /// "mendengar" kalimat prompt itu saat yang masuk hanya bising (pernah terjadi:
    /// "Wok, matikan layar." padahal tidak ada yang bicara).
    pub fn transcribe(&mut self, audio: &[f32], language: &str) -> Result<String, String> {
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
        // Buang hasil yang kemungkinan besar bukan ucapan (bising, musik, hening).
        params.set_no_speech_thold(NO_SPEECH);
        params.set_logprob_thold(-1.0);
        params.set_temperature_inc(0.0);
        params.set_no_context(true);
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
        Ok(if is_hallucination(&text) {
            String::new()
        } else {
            text
        })
    }
}

/// Peluang "bukan ucapan" di atas ini dianggap hening/bising.
const NO_SPEECH: f32 = 0.6;

/// Kalimat yang sering dikarang Whisper dari hening atau bising (bahasa Indonesia/Inggris).
fn is_hallucination(text: &str) -> bool {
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
    use super::{clean, is_hallucination};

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
}
