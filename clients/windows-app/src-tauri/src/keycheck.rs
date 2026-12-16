//! Test connection: one free request with the key (list models, or describe
//! the key), made by a small script run with the brain's own Python, so no
//! second HTTP stack ships in the app. The key goes to that process's
//! environment only; the answer is a verdict word, turned into plain words
//! here. Nothing is sent from the screen and nothing is billed.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::providers::{self, Provider};

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckResult {
    pub ok: bool,
    pub message: String,
}

fn result(ok: bool, message: impl Into<String>) -> CheckResult {
    CheckResult {
        ok,
        message: message.into(),
    }
}

/// The verdict in plain words.
pub fn explain(p: &Provider, model: &str, verdict: &str) -> CheckResult {
    match verdict {
        "valid" if p.id == "ollama" => result(true, "Connected to Ollama on this PC."),
        "valid" => result(true, format!("Connected. {} accepted the key.", p.name)),
        "refused" => result(
            false,
            format!(
                "{} did not accept this key. Check that you copied all of it and that it is a {} key.",
                p.name, p.name
            ),
        ),
        "limited" => result(
            false,
            format!(
                "The key works, but the {} account is out of credit or over its limit.",
                p.name
            ),
        ),
        "offline" if p.id == "ollama" => {
            result(false, "Ollama is not running on this PC. Start Ollama, then try again.")
        }
        "offline" => result(
            false,
            "No internet connection. Check that this PC is online, then try again.",
        ),
        "no-key" => result(false, "Add a key first."),
        "no-model" => result(
            false,
            format!(
                "Ollama is running, but the model {model} is not downloaded yet. Download it in Ollama, then try again."
            ),
        ),
        _ => result(
            false,
            format!("{} could not be reached right now. Try again in a minute.", p.name),
        ),
    }
}

/// The verdict word from the script's one JSON line.
pub fn parse(stdout: &str) -> Option<String> {
    let line = stdout.lines().rev().find(|l| l.trim_start().starts_with('{'))?;
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    v.get("verdict")?.as_str().map(str::to_string)
}

/// Run the check. `key` is None for Ollama and Demo.
pub fn check(python: &Path, script: &Path, p: &Provider, model: &str, key: Option<&str>) -> CheckResult {
    if p.id == "demo" {
        return result(true, "Demo needs no key and no internet.");
    }
    if p.key_env.is_some() && key.is_none() {
        return explain(p, model, "no-key");
    }
    let mut cmd = Command::new(python);
    cmd.arg("-I").arg("-B").arg(script).arg(p.id).arg(model);
    for env in providers::all_key_envs() {
        cmd.env_remove(env);
    }
    cmd.env_remove("WINFALL_CHECK_KEY");
    if let Some(k) = key {
        cmd.env("WINFALL_CHECK_KEY", k);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => return result(false, "Winfall's assistant is missing. Reinstall Winfall."),
    };
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return explain(p, model, "unreachable");
            }
        }
    }
    let mut out = String::new();
    if let Some(mut s) = child.stdout.take() {
        use std::io::Read;
        let _ = s.read_to_string(&mut out);
    }
    explain(p, model, &parse(&out).unwrap_or_else(|| "unreachable".into()))
}

/// Where the script is: next to the app's resources, or in the source tree
/// for a developer build.
pub fn script(resource_dir: Option<&Path>) -> std::path::PathBuf {
    if let Some(d) = resource_dir {
        let p = d.join("resources").join("keycheck.py");
        if p.is_file() {
            return p;
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("resources")
        .join("keycheck.py")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verdicts_are_plain_and_never_hold_the_key() {
        let openai = providers::by_id("openai").unwrap();
        assert!(explain(openai, "", "valid").ok);
        let r = explain(openai, "", "refused");
        assert!(!r.ok && r.message.contains("did not accept"));
        assert!(explain(openai, "", "offline").message.contains("internet"));
        let ollama = providers::by_id("ollama").unwrap();
        assert!(
            explain(ollama, "qwen2.5vl:7b", "offline")
                .message
                .contains("Ollama is not running")
        );
        assert!(
            explain(ollama, "qwen2.5vl:7b", "no-model")
                .message
                .contains("qwen2.5vl:7b")
        );
        assert_eq!(
            parse("noise\n{\"verdict\": \"valid\", \"status\": 200}\n").as_deref(),
            Some("valid")
        );
        assert_eq!(parse("Traceback"), None);
    }

    #[test]
    fn the_script_runs_with_the_brains_python_and_reports_offline_or_refused() {
        let python = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.venv/bin/python");
        if !python.is_file() {
            eprintln!("skipped: no repository venv");
            return;
        }
        let script = script(None);
        let demo = providers::demo();
        assert!(check(&python, &script, demo, "", None).ok);
        let openai = providers::by_id("openai").unwrap();
        assert_eq!(check(&python, &script, openai, "", None).message, "Add a key first.");
        // Ollama is not running here: the script must say so, not hang.
        let ollama = providers::by_id("ollama").unwrap();
        let r = check(&python, &script, ollama, "qwen2.5vl:7b", None);
        assert!(!r.ok, "{r:?}");
        assert!(r.message.contains("Ollama is not running"), "{r:?}");
    }
}
