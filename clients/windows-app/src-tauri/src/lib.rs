//! Winfall: the Windows desktop app. Tauri windows and the tray around the
//! app core (`app::Core`), which owns the brain, settings, keys, History
//! and the running task. Commands return at once; tasks, the brain and
//! push to talk run on their own threads and report typed events
//! (`winfall://event`).

pub mod app;
pub mod approvals;
pub mod apps;
pub mod autostart;
pub mod brain_host;
pub mod diagnostics;
pub mod events;
pub mod history;
pub mod keycheck;
pub mod mic;
pub mod owner;
pub mod platform;
pub mod providers;
pub mod secrets;
pub mod settings;
pub mod steps;
pub mod voice;
pub mod worker;

pub(crate) mod shell;

#[cfg(test)]
mod shell_tests {
    #[test]
    fn every_hotkey_winfall_stores_is_one_the_shortcut_library_reads() {
        for k in [
            "Alt+Shift+W",
            "Ctrl+Shift+Space",
            "Ctrl+Win+F13",
            "Ctrl+Alt+7",
            "Win+Shift+K",
        ] {
            assert!(crate::shell::shortcut(k).is_some(), "{k}");
        }
    }
}

#[cfg(all(test, windows))]
mod desktop_tests;
#[cfg(test)]
mod live_tests;

pub use shell::run;
