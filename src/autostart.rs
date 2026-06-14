//! "Start with Windows" integration via the per-user Run registry key.
//!
//! We register under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
//! rather than dropping a shortcut in the Startup folder: it needs no admin
//! rights, it's the canonical place Windows (and Task Manager's *Startup apps*
//! tab) reads, and it's a single string value we can set or clear directly.
//!
//! The **registry is the source of truth**, not `config.toml`. The settings
//! toggle reads [`is_enabled`] each frame and writes via [`set`], so it always
//! reflects reality — even if the user removes the entry from Task Manager.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};

/// Registry value name we own under the Run key.
const VALUE_NAME: &str = "KeyCast";

/// The Run key path, relative to `HKEY_CURRENT_USER`. This key always exists
/// for the current user, so we can open it directly without creating it.
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Encode a Rust string as a NUL-terminated UTF-16 buffer for the `*W` APIs.
fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Is KeyCast registered to start at login? True iff our value exists under the
/// Run key. We don't compare the stored path: [`set`] always rewrites it to the
/// current executable, so mere presence is the user-facing "on".
pub fn is_enabled() -> bool {
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        let subkey = wide(RUN_KEY);
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey)
            != ERROR_SUCCESS
        {
            return false;
        }
        let name = wide(VALUE_NAME);
        let mut cb: u32 = 0;
        let status = RegQueryValueExW(
            hkey,
            name.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut cb,
        );
        RegCloseKey(hkey);
        status == ERROR_SUCCESS
    }
}

/// Enable or disable start-at-login. Enabling writes the current executable's
/// quoted path; disabling removes the value (a missing value is treated as
/// already-disabled, not an error).
pub fn set(enabled: bool) -> std::io::Result<()> {
    if enabled {
        enable()
    } else {
        disable()
    }
}

fn enable() -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    // Quote the path so a directory with spaces still parses as one argument.
    let value = format!("\"{}\"", exe.display());
    let data = wide(&value); // UTF-16, NUL-terminated

    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        let subkey = wide(RUN_KEY);
        let rc = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if rc != ERROR_SUCCESS {
            return Err(std::io::Error::from_raw_os_error(rc as i32));
        }
        let name = wide(VALUE_NAME);
        let bytes = (data.len() * std::mem::size_of::<u16>()) as u32;
        let rc = RegSetValueExW(
            hkey,
            name.as_ptr(),
            0,
            REG_SZ,
            data.as_ptr() as *const u8,
            bytes,
        );
        RegCloseKey(hkey);
        if rc != ERROR_SUCCESS {
            return Err(std::io::Error::from_raw_os_error(rc as i32));
        }
    }
    Ok(())
}

fn disable() -> std::io::Result<()> {
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        let subkey = wide(RUN_KEY);
        let rc = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if rc != ERROR_SUCCESS {
            return Err(std::io::Error::from_raw_os_error(rc as i32));
        }
        let name = wide(VALUE_NAME);
        let rc = RegDeleteValueW(hkey, name.as_ptr());
        RegCloseKey(hkey);
        // Removing a value that isn't there is fine — the end state is the same.
        if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
            return Err(std::io::Error::from_raw_os_error(rc as i32));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_is_nul_terminated_utf16() {
        let w = wide("AB");
        assert_eq!(w, vec![0x41, 0x42, 0x00]);
    }

    #[test]
    fn wide_empty_is_just_terminator() {
        assert_eq!(wide(""), vec![0x00]);
    }
}
