//! Start with Windows (off by default): one value under the current user's
//! Run key, never a machine-wide setting, so no admin prompt. The app then
//! starts in the tray (`--background`) without opening a window.

pub const VALUE: &str = "Winfall";
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const BACKGROUND_ARG: &str = "--background";

/// The command line stored in the Run key.
pub fn command_line(exe: &std::path::Path) -> String {
    format!("\"{}\" {BACKGROUND_ARG}", exe.display())
}

/// Turn starting with Windows on or off for this user.
pub fn set(on: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().map_err(|_| "Winfall could not find itself.".to_string())?;
        win::set(on, &command_line(&exe))
    }
    #[cfg(not(windows))]
    {
        let _ = on;
        Err("Starting with Windows works on Windows only.".into())
    }
}

#[cfg(windows)]
mod win {
    use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW};
    use windows::core::HSTRING;

    pub fn set(on: bool, command: &str) -> Result<(), String> {
        let key = HSTRING::from(super::RUN_KEY);
        let value = HSTRING::from(super::VALUE);
        // SAFETY: valid strings for the call; the data is a NUL-terminated
        // UTF-16 string whose byte length is passed.
        let status = unsafe {
            if on {
                let data: Vec<u16> = command.encode_utf16().chain(Some(0)).collect();
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    &key,
                    &value,
                    REG_SZ.0,
                    Some(data.as_ptr().cast()),
                    (data.len() * 2) as u32,
                )
            } else {
                RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, &value)
            }
        };
        if status.is_ok() || (!on && status == ERROR_FILE_NOT_FOUND) {
            Ok(())
        } else {
            Err("Windows did not allow changing this setting.".into())
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_run_value_quotes_the_path_and_starts_in_the_tray() {
        let p = std::path::Path::new(r"C:\Users\A B\AppData\Local\Winfall\winfall.exe");
        assert_eq!(
            super::command_line(p),
            r#""C:\Users\A B\AppData\Local\Winfall\winfall.exe" --background"#
        );
    }
}
