//! Klasifikasi ikon notifikasi sistem Windows untuk Dynamic Island.
//! Logika murni (string saja), terpisah dari penggambaran Win32/Direct2D.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatteryNotice {
    Low,
    Full,
    Normal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SystemNotifyIcon {
    Usb,
    Headset { connected: bool },
    Bluetooth,
    Battery { level: BatteryNotice },
    Audio,
    Wifi,
    Storage,
    Security,
    Display,
    Camera,
    Update,
    Share,
    WindowsGeneric,
}

fn contains_word(haystack: &str, word: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut from = 0;
    while let Some(rel) = haystack[from..].find(word) {
        let start = from + rel;
        let end = start + word.len();
        let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        from = start + word.len().max(1);
    }
    false
}

fn has_any_phrase(haystack: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|&p| {
        if p.len() <= 4 && p.bytes().all(|b| b.is_ascii_alphanumeric()) {
            contains_word(haystack, p)
        } else {
            haystack.contains(p)
        }
    })
}

fn is_windows_system_notify(id_lower: &str, app: &str) -> bool {
    app.eq_ignore_ascii_case("Windows")
        || app.eq_ignore_ascii_case("Windows Security")
        || id_lower.starts_with("windows.")
        || id_lower.starts_with("microsoft.windows.")
        || id_lower == "consentcoordinator"
}

pub(crate) fn classify_system_notify_icon(
    primary_id: &str,
    app: &str,
    title: &str,
    body: &str,
) -> Option<SystemNotifyIcon> {
    let id = primary_id.to_ascii_lowercase();
    let win_sys = is_windows_system_notify(&id, app);
    let tray_aumid = id.starts_with("notifyicongenerated");
    if !win_sys && !tray_aumid {
        return None;
    }
    let text = format!("{title} {body}").to_ascii_lowercase();

    if has_any_phrase(
        &text,
        &[
            "headset",
            "headphone",
            "earphone",
            "earbud",
            "airpods",
            "tws",
        ],
    ) {
        let disconnected = has_any_phrase(
            &text,
            &[
                "disconnected",
                "tidak terhubung",
                "tak terhubung",
                "terputus",
                "terlepas",
                "not connected",
            ],
        );
        let connected = !disconnected
            && has_any_phrase(&text, &["terhubung", "connected", "tersambung", "siap"]);
        return Some(SystemNotifyIcon::Headset { connected });
    }
    if id.contains("usb")
        || id.contains("autoplay")
        || has_any_phrase(
            &text,
            &["usb", "flashdisk", "flash drive", "removable drive"],
        )
    {
        return Some(SystemNotifyIcon::Usb);
    }
    if id.contains("windows.systemtoast.power")
        || id.contains("windows.system.power")
        || id.contains("energysaver")
        || has_any_phrase(
            &text,
            &[
                "baterai",
                "battery",
                "daya rendah",
                "hemat daya",
                "energy saver",
                "charger",
                "pengisian daya",
            ],
        )
    {
        let level = if has_any_phrase(
            &text,
            &["lemah", "low", "rendah", "kritis", "critical", "habis"],
        ) {
            BatteryNotice::Low
        } else if has_any_phrase(
            &text,
            &[
                "penuh", "full", "100%", "terisi", "mengisi", "charging", "charger",
            ],
        ) {
            BatteryNotice::Full
        } else {
            BatteryNotice::Normal
        };
        return Some(SystemNotifyIcon::Battery { level });
    }
    if id.contains("bthprops")
        || id.contains("bthquickpair")
        || id.contains("devicesflow")
        || has_any_phrase(&text, &["bluetooth"])
    {
        return Some(SystemNotifyIcon::Bluetooth);
    }
    if id.contains("windows.system.audio")
        || id.contains("defaultaudioendpoint")
        || id.contains("audiotroubleshooter")
        || has_any_phrase(&text, &["audio", "volume", "speaker", "suara"])
    {
        return Some(SystemNotifyIcon::Audio);
    }
    if id.contains("wifinetworkmanager")
        || id.contains("connectionmanager")
        || id.contains("ethernet")
        || id.contains("wwansvc")
        || id.contains("rasttoastnotifier")
        || has_any_phrase(
            &text,
            &["wi-fi", "wifi", "vpn", "jaringan", "network", "seluler"],
        )
    {
        return Some(SystemNotifyIcon::Wifi);
    }
    if id.contains("lowdisk")
        || id.contains("storsvc")
        || has_any_phrase(
            &text,
            &["disk", "penyimpanan", "storage", "ruang hampir habis"],
        )
    {
        return Some(SystemNotifyIcon::Storage);
    }
    if id.contains("defender")
        || id.contains("security")
        || id.contains("bitlocker")
        || id.contains("bdeunlock")
        || id.contains("enterprise")
        || id.contains("helloface")
        || id.contains("pinconsent")
        || id.contains("deviceconsent")
        || id == "consentcoordinator"
        || has_any_phrase(
            &text,
            &[
                "keamanan",
                "security",
                "defender",
                "virus",
                "ancaman",
                "bitlocker",
                "windows hello",
                "firewall",
            ],
        )
    {
        return Some(SystemNotifyIcon::Security);
    }
    if id.contains("cameratroubleshooter")
        || id.contains("presencesensing")
        || has_any_phrase(&text, &["kamera", "camera"])
    {
        return Some(SystemNotifyIcon::Camera);
    }
    if id.contains("display")
        || id.contains("miracast")
        || id.contains("dialserver")
        || id.contains("autohdr")
        || id.contains("graphics.sr")
        || has_any_phrase(&text, &["layar", "monitor", "proyektor", "miracast", "hdr"])
    {
        return Some(SystemNotifyIcon::Display);
    }
    if id.contains("windowsupdate")
        || id.contains("appinitiateddownload")
        || id.contains("serviceinitiatedhealing")
        || id.contains("fodhelper")
        || has_any_phrase(&text, &["pembaruan", "windows update"])
    {
        return Some(SystemNotifyIcon::Update);
    }
    if id.contains("nearshare")
        || id.contains("shareexperience")
        || id.contains("systemtoast.share")
        || id.contains("mobilityexperience")
        || id.contains(".nfp")
    {
        return Some(SystemNotifyIcon::Share);
    }
    win_sys.then_some(SystemNotifyIcon::WindowsGeneric)
}
