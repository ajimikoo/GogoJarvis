//! Cari lagu Spotify supaya "putar Hindia di Spotify" bisa membuka `spotify:track:…`
//! di aplikasi Spotify yang sudah login.
//!
//! Bawaan: tanya Worker Jarvis (`worker/spotify-search`), yang menyimpan Client ID/Secret
//! sebagai secret Cloudflare. Opsional: Client ID/Secret milik pengguna sendiri, disimpan di
//! Windows Credential Manager. Keduanya tidak pernah ada di kode atau repo.
//! Hanya untuk MENCARI lagu, bukan mengontrol akun, jadi tidak perlu login/Premium.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::brain::KEYRING_SERVICE;

const ID_KEY: &str = "spotify-client-id";
const SECRET_KEY: &str = "spotify-client-secret";

/// Alamat Worker pencarian (bukan rahasia). Bisa diisi saat build lewat env
/// `JARVIS_SPOTIFY_PROXY`; kosong = hanya pakai Client ID milik pengguna.
const PROXY: &str = match option_env!("JARVIS_SPOTIFY_PROXY") {
    Some(url) => url,
    None => "",
};

fn get(key: &str) -> Option<String> {
    keyring::Entry::new(KEYRING_SERVICE, key)
        .ok()?
        .get_password()
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn put(key: &str, value: &str) -> Result<(), String> {
    let e = keyring::Entry::new(KEYRING_SERVICE, key).map_err(|e| e.to_string())?;
    let value = value.trim();
    if value.is_empty() {
        match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(format!("Data Spotify tidak bisa dihapus: {err}")),
        }
    } else {
        e.set_password(value)
            .map_err(|err| format!("Data Spotify tidak bisa disimpan: {err}"))
    }
}

/// Client ID dan Secret milik pengguna sudah diisi.
pub fn own_credentials() -> bool {
    get(ID_KEY).is_some() && get(SECRET_KEY).is_some()
}

/// Pencarian lagu tersedia (Client ID sendiri atau Worker bawaan).
pub fn configured() -> bool {
    own_credentials() || !PROXY.is_empty()
}

/// Simpan dari Pengaturan. Kosongkan keduanya untuk menghapus.
pub fn set_credentials(id: &str, secret: &str) -> Result<(), String> {
    put(ID_KEY, id)?;
    put(SECRET_KEY, secret)?;
    *TOKEN.lock().unwrap() = None;
    Ok(())
}

static TOKEN: Mutex<Option<(String, Instant)>> = Mutex::new(None);

async fn token(client: &reqwest::Client) -> Result<String, String> {
    if let Some((t, until)) = TOKEN.lock().unwrap().clone() {
        if Instant::now() < until {
            return Ok(t);
        }
    }
    let (Some(id), Some(secret)) = (get(ID_KEY), get(SECRET_KEY)) else {
        return Err("Client ID / Secret Spotify belum diisi di Pengaturan.".into());
    };
    let resp = client
        .post("https://accounts.spotify.com/api/token")
        .basic_auth(id, Some(secret))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body("grant_type=client_credentials")
        .send()
        .await
        .map_err(|e| format!("Tidak bisa menghubungi Spotify: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "Client ID / Secret Spotify ditolak (kode {}).",
            resp.status().as_u16()
        ));
    }
    let body: Value = resp.json().await.map_err(|e| e.to_string())?;
    let t = body["access_token"]
        .as_str()
        .ok_or("Jawaban token Spotify tidak dikenal")?
        .to_string();
    let secs = body["expires_in"]
        .as_u64()
        .unwrap_or(3600)
        .saturating_sub(60);
    *TOKEN.lock().unwrap() = Some((t.clone(), Instant::now() + Duration::from_secs(secs)));
    Ok(t)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub uri: String,
    pub name: String,
    pub artist: String,
}

/// Lagu teratas untuk `query` (judul, penyanyi, atau keduanya).
pub async fn search(query: &str) -> Result<Track, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(6))
        .build()
        .map_err(|e| e.to_string())?;
    if !own_credentials() && !PROXY.is_empty() {
        return search_proxy(&client, query).await;
    }
    let token = token(&client).await?;
    let url = format!(
        "https://api.spotify.com/v1/search?type=track&limit=1&market=ID&q={}",
        crate::hands::url_encode(query)
    );
    let resp = client
        .get(url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| format!("Tidak bisa menghubungi Spotify: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "Pencarian Spotify gagal (kode {}).",
            resp.status().as_u16()
        ));
    }
    let body: Value = resp.json().await.map_err(|e| e.to_string())?;
    first_track(&body).ok_or_else(|| format!("Lagu “{query}” tidak ditemukan di Spotify."))
}

async fn search_proxy(client: &reqwest::Client, query: &str) -> Result<Track, String> {
    let url = format!(
        "{}/search?q={}",
        PROXY.trim_end_matches('/'),
        crate::hands::url_encode(query)
    );
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Tidak bisa menghubungi pencarian Spotify: {e}"))?;
    match resp.status().as_u16() {
        200 => {}
        404 => return Err(format!("Lagu “{query}” tidak ditemukan di Spotify.")),
        429 => return Err("Pencarian Spotify sedang dibatasi, coba lagi sebentar.".into()),
        code => return Err(format!("Pencarian Spotify gagal (kode {code}).")),
    }
    let v: Value = resp.json().await.map_err(|e| e.to_string())?;
    proxy_track(&v).ok_or_else(|| "Jawaban pencarian Spotify tidak dikenal.".into())
}

fn proxy_track(v: &Value) -> Option<Track> {
    Some(Track {
        uri: v["uri"].as_str()?.to_string(),
        name: v["name"].as_str()?.to_string(),
        artist: v["artist"].as_str().unwrap_or("").to_string(),
    })
    .filter(|t| t.uri.starts_with("spotify:track:"))
}

fn first_track(body: &Value) -> Option<Track> {
    let t = body.pointer("/tracks/items/0")?;
    Some(Track {
        uri: t["uri"].as_str()?.to_string(),
        name: t["name"].as_str()?.to_string(),
        artist: t
            .pointer("/artists/0/name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

/// Versi blocking untuk thread "tangan".
pub fn search_blocking(query: &str) -> Result<Track, String> {
    tauri::async_runtime::block_on(search(query))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_first_track() {
        let body = json!({"tracks": {"items": [{
            "uri": "spotify:track:abc",
            "name": "Evaluasi",
            "artists": [{"name": "Hindia"}]
        }]}});
        assert_eq!(
            first_track(&body),
            Some(Track {
                uri: "spotify:track:abc".into(),
                name: "Evaluasi".into(),
                artist: "Hindia".into()
            })
        );
        assert_eq!(first_track(&json!({"tracks": {"items": []}})), None);
    }
}
