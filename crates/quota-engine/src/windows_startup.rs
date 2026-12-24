use std::{io, os::windows::ffi::OsStrExt, path::Path};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, WIN32_ERROR},
        System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegSetValueExW, HKEY,
            HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_DWORD,
            RRF_RT_REG_SZ,
        },
    },
};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const PERSONALIZE: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
const APPS_USE_LIGHT_THEME: PCWSTR = w!("AppsUseLightTheme");
const NAME: PCWSTR = w!("dev.quotadock.reader");
pub const START_IN_TRAY: &str = "--start-in-tray";

pub fn system_uses_dark_theme() -> bool {
    let mut value: u32 = 1;
    let mut bytes = std::mem::size_of::<u32>() as u32;
    // SAFETY: `PERSONALIZE` and `APPS_USE_LIGHT_THEME` are static null-terminated UTF-16 constants,
    // and `value` is a writable 4-byte stack buffer matching `bytes`.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PERSONALIZE,
            APPS_USE_LIGHT_THEME,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut bytes),
        )
    };
    status == ERROR_SUCCESS && value == 0
}

pub struct StartupRegistration {
    command: Vec<u16>,
}

struct RunKey(HKEY);

impl Drop for RunKey {
    fn drop(&mut self) {
        // SAFETY: Only a successful RegCreateKeyExW constructs this owned key.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn result(status: WIN32_ERROR) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status.0 as i32))
    }
}

impl StartupRegistration {
    pub fn new(executable: &Path) -> Option<Self> {
        if !executable.is_absolute() {
            return None;
        }
        let mut command = vec![b'"' as u16];
        for value in executable.as_os_str().encode_wide() {
            if value == 0 || value == b'"' as u16 {
                return None;
            }
            command.push(value);
        }
        command.extend(format!("\" {START_IN_TRAY}\0").encode_utf16());
        // Windows Run entries allow a command line of up to 260 characters.
        (command.len() <= 261).then_some(Self { command })
    }

    pub fn enabled(&self) -> io::Result<bool> {
        let mut value = vec![0u16; self.command.len()];
        let mut bytes = (value.len() * 2) as u32;
        // SAFETY: The subkey and value are static, terminated strings. The
        // buffer is writable for exactly its declared length.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                RRF_RT_REG_SZ,
                None,
                Some(value.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if status == ERROR_FILE_NOT_FOUND || status == ERROR_MORE_DATA {
            return Ok(false);
        }
        result(status)?;
        Ok(bytes as usize == self.command.len() * 2 && value == self.command)
    }

    /// Smoothly upgrades an existing HKCU Run entry that still points to legacy
    /// `quotadock-desktop.exe` in the same install directory to `helm.exe`.
    pub fn migrate_legacy_sibling(&self) {
        let mut buf = vec![0u16; 320];
        let mut bytes = (buf.len() * 2) as u32;
        // SAFETY: Static null-terminated key/value names and writable stack-bounded Vec buffer.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if status != ERROR_SUCCESS || bytes < 2 {
            return;
        }
        let len = (bytes as usize / 2).min(buf.len());
        let existing = String::from_utf16_lossy(&buf[..len])
            .trim_end_matches('\0')
            .to_owned();
        let current = String::from_utf16_lossy(&self.command)
            .trim_end_matches('\0')
            .to_owned();
        if existing.eq_ignore_ascii_case(&current) {
            return;
        }
        fn extract_exe_path(cmd: &str) -> &str {
            let trimmed = cmd.trim();
            if let Some(rest) = trimmed.strip_prefix('"') {
                rest.split('"').next().unwrap_or("")
            } else {
                trimmed.split_whitespace().next().unwrap_or("")
            }
        }
        fn norm_parent(exe: &str) -> Option<String> {
            let stripped = exe.strip_prefix(r"\\?\").unwrap_or(exe);
            let parent = std::path::Path::new(stripped).parent()?;
            Some(parent.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase())
        }
        let old_exe = extract_exe_path(&existing);
        let new_exe = extract_exe_path(&current);
        let same_dir = norm_parent(old_exe).is_some() && norm_parent(old_exe) == norm_parent(new_exe);
        if same_dir && old_exe.to_ascii_lowercase().ends_with("quotadock-desktop.exe") {
            let _ = self.set(true);
        }
    }

    pub fn set(&self, enabled: bool) -> io::Result<()> {
        let mut key = HKEY::default();
        // SAFETY: Windows owns the root key. The returned writable key is
        // closed by RunKey, and the subkey name is static and terminated.
        result(unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                RUN,
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut key,
                None,
            )
        })?;
        let key = RunKey(key);
        if enabled {
            let bytes: Vec<u8> = self
                .command
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect();
            // SAFETY: The key has SET_VALUE rights and REG_SZ receives the
            // complete terminated UTF-16 buffer as bytes.
            result(unsafe { RegSetValueExW(key.0, NAME, None, REG_SZ, Some(&bytes)) })
        } else {
            // SAFETY: The owned key is writable and the name is terminated.
            let status = unsafe { RegDeleteValueW(key.0, NAME) };
            if status == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                result(status)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_quotes_the_executable_and_requests_a_cold_tray() {
        let startup =
            StartupRegistration::new(Path::new(r"C:\Program Files\QuotaDock\QuotaDock.exe"))
                .expect("valid executable path");
        assert_eq!(
            String::from_utf16_lossy(&startup.command),
            "\"C:\\Program Files\\QuotaDock\\QuotaDock.exe\" --start-in-tray\0"
        );
        assert!(StartupRegistration::new(Path::new("QuotaDock.exe")).is_none());
    }
}
