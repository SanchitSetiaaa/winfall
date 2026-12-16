//! The brain's command lines as steps people read: "Would type “hello”",
//! "Pressed the Save button". Never shown: raw lines or coordinates in a
//! form only the model uses.

use freefall_client_core::lines::{self, Button, Line};
use serde_json::Value;

/// One step in plain words. `preview`: nothing was done, so "Would ...".
/// `element`: what the client read back for an element line (role, title).
/// None for lines that do nothing on screen (say, note, done).
pub fn describe(line: &str, preview: bool, element: Option<&Value>) -> Option<String> {
    let parsed = lines::parse(line).ok()?;
    let pair = |w: &str, p: &str| (w.to_string(), p.to_string());
    let (w, p): (String, String) = match &parsed {
        Line::Move { .. } => return None,
        Line::Click { button, count, .. } => {
            let what = match (button, count) {
                (Button::Right, _) => "right-click",
                (_, 2) => "double-click",
                (Button::Middle, _) => "middle-click",
                _ => "click",
            };
            let pt = past_of(what);
            (format!("{what} on the screen"), format!("{pt} on the screen"))
        }
        Line::Double { .. } => pair("double-click on the screen", "double-clicked on the screen"),
        Line::Drag { .. } => pair("drag on the screen", "dragged on the screen"),
        Line::Scroll { dy, dx, .. } => {
            let dir = if *dy > 0 {
                "down"
            } else if *dy < 0 {
                "up"
            } else if *dx > 0 {
                "right"
            } else {
                "left"
            };
            (format!("scroll {dir}"), format!("scrolled {dir}"))
        }
        Line::Type { text } => (format!("type {}", quoted(text)), format!("typed {}", quoted(text))),
        Line::Press { keys } => {
            let k = keys_text(keys);
            (format!("press {k}"), format!("pressed {k}"))
        }
        Line::Hold { key } => {
            let k = key_name(key);
            (format!("hold down {k}"), format!("held down {k}"))
        }
        Line::Release { key } => {
            let k = if key == "all" {
                "every key".to_string()
            } else {
                key_name(key)
            };
            (format!("let go of {k}"), format!("let go of {k}"))
        }
        Line::Wait { ms } => {
            let s = (*ms as f64 / 1000.0).max(0.1);
            let t = format!("{s:.1} seconds")
                .replace(".0 seconds", " seconds")
                .replace("1 seconds", "1 second");
            (format!("wait {t}"), format!("waited {t}"))
        }
        Line::PressElement { .. } => {
            let e = element_name(element);
            (format!("press {e}"), format!("pressed {e}"))
        }
        Line::TypeElement { text, .. } => {
            let e = element_name(element);
            (
                format!("type {} into {e}", quoted(text)),
                format!("typed {} into {e}", quoted(text)),
            )
        }
        Line::FocusElement { .. } => {
            let e = element_name(element);
            (format!("select {e}"), format!("selected {e}"))
        }
        Line::Open { target } => (format!("open {}", quoted(target)), format!("opened {}", quoted(target))),
        Line::NoInput { .. } => return None,
    };
    let text = if preview { format!("Would {w}") } else { capitalize(&p) };
    Some(text)
}

fn past_of(verb: &str) -> String {
    format!("{verb}ed")
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Text the agent would type, shortened for the list.
fn quoted(text: &str) -> String {
    let one_line = text.replace(['\n', '\r'], " ⏎ ");
    let short: String = one_line.chars().take(60).collect();
    if one_line.chars().count() > 60 {
        format!("“{short}…”")
    } else {
        format!("“{short}”")
    }
}

fn key_name(k: &str) -> String {
    match k.to_ascii_lowercase().as_str() {
        "control" | "ctrl" => "Ctrl".into(),
        "cmd" | "command" | "win" | "super" | "meta" => "Windows key".into(),
        "alt" | "option" => "Alt".into(),
        "shift" => "Shift".into(),
        "return" | "enter" => "Enter".into(),
        "escape" | "esc" => "Esc".into(),
        "delete" | "backspace" => "Backspace".into(),
        "forwarddelete" => "Delete".into(),
        "space" => "Space".into(),
        "tab" => "Tab".into(),
        "pageup" => "Page Up".into(),
        "pagedown" => "Page Down".into(),
        "mouse" | "mouse_left" => "the mouse button".into(),
        other if other.len() == 1 => other.to_ascii_uppercase(),
        other => capitalize(other),
    }
}

fn keys_text(keys: &[String]) -> String {
    keys.iter().map(|k| key_name(k)).collect::<Vec<_>>().join("+")
}

/// "the “Save” button", from the element the client read back.
fn element_name(element: Option<&Value>) -> String {
    let get = |k: &str| {
        element
            .and_then(|e| e.get(k))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
    };
    let name = get("title").or_else(|| get("label"));
    let role = match get("role").as_deref() {
        Some("button") => "button",
        Some("field") => "field",
        Some("checkbox") => "checkbox",
        Some("link") => "link",
        Some("menuitem") => "menu item",
        Some("tab") => "tab",
        Some("combobox") => "list",
        _ => "item",
    };
    match name {
        Some(n) => format!("the {} {role}", quoted(&n)),
        None if role == "item" => "an item".into(),
        None => format!("a {role}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn steps_read_as_plain_words() {
        assert_eq!(
            describe("click 10 20", true, None).unwrap(),
            "Would click on the screen"
        );
        assert_eq!(describe("click 10 20", false, None).unwrap(), "Clicked on the screen");
        assert_eq!(describe(r#"type "hello""#, true, None).unwrap(), "Would type “hello”");
        assert_eq!(describe("press control+s", false, None).unwrap(), "Pressed Ctrl+S");
        assert_eq!(
            describe("press cmd+r", true, None).unwrap(),
            "Would press Windows key+R"
        );
        assert_eq!(describe("wait 1000", true, None).unwrap(), "Would wait 1 second");
        assert_eq!(describe("wait 2500", false, None).unwrap(), "Waited 2.5 seconds");
        assert_eq!(describe("scroll 1 1 0 3", true, None).unwrap(), "Would scroll down");
        let save = json!({"role": "button", "title": "Save", "label": null});
        assert_eq!(
            describe("press #3", false, Some(&save)).unwrap(),
            "Pressed the “Save” button"
        );
        assert_eq!(
            describe(r#"type #4 "Sam""#, true, None).unwrap(),
            "Would type “Sam” into an item"
        );
        assert_eq!(describe("done", true, None), None);
        assert_eq!(describe("not a command", true, None), None);
    }

    #[test]
    fn long_or_multiline_text_is_shortened() {
        let long = format!(r#"type "{}""#, "a".repeat(100));
        let d = describe(&long, true, None).unwrap();
        assert!(d.ends_with("…”") && d.chars().count() < 80, "{d}");
        let d = describe(r#"type "a\nb""#, true, None).unwrap();
        assert!(!d.contains('\n'), "{d}");
    }
}
