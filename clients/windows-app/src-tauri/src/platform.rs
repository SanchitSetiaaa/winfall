//! The real Windows backends for one task, from `freefall-windows` (screen
//! capture, UI Automation, input, the input hooks for Esc twice). Nothing
//! here decides anything about safety: the share is checked again (the
//! picked app is still the same process and still not Windows Terminal) and
//! the client core applies every rule.

use crate::approvals::InputEvidence;
use crate::worker::{Platform, Share};

/// The person's own key and button presses (the agent's input is tagged
/// and not counted), for the approval dialog: Allow needs a press after the
/// dialog armed. Off Windows there is no evidence, so Allow cannot be used.
pub fn evidence() -> InputEvidence {
    #[cfg(windows)]
    {
        std::sync::Arc::new(|| Some(freefall_windows::win::monitor::user_input_count()))
    }
    #[cfg(not(windows))]
    {
        crate::approvals::no_evidence()
    }
}

/// The platform for this build: Windows backends on Windows, fakes
/// elsewhere (a developer build on Linux touches nothing).
pub fn current() -> Box<dyn Platform> {
    #[cfg(windows)]
    {
        Box::new(WinPlatform)
    }
    #[cfg(not(windows))]
    {
        Box::new(crate::worker::FakePlatform)
    }
}

/// True when this build drives the real screen.
pub const REAL: bool = cfg!(windows);

/// The executable Private mode never shares: its tabs hold other programs.
pub const TERMINAL: &str = "WindowsTerminal";

/// Refused shares, OS-neutral so it is tested everywhere.
pub fn refuse(share: &Share, own_pid: u32) -> Result<(), String> {
    if let Share::App { pid, exe, name } = share {
        let file = exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_ascii_lowercase();
        let stem = file.strip_suffix(".exe").unwrap_or(&file);
        if *pid == own_pid || stem.eq_ignore_ascii_case("winfall") {
            return Err("Winfall cannot share itself. Pick another app.".into());
        }
        if stem.eq_ignore_ascii_case(TERMINAL) {
            return Err(format!(
                "{name} cannot be shared: its tabs can hold other programs, so Winfall could see or type into the wrong one."
            ));
        }
    }
    Ok(())
}

#[cfg(windows)]
pub struct WinPlatform;

#[cfg(windows)]
impl Platform for WinPlatform {
    fn prepare(
        &self,
        share: &Share,
        mode: freefall_client_core::protocol::Mode,
    ) -> Result<crate::worker::Prepared, String> {
        use crate::worker::Prepared;
        use freefall_client_core::privacy::TargetBinding;
        use freefall_client_core::protocol::Mode;
        use freefall_windows::win;

        refuse(share, std::process::id())?;
        win::init().map_err(|_| "Windows could not get ready for this task. Restart Winfall.".to_string())?;
        let binding = match share {
            Share::App { pid, exe, name } => {
                let gone = || format!("{name} was closed. Pick it again.");
                let start_time = win::probe::start_time(*pid).ok_or_else(gone)?;
                // The pid must still be the program that was picked.
                let image = win::probe::image_path(*pid).ok_or_else(gone)?;
                if !freefall_windows::winlist::exe_matches(&image, exe) {
                    return Err(gone());
                }
                Some(TargetBinding { pid: *pid, start_time })
            }
            Share::Screen => None,
        };
        let backends = win::backends(binding, mode == Mode::Background)
            .map_err(|_| "Winfall could not start screen sharing. Restart Winfall and try again.".to_string())?;
        // Esc twice and taking over need the input hooks; without them the
        // task does not start.
        let monitor = win::monitor::Monitor::start()
            .map_err(|_| "Winfall could not watch for Esc, so it will not start. Restart Winfall.".to_string())?;
        Ok(Prepared {
            backends,
            binding,
            monitor: Some(Box::new(move || monitor.drain())),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(pid: u32, exe: &str) -> Share {
        Share::App {
            pid,
            exe: exe.into(),
            name: "App".into(),
        }
    }

    #[test]
    fn winfall_itself_and_windows_terminal_are_never_shared() {
        assert!(refuse(&app(7, "Winfall.exe"), 1).is_err());
        assert!(refuse(&app(1, "notepad.exe"), 1).is_err());
        assert!(refuse(&app(7, r"C:\Program Files\WindowsApps\WindowsTerminal.exe"), 1).is_err());
        assert!(refuse(&app(7, "windowsterminal.EXE"), 1).is_err());
        assert!(refuse(&app(7, "notepad.exe"), 1).is_ok());
        assert!(refuse(&Share::Screen, 1).is_ok());
    }
}
