use std::sync::Arc;
use vidcut_project::themes::Look;

pub(crate) fn current() -> Look {
    let mut look = Look::USUAL;
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    {
        if let Some(light) = os::light() {
            look.light = light;
        }
        if let Some(accent) = os::accent() {
            look.accent = accent;
        }
    }
    look
}

pub(crate) fn watch(changed: Arc<dyn Fn() + Send + Sync>) {
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    os::watch(changed);
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let _ = changed;
}

#[cfg(windows)]
mod os {
    use std::sync::Arc;

    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, RRF_RT_REG_BINARY,
        RRF_RT_REG_DWORD, RegCloseKey, RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW,
    };

    use vidcut_project::themes::{Accent, Rgba};

    const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    const ACCENT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn read(key: &str, value: &str, flags: u32, buf: &mut [u8]) -> Option<usize> {
        let (key, value) = (wide(key), wide(value));
        let mut size = buf.len() as u32;
        // SAFETY: NUL-terminated names; `buf` holds the `size` bytes the value may fill.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                flags,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        (status == 0).then_some(size as usize)
    }

    pub(crate) fn light() -> Option<bool> {
        let mut n = [0u8; 4];
        read(PERSONALIZE, "AppsUseLightTheme", RRF_RT_REG_DWORD, &mut n)?;
        Some(u32::from_le_bytes(n) != 0)
    }

    pub(crate) fn accent() -> Option<Accent> {
        let mut p = [0u8; 32];
        let n = read(ACCENT, "AccentPalette", RRF_RT_REG_BINARY, &mut p)?;
        if n < 20 {
            return None;
        }
        let shade = |i: usize| Rgba::rgb(p[i * 4], p[i * 4 + 1], p[i * 4 + 2]);
        Some(Accent {
            base: shade(3),
            light: shade(1),
            dark: shade(4),
        })
    }

    pub(crate) fn watch(changed: Arc<dyn Fn() + Send + Sync>) {
        for key in [PERSONALIZE, ACCENT] {
            let changed = changed.clone();
            let _ = vidcut_project::threads::spawn(
                "vidcut-look",
                vidcut_project::threads::Work::Interactive,
                move || {
                    let name = wide(key);
                    let mut hkey: HKEY = std::ptr::null_mut();
                    // SAFETY: `name` is NUL-terminated; the opened key goes into `hkey`.
                    let status = unsafe {
                        RegOpenKeyExW(HKEY_CURRENT_USER, name.as_ptr(), 0, KEY_NOTIFY, &mut hkey)
                    };
                    if status != 0 {
                        return;
                    }
                    // SAFETY: `hkey` is open; a synchronous call needs no event.
                    while unsafe {
                        RegNotifyChangeKeyValue(
                            hkey,
                            0,
                            REG_NOTIFY_CHANGE_LAST_SET,
                            std::ptr::null_mut(),
                            0,
                        )
                    } == 0
                    {
                        changed();
                    }
                    // SAFETY: the key opened above.
                    unsafe { RegCloseKey(hkey) };
                },
            );
        }
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::sync::Arc;
    use std::time::Duration;

    use objc2_app_kit::{NSColor, NSColorSpace};
    use objc2_foundation::{NSUserDefaults, ns_string};

    use vidcut_project::themes::{Accent, Rgba};

    pub(crate) fn light() -> Option<bool> {
        let style =
            NSUserDefaults::standardUserDefaults().stringForKey(ns_string!("AppleInterfaceStyle"));
        Some(style.is_none_or(|s| s.to_string() != "Dark"))
    }

    pub(crate) fn accent() -> Option<Accent> {
        let c =
            NSColor::controlAccentColor().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
        let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Some(Accent::from_base(Rgba::rgb(
            byte(c.redComponent()),
            byte(c.greenComponent()),
            byte(c.blueComponent()),
        )))
    }

    pub(crate) fn watch(changed: Arc<dyn Fn() + Send + Sync>) {
        let _ = vidcut_project::threads::spawn(
            "vidcut-look",
            vidcut_project::threads::Work::Interactive,
            move || {
                let mut last = super::current();
                loop {
                    std::thread::sleep(Duration::from_secs(2));
                    let now = super::current();
                    if now != last {
                        last = now;
                        changed();
                    }
                }
            },
        );
    }
}

#[cfg(target_os = "linux")]
mod os {
    use std::sync::{Arc, OnceLock};

    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::{OwnedValue, Value};

    use vidcut_project::themes::{Accent, Rgba};

    const APPEARANCE: &str = "org.freedesktop.appearance";

    fn settings() -> Option<Proxy<'static>> {
        static BUS: OnceLock<Option<Connection>> = OnceLock::new();
        let bus = BUS.get_or_init(|| Connection::session().ok()).as_ref()?;
        Proxy::new(
            bus,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
        )
        .ok()
    }

    fn read(key: &str) -> Option<OwnedValue> {
        let settings = settings()?;
        if let Ok(v) = settings.call::<_, _, OwnedValue>("ReadOne", &(APPEARANCE, key)) {
            return Some(v);
        }
        let v: OwnedValue = settings.call("Read", &(APPEARANCE, key)).ok()?;
        match &*v {
            Value::Value(inner) => OwnedValue::try_from(inner.as_ref().try_clone().ok()?).ok(),
            _ => Some(v),
        }
    }

    pub(crate) fn light() -> Option<bool> {
        match u32::try_from(read("color-scheme")?).ok()? {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }

    pub(crate) fn accent() -> Option<Accent> {
        let (r, g, b) = <(f64, f64, f64)>::try_from(read("accent-color")?).ok()?;
        if ![r, g, b].iter().all(|c| (0.0..=1.0).contains(c)) {
            return None;
        }
        let byte = |v: f64| (v * 255.0).round() as u8;
        Some(Accent::from_base(Rgba::rgb(byte(r), byte(g), byte(b))))
    }

    pub(crate) fn watch(changed: Arc<dyn Fn() + Send + Sync>) {
        let _ = vidcut_project::threads::spawn(
            "vidcut-look",
            vidcut_project::threads::Work::Interactive,
            move || {
                let Some(settings) = settings() else {
                    return;
                };
                let Ok(signals) = settings.receive_signal("SettingChanged") else {
                    return;
                };
                for message in signals {
                    let namespace = message
                        .body()
                        .deserialize::<(String, String, OwnedValue)>()
                        .map(|(namespace, _, _)| namespace);
                    if namespace.is_ok_and(|n| n == APPEARANCE) {
                        changed();
                    }
                }
            },
        );
    }
}
