//! The app core against the real brain (the repository's Python), with the
//! fake screen backends: nothing on this computer is captured or touched.
//! Skipped when the repository's venv is missing.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::app::{Core, Options};
use crate::approvals::InputEvidence;
use crate::brain_host::TEST_ENV;
use crate::events::{AssistantStatus, Recorder, StepStatus, UiEvent};
use crate::history::Outcome;
use crate::secrets::{KeyStore, MemStore};
use crate::settings::{Settings, TaskMode, Voice};
use crate::worker::{FakePlatform, Platform, Share};

static SERIAL: Mutex<()> = Mutex::new(());

/// The brain's interpreter: WINFALL_PYTHON (CI), else the repository's venv.
fn python() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("WINFALL_PYTHON").map(PathBuf::from)
        && p.is_file()
    {
        return Some(p);
    }
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    [".venv/bin/python", ".venv/Scripts/python.exe"]
        .iter()
        .map(|v| repo.join(v))
        .find(|p| p.is_file())
}

pub(crate) struct Live {
    pub(crate) core: Arc<Core>,
    pub(crate) rec: Arc<Recorder>,
    pub(crate) seen: Vec<UiEvent>,
    keys: Arc<MemStore>,
    _guard: MutexGuard<'static, ()>,
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("winfall-live-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn live(name: &str, env: &[(&str, &str)], brain: Option<(&str, &str)>, stt: Option<&str>) -> Option<Live> {
    live_on(
        name,
        env,
        brain,
        stt,
        Arc::new(FakePlatform),
        crate::approvals::no_evidence(),
    )
}

/// `live` on a given platform: the desktop tests pass the real one.
pub(crate) fn live_on(
    name: &str,
    env: &[(&str, &str)],
    brain: Option<(&str, &str)>,
    stt: Option<&str>,
    platform: Arc<dyn Platform>,
    evidence: InputEvidence,
) -> Option<Live> {
    let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(py) = python() else {
        eprintln!("skipped: no repository venv");
        return None;
    };
    *TEST_ENV.lock().unwrap() = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let rec = Arc::new(Recorder::default());
    let keys = Arc::new(MemStore::default());
    let core = Core::new(Options {
        dir: dir(name),
        resource_dir: None,
        keys: keys.clone(),
        platform,
        sink: rec.clone(),
        evidence,
        autostart: Box::new(|_| Ok(())),
        python: Some((py, false)),
        stt: stt.map(str::to_string),
        brain_override: brain.map(|(a, b)| (a.to_string(), b.to_string())),
        start_wait: Duration::from_secs(60),
    });
    core.start();
    Some(Live {
        core,
        rec,
        seen: Vec::new(),
        keys,
        _guard: guard,
    })
}

impl Live {
    /// Wait for an event matching `f`; returns it.
    pub(crate) fn until(&mut self, what: &str, wait: Duration, f: impl Fn(&UiEvent) -> bool) -> UiEvent {
        let deadline = Instant::now() + wait;
        let mut from = 0;
        loop {
            self.seen.extend(self.rec.take());
            if let Some(e) = self.seen[from..].iter().find(|e| f(e)) {
                return e.clone();
            }
            from = self.seen.len();
            assert!(
                Instant::now() < deadline,
                "no {what} within {wait:?}; saw {:#?}",
                self.seen
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub(crate) fn ready(&mut self) {
        self.until("ready", Duration::from_secs(60), |e| {
            matches!(
                e,
                UiEvent::Assistant {
                    status: AssistantStatus::Ready,
                    ..
                }
            )
        });
    }

    pub(crate) fn finished(&mut self, task: u64, wait: Duration) -> (Outcome, String) {
        match self.until(
            "finished",
            wait,
            |e| matches!(e, UiEvent::Finished { task: t, .. } if *t == task),
        ) {
            UiEvent::Finished { outcome, summary, .. } => (outcome, summary),
            _ => unreachable!(),
        }
    }

    pub(crate) fn steps(&self, task: u64) -> Vec<(String, StepStatus)> {
        self.seen
            .iter()
            .filter_map(|e| match e {
                UiEvent::Step {
                    task: t, text, status, ..
                } if *t == task => Some((text.clone(), *status)),
                _ => None,
            })
            .collect()
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.core.shutdown();
        TEST_ENV.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn fixture_app() -> Share {
    Share::App {
        pid: freefall_client_core::runner::FAKE_TARGET.pid,
        exe: "fixture.exe".into(),
        name: "Test app".into(),
    }
}

/// End a process at once, as a crash would.
fn kill_hard(pid: u32) {
    let ok = if cfg!(windows) {
        std::process::Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .status()
    } else {
        std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status()
    }
    .unwrap();
    assert!(ok.success(), "could not end {pid}");
}

fn alive(pid: u32) -> bool {
    if cfg!(windows) {
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
    } else {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
}

pub(crate) fn script(name: &str, text: &str) -> String {
    let p = std::env::temp_dir().join(format!("winfall-script-{name}-{}.txt", std::process::id()));
    std::fs::write(&p, text).unwrap();
    p.display().to_string()
}

#[test]
fn demo_previews_every_step_and_is_saved_in_history() {
    let Some(mut l) = live("demo", &[], None, None) else {
        return;
    };
    l.ready();
    // Do is asked for, but Demo only ever previews.
    let id = l
        .core
        .start_task("Open Notepad and type hello".into(), TaskMode::Do, fixture_app())
        .unwrap();
    let (outcome, summary) = l.finished(id, Duration::from_secs(30));
    assert_eq!(outcome, Outcome::Done, "{summary}");
    let steps = l.steps(id);
    assert!(steps.len() >= 2, "{steps:?} {:#?}", l.seen);
    assert!(
        steps
            .iter()
            .all(|(t, s)| *s == StepStatus::Planned && t.starts_with("Would ")),
        "{steps:?}"
    );
    assert!(
        steps.iter().any(|(t, _)| t == "Would type “hello from Winfall”"),
        "{steps:?}"
    );
    // Winfall's own script and words: no jargon, and an honest ending.
    assert!(
        summary.starts_with("Preview finished") && summary.contains("Nothing was clicked or typed"),
        "{summary}"
    );
    let replies: Vec<&String> = l
        .seen
        .iter()
        .filter_map(|e| match e {
            UiEvent::Reply { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert!(!replies.is_empty());
    assert!(
        replies.iter().all(|r| !r.to_lowercase().contains("dry run")),
        "{replies:?}"
    );
    assert!(l.seen.iter().any(|e| matches!(e,
        UiEvent::TaskStarted { mode: TaskMode::Preview, sharing, .. } if sharing == "Test app")));
    let h = l.core.history();
    assert_eq!(h.len(), 1);
    assert_eq!(
        (h[0].mode, h[0].outcome, h[0].shared.as_str()),
        (TaskMode::Preview, Outcome::Done, "Test app")
    );
    assert!(l.core.wait_task(Duration::from_secs(2)));
    assert_eq!(l.core.running_task(), None);
    // The app shared last time is suggested again; the mode stays Preview.
    let s = l.core.settings();
    assert_eq!(
        (s.last_app.as_deref(), s.mode),
        (Some("fixture.exe"), TaskMode::Preview)
    );
    l.core.clear_history().unwrap();
    assert!(l.core.history().is_empty());
}

#[test]
fn stop_mid_task_ends_it_at_once() {
    // A slow model: each chunk 120 ms apart.
    let Some(mut l) = live("stop", &[("FREEFALL_FAKE_CHUNK_MS", "120")], None, None) else {
        return;
    };
    l.ready();
    let id = l
        .core
        .start_task("Open Notepad and type hello".into(), TaskMode::Preview, Share::Screen)
        .unwrap();
    assert!(
        l.core
            .start_task("again".into(), TaskMode::Preview, Share::Screen)
            .is_err(),
        "one task at a time"
    );
    l.until("planning", Duration::from_secs(20), |e| {
        matches!(e, UiEvent::Reply { .. })
    });
    let stopped_at = Instant::now();
    assert!(l.core.stop_task());
    let (outcome, summary) = l.finished(id, Duration::from_secs(5));
    assert!(
        stopped_at.elapsed() < Duration::from_secs(3),
        "{:?}",
        stopped_at.elapsed()
    );
    assert_eq!(outcome, Outcome::Stopped, "{summary}");
    assert!(summary.starts_with("Stopped"), "{summary}");
    let steps = l.steps(id).len();
    std::thread::sleep(Duration::from_millis(800));
    l.seen.extend(l.rec.take());
    assert_eq!(l.steps(id).len(), steps, "nothing runs after Stop");
    assert!(l.core.wait_task(Duration::from_secs(2)));
}

#[test]
fn a_brain_that_dies_is_restarted_and_works_again() {
    let Some(mut l) = live("crash", &[], None, None) else {
        return;
    };
    l.ready();
    let pid = l.core.brain_pid().unwrap();
    kill_hard(pid);
    l.seen.clear();
    l.until("restarting", Duration::from_secs(10), |e| {
        matches!(e, UiEvent::Assistant { status: AssistantStatus::Restarting, message: Some(m) } if m.contains("stopped"))
    });
    l.ready();
    let new = l.core.brain_pid().unwrap();
    assert_ne!(pid, new);
    let id = l
        .core
        .start_task("Open Notepad".into(), TaskMode::Preview, Share::Screen)
        .unwrap();
    assert_eq!(l.finished(id, Duration::from_secs(30)).0, Outcome::Done);
}

#[test]
fn a_model_without_its_key_says_what_to_do_and_never_starts() {
    let Some(mut l) = live("nokey", &[], None, None) else {
        return;
    };
    l.ready();
    let mut s = l.core.settings();
    s.provider = "openai".into();
    l.core.save_settings(s).unwrap();
    let off = l.until("off", Duration::from_secs(10), |e| {
        matches!(
            e,
            UiEvent::Assistant {
                status: AssistantStatus::Off,
                ..
            }
        )
    });
    assert!(
        matches!(&off, UiEvent::Assistant { message: Some(m), .. } if m == "Add your OpenAI key in Settings to use OpenAI."),
        "{off:?}"
    );
    assert_eq!(l.core.brain_pid(), None, "the old brain is stopped");
    let id = l
        .core
        .start_task("Open Notepad".into(), TaskMode::Preview, Share::Screen)
        .unwrap();
    let (outcome, summary) = l.finished(id, Duration::from_secs(5));
    assert_eq!(
        (outcome, summary.as_str()),
        (Outcome::Failed, "Add your OpenAI key in Settings to use OpenAI.")
    );
}

#[test]
fn a_wrong_key_or_no_internet_fails_in_plain_words_and_never_shows_the_key() {
    let Some(mut l) = live("badkey", &[], None, None) else {
        return;
    };
    l.ready();
    let key = "sk-test-winfall-not-a-real-key-0123456789";
    l.core.set_key("OPENAI_API_KEY", key).unwrap();
    assert!(l.core.set_key("PATH", key).is_err(), "only model keys");
    let mut s = l.core.settings();
    s.provider = "openai".into();
    l.core.save_settings(s).unwrap();
    // The new brain (with the key) replaces the Demo one.
    l.seen.clear();
    l.ready();
    let id = l
        .core
        .start_task(
            "Write a short thank-you note in the open document".into(),
            TaskMode::Preview,
            Share::Screen,
        )
        .unwrap();
    let (outcome, summary) = l.finished(id, Duration::from_secs(90));
    assert_eq!(outcome, Outcome::Failed, "{summary} {:#?}", l.seen);
    assert!(
        summary.contains("could not be reached") || summary.contains("did not accept your key"),
        "{summary}"
    );
    let all = format!("{:?}", l.seen);
    assert!(!all.contains("not-a-real-key"), "the key never reaches the UI");
    assert!(!l.core.diagnostics().contains("not-a-real-key"), "nor diagnostics");
    assert!(!summary.is_empty());
    eprintln!("wrong key / offline summary: {summary}");
    // Test connection says it in plain words too (offline here, or refused).
    let r = l.core.test_connection("openai", "");
    assert!(!r.ok);
    assert!(!r.message.contains(key));
    eprintln!("test connection: {}", r.message);
    l.core.delete_key("OPENAI_API_KEY").unwrap();
    assert!(!l.keys.has("OPENAI_API_KEY"));
}

/// A model that types into the shared app: the brain's gate asks first, the
/// app asks the person, and only an armed Allow lets it run.
type Run = (Vec<UiEvent>, Outcome, String, Vec<(String, StepStatus)>);

fn approval_run(allow: Option<bool>, stop: bool) -> Option<Run> {
    let file = script("approval", "type \"Pay the invoice now\"\n---\ndone \"finished\"\n");
    let mut l = live(
        "approval",
        &[("FREEFALL_FAKE_SCRIPT_FILE", file.as_str())],
        Some(("fake:pay", "local")),
        None,
    )?;
    l.ready();
    let id = l
        .core
        .start_task("Pay the invoice".into(), TaskMode::Do, fixture_app())
        .unwrap();
    let q = l.until("approval", Duration::from_secs(30), |e| {
        matches!(e, UiEvent::Approval { .. })
    });
    let UiEvent::Approval {
        id: qid,
        summary,
        seconds,
    } = q
    else {
        unreachable!()
    };
    assert!(summary.contains("Pay the invoice now"), "{summary}");
    assert!((5..=120).contains(&seconds));
    let b = l.core.broker.clone();
    // Before the dialog is on screen and armed, Allow does nothing.
    assert!(b.answer(qid, true).is_err());
    b.shown(qid);
    assert!(b.answer(qid, true).is_err(), "typed ahead");
    if stop {
        l.core.stop_task();
    } else {
        std::thread::sleep(crate::approvals::ARM + Duration::from_millis(50));
        b.armed(qid);
        match allow {
            Some(a) => b.answer(qid, a).unwrap(),
            None => b.closed(qid),
        }
    }
    let (outcome, text) = l.finished(id, Duration::from_secs(30));
    let steps = l.steps(id);
    Some((l.seen.clone(), outcome, text, steps))
}

pub(crate) fn closed(events: &[UiEvent]) -> Option<bool> {
    events.iter().find_map(|e| match e {
        UiEvent::ApprovalClosed { approved, .. } => Some(*approved),
        _ => None,
    })
}

#[test]
fn allow_once_runs_the_step() {
    let Some((events, outcome, summary, steps)) = approval_run(Some(true), false) else {
        return;
    };
    assert_eq!(closed(&events), Some(true));
    assert_eq!(outcome, Outcome::Done, "{summary}");
    assert!(
        steps
            .iter()
            .any(|(t, s)| t.starts_with("Typed") && *s == StepStatus::Done),
        "{steps:?}"
    );
}

#[test]
fn deny_closing_and_stop_never_run_the_step() {
    for (allow, stop) in [(Some(false), false), (None, false), (None, true)] {
        let Some((events, outcome, summary, steps)) = approval_run(allow, stop) else {
            return;
        };
        assert_eq!(closed(&events), Some(false), "{allow:?} {stop}");
        assert!(
            !steps
                .iter()
                .any(|(t, s)| t.starts_with("Typed") && *s == StepStatus::Done),
            "{allow:?} {stop}: {steps:?} {summary}"
        );
        if stop {
            assert_eq!(outcome, Outcome::Stopped, "{summary}");
        }
    }
}

#[test]
fn push_to_talk_shows_the_words_and_starts_nothing() {
    let Some(mut l) = live("voice", &[], None, Some("fake:open notepad and type hello")) else {
        return;
    };
    let mut s = l.core.settings();
    s.voice = Voice::Cloud;
    l.core.save_settings(s).unwrap();
    l.ready();
    // The brain restarts with the speech setting; wait until it settled.
    std::thread::sleep(Duration::from_millis(500));
    l.ready();
    let conn = l.core.voice_begin().unwrap();
    assert!(l.core.voice_begin().is_err(), "one recording at a time");
    let (tx, rx) = std::sync::mpsc::channel();
    // Two seconds of a quiet tone, in 20 ms chunks.
    for i in 0..100 {
        let chunk: Vec<u8> = (0..480)
            .flat_map(|n| ((((i * 480 + n) as f32 * 0.05).sin() * 3000.0) as i16).to_le_bytes())
            .collect();
        tx.send(chunk).unwrap();
    }
    drop(tx);
    let sink = l.rec.clone();
    let core = l.core.clone();
    std::thread::spawn(move || {
        crate::voice::transcribe(&conn.url, conn.proof, rx, sink);
        core.voice_done();
    });
    let t = l.until("transcript", Duration::from_secs(30), |e| {
        matches!(e, UiEvent::Transcript { .. } | UiEvent::VoiceError { .. })
    });
    assert_eq!(
        t,
        UiEvent::Transcript {
            text: "open notepad and type hello".into()
        }
    );
    std::thread::sleep(Duration::from_millis(500));
    l.seen.extend(l.rec.take());
    assert!(
        !l.seen
            .iter()
            .any(|e| matches!(e, UiEvent::TaskStarted { .. } | UiEvent::Step { .. }))
    );
    assert!(
        l.seen
            .iter()
            .any(|e| matches!(e, UiEvent::VoiceLevel { level } if *level > 0.0))
    );
}

#[test]
fn quitting_leaves_no_brain_running() {
    let Some(mut l) = live("quit", &[], None, None) else {
        return;
    };
    l.ready();
    let pid = l.core.brain_pid().unwrap();
    assert!(alive(pid));
    l.core.shutdown();
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!alive(pid), "brain {pid} still running");
    assert!(l.core.start_task("x".into(), TaskMode::Preview, Share::Screen).is_err());
}

#[test]
fn settings_survive_a_restart_and_keys_never_reach_the_file() {
    let Some(l) = live("settings", &[], None, None) else {
        return;
    };
    let mut s = Settings {
        onboarded: true,
        provider: "anthropic".into(),
        ..Settings::default()
    };
    s.hotkey_bar = "ctrl+alt+b".into();
    let saved = l.core.save_settings(s.clone()).unwrap();
    assert_eq!(saved.hotkey_bar, "Ctrl+Alt+B");
    s.hotkey_bar = "Ctrl+Alt+B".into();
    let mut esc = s.clone();
    esc.hotkey_talk = "Ctrl+Esc".into();
    assert!(l.core.save_settings(esc).is_err(), "Esc is for stopping");
    l.core
        .set_key("ANTHROPIC_API_KEY", "sk-ant-test-0123456789abcdef")
        .unwrap();
    let file = std::fs::read_to_string(dir_of(&l).join("settings.json")).unwrap();
    assert!(file.contains("\"provider\": \"anthropic\""));
    assert!(!file.contains("sk-ant"));
    assert_eq!(crate::settings::SettingsFile::new(&dir_of(&l)).load(), s);
}

fn dir_of(_l: &Live) -> PathBuf {
    std::env::temp_dir().join(format!("winfall-live-settings-{}", std::process::id()))
}
