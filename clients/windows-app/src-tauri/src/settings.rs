//! Settings, as JSON in the app's own folder (%APPDATA%\Winfall). Never a
//! key: those live in Windows Credential Manager only (`secrets`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::providers;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TaskMode {
    /// Plans each step and shows it; nothing is clicked or typed (dry-run).
    #[default]
    Preview,
    /// Explains and points; never acts (guide).
    Guide,
    /// Acts on the one app you share, in the background (background).
    Do,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Voice {
    /// No push to talk; the microphone is never opened.
    #[default]
    Off,
    /// Speech to text by OpenAI (needs the OpenAI key).
    Cloud,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Onboarding finished once.
    pub onboarded: bool,
    pub provider: String,
    /// Empty: the provider's default model.
    pub model: String,
    pub mode: TaskMode,
    /// The executable name last shared in Private mode, to suggest it again.
    pub last_app: Option<String>,
    pub hotkey_bar: String,
    pub hotkey_talk: String,
    pub voice: Voice,
    /// The microphone's name; None: the Windows default.
    pub microphone: Option<String>,
    pub theme: Theme,
    pub start_with_windows: bool,
}

pub const DEFAULT_HOTKEY_BAR: &str = "Alt+Shift+W";
pub const DEFAULT_HOTKEY_TALK: &str = "Ctrl+Shift+Space";

impl Default for Settings {
    fn default() -> Self {
        Settings {
            onboarded: false,
            provider: providers::demo().id.into(),
            model: String::new(),
            mode: TaskMode::Preview,
            last_app: None,
            hotkey_bar: DEFAULT_HOTKEY_BAR.into(),
            hotkey_talk: DEFAULT_HOTKEY_TALK.into(),
            voice: Voice::Off,
            microphone: None,
            theme: Theme::System,
            start_with_windows: false,
        }
    }
}

impl Settings {
    /// Refuse what the app could not act on safely or would misread.
    pub fn validate(&self) -> Result<(), String> {
        if providers::by_id(&self.provider).is_none() {
            return Err("Choose one of the listed models.".into());
        }
        if !self.model.is_empty() && !providers::valid_model(&self.model) {
            return Err(
                "That model name has characters Winfall cannot pass on. Use letters, digits and - . _ : / @ only."
                    .into(),
            );
        }
        let bar = parse_hotkey(&self.hotkey_bar).map_err(|e| format!("Floating bar shortcut: {e}"))?;
        let talk = parse_hotkey(&self.hotkey_talk).map_err(|e| format!("Push-to-talk shortcut: {e}"))?;
        if bar == talk {
            return Err("The floating bar and push to talk need different shortcuts.".into());
        }
        if let Some(app) = &self.last_app
            && (app.len() > 260 || app.contains(['\\', '/', '"']))
        {
            return Err("bad app name".into());
        }
        Ok(())
    }
}

/// A shortcut as "Ctrl+Shift+Space": one or more of Ctrl, Alt, Shift, Win,
/// then one key (A-Z, 0-9, F1-F24, Space). Normalized order and case.
/// Esc is refused: pressing it twice stops a task.
pub fn parse_hotkey(text: &str) -> Result<String, String> {
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut win = false;
    let mut key: Option<String> = None;
    for part in text.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" => alt = true,
            "shift" => shift = true,
            "win" | "super" | "meta" => win = true,
            "esc" | "escape" => return Err("Esc is kept for stopping a task.".into()),
            "" => return Err("Use the form Ctrl+Shift+Space.".into()),
            k => {
                if key.is_some() {
                    return Err("Use one key with Ctrl, Alt, Shift or Win.".into());
                }
                let upper = k.to_ascii_uppercase();
                let ok = (upper.len() == 1 && upper.chars().all(|c| c.is_ascii_alphanumeric()))
                    || upper == "SPACE"
                    || (upper.starts_with('F') && upper[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)));
                if !ok {
                    return Err(format!(
                        "\"{part}\" is not a key Winfall can use. Use A-Z, 0-9, F1-F24 or Space."
                    ));
                }
                key = Some(if upper == "SPACE" { "Space".into() } else { upper });
            }
        }
    }
    let key = key.ok_or("Add a key after the modifiers, for example Ctrl+Shift+Space.")?;
    if !(ctrl || alt || win) {
        return Err("Include Ctrl, Alt or Win so typing never triggers it.".into());
    }
    let mut out = Vec::new();
    for (on, name) in [(ctrl, "Ctrl"), (alt, "Alt"), (shift, "Shift"), (win, "Win")] {
        if on {
            out.push(name.to_string());
        }
    }
    out.push(key);
    Ok(out.join("+"))
}

