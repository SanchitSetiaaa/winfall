//! Export diagnostics: what helps fix a problem, without secrets or screen
//! content. Keys are never read for it (only whether one is saved); the
//! assistant's log lines are scrubbed of anything that looks like a key, of
//! quoted text, and of the free text after a line's first `: ` (task text,
//! what was on screen, model answers). No History, no app titles.

use crate::secrets::redact;
use crate::settings::Settings;

pub const MAX_LINES: usize = 200;
const MAX_LINE: usize = 160;

pub struct Info<'a> {
    pub version: &'a str,
    pub os: String,
    pub settings: &'a Settings,
    /// (key variable, saved?)
    pub keys: Vec<(&'static str, bool)>,
    pub assistant: String,
    pub real_screen: bool,
}

/// One log line with secrets and content removed.
pub fn scrub_line(line: &str, secrets: &[String]) -> String {
    let line = redact(line, secrets);
    let line = match line.split_once(": ") {
        // A Python traceback's frame lines carry no content; keep them.
        Some((head, _)) if !line.trim_start().starts_with("File \"") => format!("{head}: [details removed]"),
        _ => line,
    };
    let mut out = String::with_capacity(line.len());
    let mut quote: Option<char> = None;
    for c in line.chars() {
        match quote {
            Some(q) if c == q => {
                out.push_str("[text removed]");
                out.push(c);
                quote = None;
            }
            Some(_) => {}
            None if c == '"' || c == '\'' || c == '“' => {
                out.push(c);
                quote = Some(if c == '“' { '”' } else { c });
            }
            None => out.push(c),
        }
    }
    if quote.is_some() {
        out.push_str("[text removed]");
    }
    if out.chars().count() > MAX_LINE {
        out = out.chars().take(MAX_LINE).collect::<String>() + "…";
    }
    out
}

pub fn report(info: &Info, log: &[String], secrets: &[String]) -> String {
    let s = info.settings;
    let mut out = String::new();
    out.push_str("Winfall diagnostics\n");
    out.push_str("No keys, no screen content, no History and no app names are in this file.\n\n");
    out.push_str(&format!("Version: {}\n", info.version));
    out.push_str(&format!("System: {}\n", info.os));
    out.push_str(&format!(
        "Screen: {}\n",
        if info.real_screen {
            "real"
        } else {
            "test only (nothing real is shared)"
        }
    ));
    out.push_str(&format!("Assistant: {}\n", info.assistant));
    out.push_str(&format!(
        "Model: {} {}\n",
        s.provider,
        if s.model.is_empty() {
            "(default)"
        } else {
            s.model.as_str()
        }
    ));
    out.push_str(&format!("Mode: {:?}\n", s.mode));
    out.push_str(&format!(
        "Voice: {:?} (microphone chosen: {})\n",
        s.voice,
        s.microphone.is_some()
    ));
    out.push_str(&format!("Hotkeys: bar {}, talk {}\n", s.hotkey_bar, s.hotkey_talk));
    out.push_str(&format!(
        "Theme: {:?}; start with Windows: {}\n",
        s.theme, s.start_with_windows
    ));
    out.push_str("Keys saved:");
    for (name, saved) in &info.keys {
        out.push_str(&format!(" {name}={}", if *saved { "yes" } else { "no" }));
    }
    out.push_str("\n\nAssistant log (last lines, scrubbed):\n");
    let start = log.len().saturating_sub(MAX_LINES);
    for line in &log[start..] {
        out.push_str(&scrub_line(line, secrets));
        out.push('\n');
    }
    out
}

pub fn os_description() -> String {
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_lose_keys_quotes_and_free_text() {
        let key = "sk-proj-abcdefghijklmnopqrstuvwxyz0123456789".to_string();
        let s = scrub_line(&format!("provider error with {key}"), std::slice::from_ref(&key));
        assert!(!s.contains("abcdefghij"), "{s}");
        assert_eq!(
            scrub_line("task 3 failed: could not find 'Bank statement.pdf'", &[]),
            "task 3 failed: [details removed]"
        );
        assert_eq!(
            scrub_line("typed \"my secret note\" ok", &[]),
            "typed \"[text removed]\" ok"
        );
        assert_eq!(
            scrub_line("serving on 127.0.0.1:5123", &[]),
            "serving on 127.0.0.1:5123"
        );
        assert!(scrub_line(&"x".repeat(500), &[]).chars().count() <= MAX_LINE + 1);
    }

    #[test]
    fn the_report_says_whether_keys_are_saved_never_what_they_are() {
        let settings = Settings::default();
        let info = Info {
            version: "0.1.0",
            os: os_description(),
            settings: &settings,
            keys: vec![("OPENAI_API_KEY", true), ("GEMINI_API_KEY", false)],
            assistant: "ready".into(),
            real_screen: false,
        };
        let key = "sk-live-0123456789abcdefghijklmnopqrstuv".to_string();
        let r = report(
            &info,
            &[format!("Authorization: Bearer {key}")],
            std::slice::from_ref(&key),
        );
        assert!(r.contains("OPENAI_API_KEY=yes") && r.contains("GEMINI_API_KEY=no"));
        assert!(!r.contains("0123456789abcdef"));
    }
}
