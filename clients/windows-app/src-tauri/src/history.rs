//! Past tasks, kept on this PC only (history.json next to settings), newest
//! first, at most `MAX`. Clear deletes the file. Nothing here is ever sent.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::settings::{TaskMode, write_atomic};

pub const MAX: usize = 100;
/// Long requests are cut for the list; the full text is not needed later.
const MAX_TEXT: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Done,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// Seconds since 1970 (UTC).
    pub at: u64,
    pub text: String,
    pub mode: TaskMode,
    /// The model's name as shown ("Demo", "OpenAI").
    pub model: String,
    /// What was shared: an app's name, or "Full screen".
    pub shared: String,
    pub outcome: Outcome,
    /// One plain sentence: the result or why it stopped.
    pub summary: String,
}

pub struct History {
    path: PathBuf,
}

impl History {
    pub fn new(dir: &Path) -> Self {
        History {
            path: dir.join("history.json"),
        }
    }

    pub fn list(&self) -> Vec<Entry> {
        std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn add(&self, mut e: Entry) -> Result<(), String> {
        e.text = cut(&e.text, MAX_TEXT);
        e.summary = cut(&e.summary, MAX_TEXT);
        let mut all = self.list();
        all.insert(0, e);
        all.truncate(MAX);
        write_atomic(&self.path, &serde_json::to_vec(&all).map_err(|e| e.to_string())?)
    }

    pub fn clear(&self) -> Result<(), String> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("cannot clear history: {e}")),
        }
    }
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max - 1).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(text: &str) -> Entry {
        Entry {
            at: 1,
            text: text.into(),
            mode: TaskMode::Preview,
            model: "Demo".into(),
            shared: "Notepad".into(),
            outcome: Outcome::Done,
            summary: "Done.".into(),
        }
    }

    #[test]
    fn newest_first_capped_and_clearable() {
        let d = std::env::temp_dir().join(format!("winfall-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let h = History::new(&d);
        assert!(h.list().is_empty());
        h.clear().unwrap(); // nothing to clear is fine
        for i in 0..(MAX + 5) {
            h.add(entry(&format!("task {i}"))).unwrap();
        }
        let all = h.list();
        assert_eq!(all.len(), MAX);
        assert_eq!(all[0].text, format!("task {}", MAX + 4));
        h.add(entry(&"x".repeat(2000))).unwrap();
        assert_eq!(h.list()[0].text.chars().count(), MAX_TEXT);
        h.clear().unwrap();
        assert!(h.list().is_empty());
        assert!(!d.join("history.json").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
