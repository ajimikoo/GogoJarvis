//! Suara bawaan Windows (OneCore), mis. "Microsoft Andika" untuk Bahasa Indonesia.
//!
//! Lewat `Windows.Media.SpeechSynthesis`: offline, tanpa unduhan, dan tanpa proses
//! tambahan. Hasilnya WAV PCM 16-bit yang langsung dibaca `voice::parse_wav`.

/// Nama suara Windows untuk bahasa ini (mis. "id-ID"), kalau terpasang.
#[cfg(windows)]
pub fn voice_name(locale: &str) -> Option<String> {
    find(locale)?.DisplayName().ok().map(|n| n.to_string())
}

#[cfg(windows)]
fn find(locale: &str) -> Option<windows::Media::SpeechSynthesis::VoiceInformation> {
    use windows::Media::SpeechSynthesis::SpeechSynthesizer;
    let voices = SpeechSynthesizer::AllVoices().ok()?;
    voices.into_iter().find(|v| {
        v.Language()
            .is_ok_and(|l| l.to_string().eq_ignore_ascii_case(locale))
    })
}

/// Susun ucapan jadi WAV. `speed` 50..=200 persen (100 = normal).
#[cfg(windows)]
pub fn synthesize(text: &str, locale: &str, speed: u8) -> Result<Vec<u8>, String> {
    use windows::core::HSTRING;
    use windows::Media::SpeechSynthesis::SpeechSynthesizer;
    use windows::Storage::Streams::DataReader;

    let voice =
        find(locale).ok_or_else(|| crate::i18n::trf("winvoice_missing", &[("locale", locale)]))?;
    let err = |e: windows::core::Error| {
        crate::i18n::trf("winvoice_failed", &[("detail", &e.to_string())])
    };
    let synth = SpeechSynthesizer::new().map_err(err)?;
    synth.SetVoice(&voice).map_err(err)?;
    synth
        .Options()
        .and_then(|o| o.SetSpeakingRate(f64::from(speed.clamp(50, 200)) / 100.0))
        .map_err(err)?;
    let stream = synth
        .SynthesizeTextToStreamAsync(&HSTRING::from(text))
        .and_then(|op| op.join())
        .map_err(err)?;
    let size = u32::try_from(stream.Size().map_err(err)?)
        .map_err(|_| crate::i18n::tr("voice_too_long"))?;
    let reader =
        DataReader::CreateDataReader(&stream.GetInputStreamAt(0).map_err(err)?).map_err(err)?;
    reader
        .LoadAsync(size)
        .and_then(|op| op.join())
        .map_err(err)?;
    let mut buf = vec![0u8; size as usize];
    reader.ReadBytes(&mut buf).map_err(err)?;
    Ok(buf)
}

#[cfg(not(windows))]
pub fn voice_name(_locale: &str) -> Option<String> {
    None
}

#[cfg(not(windows))]
pub fn synthesize(_text: &str, _locale: &str, _speed: u8) -> Result<Vec<u8>, String> {
    Err(crate::i18n::tr("winvoice_windows_only"))
}
