use zgx_desktop::WindowContext;
use zgx_script::{ScriptHost, Value};

/// The first Windows build (11 22H2) where the system backdrop is the window's glass. Before it, the glass is the
/// acrylic accent, which makes moving and resizing the window stutter (worst on Windows 10): those get an opaque window
/// with solid surfaces instead.
const FIRST_SMOOTH_GLASS_BUILD: u32 = 22621;

#[cfg_attr(not(windows), allow(dead_code))]
fn is_legacy(build: u32) -> bool {
    build < FIRST_SMOOTH_GLASS_BUILD
}

/// Whether this is a Windows whose glass makes the window lag when it is moved. An unreadable build counts as not.
pub fn legacy_windows() -> bool {
    #[cfg(windows)]
    {
        static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *LEGACY.get_or_init(|| windows::build().is_some_and(is_legacy))
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn install(cx: &mut WindowContext, host: &ScriptHost) {
    host.shared("system.popups_blur", !cfg!(windows));
    let shared = host.shared("system.reduced_transparency", false);
    #[cfg(windows)]
    {
        let legacy = legacy_windows();
        shared.set(Value::Bool(windows::reduced() || legacy));
        let (tell, mut heard) = zgx::task::latest::<bool>();
        std::thread::spawn(move || windows::watch(|reduced| tell.send(reduced)));
        cx.tasks.spawn(async move {
            while let Some(reduced) = heard.recv().await {
                shared.set(Value::Bool(reduced || legacy));
            }
        });
    }
    #[cfg(not(windows))]
    let _ = (cx, shared, Value::Nil);
}

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_NOTIFY, KEY_QUERY_VALUE, REG_NOTIFY_CHANGE_LAST_SET, RRF_RT_REG_DWORD,
        RRF_RT_REG_SZ, RegCloseKey, RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW,
    };

    /// The Windows build number (19045 is Windows 10 22H2, 22621 Windows 11 22H2), from the registry.
    pub fn build() -> Option<u32> {
        let path = wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
        let value = wide("CurrentBuildNumber");
        let mut text = [0u16; 16];
        let mut size = std::mem::size_of_val(&text) as u32;
        let status = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, path.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), text.as_mut_ptr().cast(), &mut size)
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let len = (size as usize / 2).saturating_sub(1).min(text.len());
        String::from_utf16(&text[..len]).ok()?.trim().parse().ok()
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    const VALUE: &str = "EnableTransparency";

    fn read(key: HKEY) -> bool {
        let value = wide(VALUE);
        let mut data: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = unsafe { RegGetValueW(key, std::ptr::null(), value.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&mut data as *mut u32).cast(), &mut size) };
        status == ERROR_SUCCESS && data == 0
    }

    pub fn reduced() -> bool {
        let path = wide(KEY);
        let mut key: HKEY = std::ptr::null_mut();
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_QUERY_VALUE, &mut key) } != ERROR_SUCCESS {
            return false;
        }
        let off = read(key);
        unsafe { RegCloseKey(key) };
        off
    }

    pub fn watch(tell: impl Fn(bool) -> bool) {
        let path = wide(KEY);
        let mut key: HKEY = std::ptr::null_mut();
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_QUERY_VALUE | KEY_NOTIFY, &mut key) } != ERROR_SUCCESS {
            return;
        }
        let mut was = read(key);
        loop {
            if unsafe { RegNotifyChangeKeyValue(key, 0, REG_NOTIFY_CHANGE_LAST_SET, std::ptr::null_mut(), 0) } != ERROR_SUCCESS {
                break;
            }
            let now = read(key);
            if now != was {
                was = now;
                if !tell(now) {
                    break;
                }
            }
        }
        unsafe { RegCloseKey(key) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_10_and_11_before_22h2_get_the_opaque_window() {
        for build in [17763, 19045, 22000, 22620] {
            assert!(is_legacy(build), "{build}");
        }
        for build in [22621, 26100, 26200] {
            assert!(!is_legacy(build), "{build}");
        }
    }
}
