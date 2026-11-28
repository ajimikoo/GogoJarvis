//! Satu klien HTTP untuk seluruh Jarvis. Koneksi (dan jabat tangan TLS) ke Groq/Gemini/
//! OpenRouter dipakai ulang, jadi perintah berikutnya tidak menunggu sambungan baru.

use std::sync::OnceLock;
use std::time::Duration;

pub fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(90))
            .build()
            .unwrap_or_default()
    })
}