/// Reads and writes settings.json in one folder.
pub struct SettingsFile {
    path: PathBuf,
}

impl SettingsFile {
    pub fn new(dir: &Path) -> Self {
        SettingsFile {
            path: dir.join("settings.json"),
        }
    }

    /// The saved settings; defaults when there are none. A file that cannot
    /// be read as settings is set aside (settings.broken.json) so the app
    /// still opens, with safe defaults.
    pub fn load(&self) -> Settings {
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return Settings::default();
        };
        match serde_json::from_str::<Settings>(&text) {
            Ok(s) if s.validate().is_ok() => s,
            _ => {
                let _ = std::fs::rename(&self.path, self.path.with_file_name("settings.broken.json"));
                Settings::default()
            }
        }
    }

    /// Validate, then write atomically (a temp file, then rename).
    pub fn save(&self, s: &Settings) -> Result<(), String> {
        s.validate()?;
        write_atomic(
            &self.path,
            serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?.as_slice(),
        )
    }
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("cannot write settings: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("cannot save settings: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("winfall-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn defaults_are_the_safe_ones() {
        let s = Settings::default();
        assert_eq!(s.provider, "demo");
        assert_eq!(s.mode, TaskMode::Preview);
        assert_eq!(s.voice, Voice::Off);
        assert!(!s.start_with_windows);
        assert!(!s.onboarded);
        assert!(s.validate().is_ok());
    }

    #[test]
    fn settings_round_trip_and_never_hold_a_key() {
        let d = temp_dir("roundtrip");
        let f = SettingsFile::new(&d);
        assert_eq!(f.load(), Settings::default(), "no file yet");
        let s = Settings {
            onboarded: true,
            provider: "anthropic".into(),
            model: "claude-haiku-5-5".into(),
            mode: TaskMode::Guide,
            last_app: Some("notepad.exe".into()),
            theme: Theme::Dark,
            start_with_windows: true,
            ..Settings::default()
        };
        f.save(&s).unwrap();
        assert_eq!(f.load(), s);
        let text = std::fs::read_to_string(d.join("settings.json")).unwrap();
        assert!(!text.to_lowercase().contains("key\""), "{text}");
        assert!(!d.join("settings.tmp").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_broken_or_unsafe_file_falls_back_to_defaults_and_is_kept_aside() {
        let d = temp_dir("broken");
        let f = SettingsFile::new(&d);
        std::fs::write(d.join("settings.json"), "{not json").unwrap();
        assert_eq!(f.load(), Settings::default());
        assert!(d.join("settings.broken.json").exists());
        std::fs::write(d.join("settings.json"), r#"{"provider": "evil", "mode": "do"}"#).unwrap();
        assert_eq!(f.load().provider, "demo");
        // Unknown fields from a newer version are ignored, missing ones defaulted.
        std::fs::write(d.join("settings.json"), r#"{"provider": "gemini", "future": 1}"#).unwrap();
        let s = f.load();
        assert_eq!((s.provider.as_str(), s.mode), ("gemini", TaskMode::Preview));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn invalid_settings_are_refused_not_saved() {
        let d = temp_dir("invalid");
        let f = SettingsFile::new(&d);
        let bad_model = Settings {
            model: "x --host 0.0.0.0".into(),
            ..Settings::default()
        };
        assert!(f.save(&bad_model).is_err());
        let same_keys = Settings {
            hotkey_talk: DEFAULT_HOTKEY_BAR.into(),
            ..Settings::default()
        };
        assert!(f.save(&same_keys).unwrap_err().contains("different"));
        assert!(!d.join("settings.json").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn hotkeys_need_a_modifier_and_one_key_and_never_esc() {
        assert_eq!(parse_hotkey("shift+ctrl+space").unwrap(), "Ctrl+Shift+Space");
        assert_eq!(parse_hotkey("Alt + Shift + w").unwrap(), "Alt+Shift+W");
        assert_eq!(parse_hotkey("Win+F12").unwrap(), "Win+F12");
        assert!(parse_hotkey("Shift+A").is_err(), "typing Shift+A would trigger it");
        assert!(parse_hotkey("Ctrl+Esc").is_err());
        assert!(parse_hotkey("Ctrl+A+B").is_err());
        assert!(parse_hotkey("Ctrl+").is_err());
        assert!(parse_hotkey("Ctrl+F25").is_err());
        assert!(parse_hotkey("Ctrl+Tab").is_err());
        assert!(parse_hotkey("Ctrl+Shift").is_err());
    }
}
