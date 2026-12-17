//! One task on its own thread: connect to the app's brain with the owner
//! proof, share what the person picked, send the request, and turn the
//! session into typed UI events until the task ends. Built on the shared
//! client core (`freefall_client_core::Client`), as the CLI runner is; the
//! UI thread never waits on any of it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use freefall_client_core::backend::Backends;
use freefall_client_core::privacy::{CaptureScope, TargetBinding, private_display};
use freefall_client_core::protocol::{BrainEvent, CommandResult, Mode};
use freefall_client_core::safety::{ConfirmPolicy, UserEvent, UserEventKind};
use freefall_client_core::session::{OwnerProof, UserMonitor};
use freefall_client_core::transport::WsTransport;
use freefall_client_core::{Client, ClientConfig};

use crate::approvals::Broker;
use crate::events::{Sink, StepStatus, TaskState, UiEvent};
use crate::history::{Entry, Outcome};
use crate::settings::TaskMode;
use crate::steps;

pub const CLIENT_NAME: &str = concat!("winfall/", env!("CARGO_PKG_VERSION"));

/// What the agent may see while a task runs.
#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Share {
    /// Private mode: one app instance (pid, checked against its start time).
    App { pid: u32, exe: String, name: String },
    /// The whole primary display. An explicit choice with a warning.
    Screen,
}

impl Share {
    pub fn label(&self) -> String {
        match self {
            Share::App { name, .. } => name.clone(),
            Share::Screen => "Full screen".into(),
        }
    }
}

pub struct TaskRequest {
    pub id: u64,
    pub text: String,
    pub mode: TaskMode,
    pub share: Share,
    /// The model as shown ("Demo", "OpenAI").
    pub model_name: String,
    /// The Demo model: Preview only, whatever was asked.
    pub scripted: bool,
    pub budget: Duration,
}

/// Where the brain listens and how to prove this app started it.
pub struct Connection {
    pub url: String,
    pub proof: Option<OwnerProof>,
}

/// What a platform gives a task: the OS backends for the share, the bound
/// app instance and the user-input monitor (Esc twice, takeover).
pub struct Prepared {
    pub backends: Backends,
    pub binding: Option<TargetBinding>,
    pub monitor: Option<UserMonitor>,
}

pub trait Platform: Send + Sync + 'static {
    /// Runs on the task's thread (the backends are not Send).
    fn prepare(&self, share: &Share, mode: Mode) -> Result<Prepared, String>;
}

/// Fake capture, accessibility and input: nothing on this PC is captured or
/// touched. Used for tests and for builds without the Windows backends.
pub struct FakePlatform;

impl Platform for FakePlatform {
    fn prepare(&self, share: &Share, _mode: Mode) -> Result<Prepared, String> {
        let binding = match share {
            Share::App { .. } => Some(freefall_client_core::runner::FAKE_TARGET),
            Share::Screen => None,
        };
        let (backends, _) = freefall_client_core::fakes::backends(binding);
        Ok(Prepared {
            backends,
            binding,
            monitor: None,
        })
    }
}

/// The session mode for what the person picked. Demo is always a preview.
pub fn session_mode(mode: TaskMode, scripted: bool) -> Mode {
    if scripted {
        return Mode::DryRun;
    }
    match mode {
        TaskMode::Preview => Mode::DryRun,
        TaskMode::Guide => Mode::Guide,
        TaskMode::Do => Mode::Background,
    }
}

/// Refused before anything is shared.
pub fn check_request(r: &TaskRequest) -> Result<(), String> {
    if r.text.trim().is_empty() {
        return Err("Type what you want done first.".into());
    }
    if r.text.chars().count() > 4000 {
        return Err("That request is too long. Keep it under 4,000 characters.".into());
    }
    if session_mode(r.mode, r.scripted) == Mode::Background && r.share == Share::Screen {
        return Err("To let Winfall act, share one app. Full screen is for Preview and Guide me only.".into());
    }
    Ok(())
}

/// How it ended, for the UI and History.
pub struct Ended {
    pub outcome: Outcome,
    pub summary: String,
}

/// Run one task to its end on this thread. Emits its events up to the end;
/// returns the History entry. The caller saves it, then sends `Finished`,
/// so whoever hears that the task ended finds it in History.
pub fn run(
    r: TaskRequest,
    conn: Connection,
    platform: &dyn Platform,
    sink: Arc<dyn Sink>,
    broker: Arc<Broker>,
    stop: Arc<AtomicBool>,
) -> Entry {
    let mode = session_mode(r.mode, r.scripted);
    sink.emit(UiEvent::TaskStarted {
        task: r.id,
        text: r.text.clone(),
        sharing: r.share.label(),
        mode: if r.scripted { TaskMode::Preview } else { r.mode },
    });
    let ended = match check_request(&r) {
        Err(e) => Ended {
            outcome: Outcome::Failed,
            summary: e,
        },
        Ok(()) => drive(&r, mode, conn, platform, &sink, &broker, &stop),
    };
    broker.cancel_all();
    Entry {
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        text: r.text,
        mode: if r.scripted { TaskMode::Preview } else { r.mode },
        model: r.model_name,
        shared: r.share.label(),
        outcome: ended.outcome,
        summary: ended.summary,
    }
}

/// Two Esc presses by the person within a second (not the agent's input).
fn esc_twice(events: &[UserEvent]) -> bool {
    let escapes: Vec<f64> = events
        .iter()
        .filter(|e| e.tag != freefall_client_core::safety::EVENT_TAG)
        .filter(|e| matches!(e.kind, UserEventKind::KeyDown { escape: true }))
        .map(|e| e.t)
        .collect();
    escapes.windows(2).any(|w| (0.0..=1.0).contains(&(w[1] - w[0])))
}

fn drive(
    r: &TaskRequest,
    mode: Mode,
    conn: Connection,
    platform: &dyn Platform,
    sink: &Arc<dyn Sink>,
    broker: &Arc<Broker>,
    stop: &Arc<AtomicBool>,
) -> Ended {
    let task = r.id;
    let state = |s: TaskState| sink.emit(UiEvent::TaskState { task, state: s });
    state(TaskState::Connecting);
    let failed = |summary: String| Ended {
        outcome: Outcome::Failed,
        summary,
    };
    let prepared = match platform.prepare(&r.share, mode) {
        Ok(p) => p,
        Err(e) => return failed(e),
    };
    let mut cfg = ClientConfig::new(CLIENT_NAME);
    cfg.platform = Some("windows".into());
    cfg.mode = mode;
    cfg.confirm = ConfirmPolicy::Ask;
    cfg.owner = conn.proof;
    if let (Share::App { name, exe, .. }, Some(binding)) = (&r.share, prepared.binding) {
        let displays = prepared.backends.capture.displays();
        let display = match displays.as_slice() {
            [] => return failed("No display was found.".into()),
            [only] => only.id,
            many => match private_display(binding, many, &prepared.backends.capture.windows()) {
                Some(d) => d,
                None => return failed(format!("{name} has no window on screen. Open it, then try again.")),
            },
        };
        cfg.scope = CaptureScope::Private {
            display,
            binding,
            name: exe.trim_end_matches(".exe").to_string(),
        };
    }
    let transport = match WsTransport::connect(&conn.url, Duration::from_secs(5)) {
        Ok(t) => t,
        Err(_) => {
            return failed("Winfall's assistant is not answering. It will be restarted; try again in a moment.".into());
        }
    };
    let mut c = Client::new(cfg, transport, prepared.backends);
    c.set_stop_signal(stop.clone());

    // The input hooks feed both the session (Esc twice, takeover) and the
    // approval dialog's wait, which drains them while the session is blocked.
    let buffered: Rc<RefCell<Vec<UserEvent>>> = Rc::new(RefCell::new(Vec::new()));
    let monitor: Option<Rc<RefCell<UserMonitor>>> = prepared.monitor.map(|m| Rc::new(RefCell::new(m)));
    if let Some(m) = &monitor {
        let (m, buf) = (m.clone(), buffered.clone());
        c.set_user_monitor(Box::new(move || {
            let mut out: Vec<UserEvent> = buf.borrow_mut().drain(..).collect();
            out.extend((m.borrow_mut())());
            out
        }));
    }
    {
        let (broker, stop, sink) = (broker.clone(), stop.clone(), sink.clone());
        let (monitor, buf) = (monitor.clone(), buffered.clone());
        c.set_confirm_asker(Box::new(move |req| {
            sink.emit(UiEvent::TaskState {
                task,
                state: TaskState::WaitingForYou,
            });
            let mut tick = || {
                if let Some(m) = &monitor {
                    let fresh = (m.borrow_mut())();
                    buf.borrow_mut().extend(fresh);
                    if esc_twice(&buf.borrow()) {
                        // Esc twice stops the whole task, not only this question.
                        stop.store(true, std::sync::atomic::Ordering::SeqCst);
                        return true;
                    }
                }
                false
            };
            let ok = broker.ask(&req.summary, req.countdown_s, &stop, &mut tick);
            sink.emit(UiEvent::TaskState {
                task,
                state: if ok { TaskState::Acting } else { TaskState::Planning },
            });
            ok
        }));
    }

    if let Err(e) = c.start(Duration::from_secs(8)) {
        return failed(if e.contains("did not prove") || e.contains("before proving") {
            "Another program answered instead of Winfall's assistant, so nothing was shared. Restart Winfall.".into()
        } else {
            "Winfall's assistant did not answer. Try again in a moment.".into()
        });
    }
    state(TaskState::Planning);
    match c.capture_once() {
        Ok(true) => {}
        Ok(false) => {
            let why = match &r.share {
                Share::App { name, .. } => {
                    format!("Winfall cannot see {name}. Make sure it is open and not minimized.")
                }
                Share::Screen => "Winfall cannot see the screen.".into(),
            };
            sink.emit(UiEvent::Notice {
                task: Some(task),
                message: why.clone(),
            });
            c.log.clear();
            return Ended {
                outcome: Outcome::Failed,
                summary: why,
            };
        }
        Err(_) => return failed("The screen could not be captured.".into()),
    }
    if c.send_text(&r.text).is_err() {
        return failed("Winfall's assistant stopped answering.".into());
    }

    let preview = mode == Mode::DryRun;
    let mut lines: HashMap<String, String> = HashMap::new();
    let mut shown = 0usize;
    let mut said: Vec<String> = Vec::new();
    let mut steps_done = 0usize;
    let start = Instant::now();
    let mut last_frame = Instant::now();
    let mut stopping_since: Option<Instant> = None;
    let mut acted = false;
    let mut last_error: Option<String> = None;

    let outcome = loop {
        if start.elapsed() >= r.budget {
            let _ = c.stop_now();
            break Ended {
                outcome: Outcome::Stopped,
                summary: "Stopped: the task took longer than the time limit.".into(),
            };
        }
        match c.poll_user() {
            Ok(_) => {}
            Err(_) => break failed("Winfall's assistant stopped answering.".into()),
        }
        if c.stopped() && stopping_since.is_none() {
            stopping_since = Some(Instant::now());
            state(TaskState::Stopping);
            broker.cancel_all();
        }
        let event = match c.pump(Duration::from_millis(100)) {
            Ok(e) => e,
            Err(_) if c.stopped() => break stopped_summary(steps_done),
            Err(_) => {
                break failed("Winfall's assistant stopped unexpectedly. It is being restarted; try again.".into());
            }
        };
        // The lines first: the client may already have run them (results
        // arrive in the same pump).
        if let Some(BrainEvent::Commands(cmds)) = &event {
            for cmd in &cmds.cmds {
                lines.insert(cmd.cmd_id.clone(), cmd.line.clone());
            }
        }
        // Steps: every result not shown yet, in order.
        while shown < c.results.len() {
            let res: &CommandResult = &c.results[shown];
            shown += 1;
            if let Some(line) = lines.get(&res.cmd_id)
                && let Some(text) = describe(line, preview, res)
            {
                steps_done += 1;
                let status = if !res.ok {
                    StepStatus::Failed
                } else if preview {
                    StepStatus::Planned
                } else {
                    acted = true;
                    StepStatus::Done
                };
                sink.emit(UiEvent::Step {
                    task,
                    id: res.cmd_id.clone(),
                    text,
                    status,
                    detail: res.error.as_deref().map(plain_error),
                });
            }
        }
        match event {
            Some(BrainEvent::Commands(_)) => {
                if !c.stopped() {
                    state(if preview {
                        TaskState::Planning
                    } else {
                        TaskState::Acting
                    });
                }
            }
            Some(BrainEvent::Say(s)) => {
                said.push(s.text.clone());
                sink.emit(UiEvent::Reply { task, text: s.text });
            }
            Some(BrainEvent::Error(e)) => {
                if let Some(msg) = brain_error(&e.code, &e.message) {
                    sink.emit(UiEvent::Notice {
                        task: Some(task),
                        message: msg.clone(),
                    });
                    last_error = Some(msg.clone());
                    if e.code == "missing_key" {
                        let _ = c.stop_now();
                        break failed(msg);
                    }
                }
            }
            Some(BrainEvent::TaskUpdated(t)) => match t.state.as_str() {
                "done" => {
                    break Ended {
                        outcome: Outcome::Done,
                        summary: done_summary(preview, acted, steps_done, &said),
                    };
                }
                "stopped" => {
                    break if c.stopped() {
                        stopped_summary(steps_done)
                    } else if let Some(why) = last_error.take() {
                        Ended {
                            outcome: Outcome::Failed,
                            summary: why,
                        }
                    } else {
                        Ended {
                            outcome: Outcome::Stopped,
                            summary: said
                                .last()
                                .cloned()
                                .unwrap_or_else(|| "The task was stopped before it finished.".into()),
                        }
                    };
                }
                _ => {}
            },
            _ => {}
        }
        if let Some(since) = stopping_since
            && since.elapsed() > Duration::from_secs(2)
        {
            break stopped_summary(steps_done);
        }
        if !c.stopped() && last_frame.elapsed() >= Duration::from_secs(1) {
            let _ = c.capture_once();
            last_frame = Instant::now();
        }
    };
    // Never leave a key or button down (the session's Drop does it too).
    let _ = c.release_input();
    outcome
}

fn describe(line: &str, preview: bool, res: &CommandResult) -> Option<String> {
    let element = res.observed.as_ref().and_then(|o| o.get("element"));
    steps::describe(line, preview, element)
}

fn stopped_summary(steps: usize) -> Ended {
    Ended {
        outcome: Outcome::Stopped,
        summary: if steps == 0 {
            "Stopped. Nothing was done.".into()
        } else {
            "Stopped. Nothing else will run, and every key and mouse button was let go.".into()
        },
    }
}

fn done_summary(preview: bool, acted: bool, steps: usize, said: &[String]) -> String {
    // A preview always ends in the app's own words: what it says is true
    // whatever the model wrote, and the model's lines are shown as replies.
    if !preview {
        if let Some(last) = said.last() {
            return last.clone();
        }
    }
    match (preview, acted, steps) {
        (true, _, 0) => "Preview finished. Nothing was planned on screen.".into(),
        (true, _, 1) => "Preview finished: 1 step planned. Nothing was clicked or typed.".into(),
        (true, _, n) => format!("Preview finished: {n} steps planned. Nothing was clicked or typed."),
        (false, true, _) => "Done.".into(),
        (false, false, _) => "Finished.".into(),
    }
}

/// A step's error in plain words.
pub fn plain_error(e: &str) -> String {
    let e = e.trim_start_matches("bad_command: ");
    let s = if e.starts_with("off_target") {
        "That is outside the app you shared, so it was not done."
    } else if e == "stale_target" {
        "The screen changed before this step, so it was skipped."
    } else if e == "element_disabled" {
        "That control is turned off."
    } else if e.starts_with("background_focus") {
        "This would take over your keyboard, which this mode does not allow."
    } else if e.contains("guide mode never acts") {
        "Guide me only shows and explains."
    } else if e == "no_target_app" {
        "Share one app to let Winfall act."
    } else if e.contains("stopped by the user") || e.contains("interrupted by the user") {
        "Not done: you stopped or took over."
    } else if e.contains("needs consent") {
        "Not allowed in this mode."
    } else {
        "Not done."
    };
    s.into()
}

/// A brain `error` event in plain words; None for ones the UI need not show.
/// The brain's own text can quote the screen or the model, so it is never
/// shown as is (except its push-to-talk messages, which are its own words).
pub fn brain_error(code: &str, message: &str) -> Option<String> {
    let m = message.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| m.contains(w));
    Some(match code {
        "missing_key" => "This model needs a key. Add it in Settings, then try again.".into(),
        "dry_run_only" => "The Demo model only previews.".into(),
        "busy" => "Winfall is still working on the last request.".into(),
        "audio" | "audio_empty" | "audio_busy" => message.chars().take(160).collect(),
        "timeout" => "The task took too long, so it was stopped.".into(),
        "max_turns" => "Winfall stopped after many steps without finishing. Try a shorter request.".into(),
        "stuck" => "Winfall stopped: the same steps kept repeating.".into(),
        "agent_acting" | "acting_lock" => {
            "Another Winfall or Freefall task is acting on this PC. Stop it first.".into()
        }
        "error" | "provider" | "model" | "task" => {
            // Network first: a proxy or firewall that blocks the way out
            // answers 403 too, and that is no reason to doubt the key.
            if has(&[
                "connect",
                "tunnel",
                "timed out",
                "timeout",
                "network",
                "resolve",
                "dns",
                "proxy",
                "unreachable",
                "getaddrinfo",
            ]) {
                "The model could not be reached. Check this PC's internet connection, then try again.".into()
            } else if has(&[
                "401",
                "403",
                "unauthorized",
                "invalid api key",
                "incorrect api key",
                "invalid_api_key",
                "permission",
            ]) {
                "The model did not accept your key. Check it in Settings with Test connection.".into()
            } else if has(&["402", "429", "quota", "credit", "rate limit", "insufficient"]) {
                "The model's account is out of credit or over its limit.".into()
            } else if code == "task" {
                "Something went wrong in Winfall's assistant. Try again.".into()
            } else {
                "The model could not answer. Try again, or use Test connection in Settings.".into()
            }
        }
        // The assistant ended the task itself; its message may quote the
        // screen, so only its reason is matched, never shown.
        "stopped" => {
            if has(&["esc pressed twice"]) {
                "Stopped: Esc was pressed twice.".into()
            } else if has(&["failed or denied", "was denied", "failed"]) {
                "Winfall stopped because a step could not be done. The step marked Not done says why.".into()
            } else if has(&["no fresh frame"]) {
                "Winfall stopped: the shared app's window stopped changing on screen. Try again.".into()
            } else if has(&["frame guard"]) {
                "Winfall stopped: another app's window showed up in what was shared.".into()
            } else {
                "Winfall stopped before finishing. Try again, or try Preview to see its plan.".into()
            }
        }
        "unverified" => "Winfall could not confirm the task was done. Check the app.".into(),
        "instant" => {
            if has(&["target app"]) {
                "That is outside the app you shared, so it was not done.".into()
            } else if has(&["guide mode"]) {
                "Guide me only shows and explains.".into()
            } else if has(&["no app or folder"]) {
                "Winfall could not find that app. Open it yourself and share it.".into()
            } else {
                "That could not be done here. Try saying it in more words.".into()
            }
        }
        _ if m.contains("key") => "The model refused the request. Check your key in Settings.".into(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(text: &str, mode: TaskMode, share: Share, scripted: bool) -> TaskRequest {
        TaskRequest {
            id: 1,
            text: text.into(),
            mode,
            share,
            model_name: "Demo".into(),
            scripted,
            budget: Duration::from_secs(5),
        }
    }

    fn notepad() -> Share {
        Share::App {
            pid: 42,
            exe: "notepad.exe".into(),
            name: "Notepad".into(),
        }
    }

    #[test]
    fn modes_map_to_the_safe_session_modes() {
        assert_eq!(session_mode(TaskMode::Preview, false), Mode::DryRun);
        assert_eq!(session_mode(TaskMode::Guide, false), Mode::Guide);
        assert_eq!(session_mode(TaskMode::Do, false), Mode::Background);
        assert_eq!(session_mode(TaskMode::Do, true), Mode::DryRun, "Demo only previews");
        assert_ne!(session_mode(TaskMode::Do, false), Mode::Drive, "drive stays blocked");
    }

    #[test]
    fn requests_are_checked_before_anything_is_shared() {
        assert!(check_request(&req("  ", TaskMode::Preview, notepad(), false)).is_err());
        assert!(check_request(&req(&"x".repeat(4001), TaskMode::Preview, notepad(), false)).is_err());
        let e = check_request(&req("type hi", TaskMode::Do, Share::Screen, false)).unwrap_err();
        assert!(e.contains("share one app"), "{e}");
        assert!(check_request(&req("type hi", TaskMode::Do, notepad(), false)).is_ok());
        assert!(check_request(&req("type hi", TaskMode::Do, Share::Screen, true)).is_ok());
        assert!(check_request(&req("look", TaskMode::Preview, Share::Screen, false)).is_ok());
    }

    #[test]
    fn a_stop_by_the_assistant_says_why_in_plain_words() {
        let why = |code, msg| brain_error(code, msg).unwrap();
        assert!(why("stopped", "Task stopped: command failed or denied").contains("a step could not be done"));
        assert!(why("stopped", "Task stopped: Esc pressed twice").contains("Esc was pressed twice"));
        assert!(why("stopped", "Task stopped").starts_with("Winfall stopped before finishing"));
        assert!(
            why(
                "instant",
                "“Open Paint” did not run: this session only acts in its target app"
            )
            .contains("outside the app")
        );
        // The assistant's own text (which can quote the screen) is never shown.
        assert!(!why("stopped", "Task stopped: typed secret-123 failed").contains("secret-123"));
    }

    #[test]
    fn esc_twice_needs_two_of_the_persons_escapes_within_a_second() {
        let esc = |t, tag| UserEvent {
            kind: UserEventKind::KeyDown { escape: true },
            tag,
            t,
        };
        assert!(esc_twice(&[esc(1.0, 0), esc(1.5, 0)]));
        assert!(!esc_twice(&[esc(1.0, 0), esc(2.5, 0)]));
        let agent = freefall_client_core::safety::EVENT_TAG;
        assert!(!esc_twice(&[esc(1.0, agent), esc(1.2, agent)]));
        assert!(!esc_twice(&[esc(1.0, 0)]));
    }

    #[test]
    fn errors_are_plain_words() {
        assert!(plain_error("off_target_window").contains("outside the app"));
        assert!(plain_error("bad_command: guide mode never acts").contains("Guide me"));
        assert_eq!(plain_error("something internal"), "Not done.");
        assert!(brain_error("missing_key", "x").unwrap().contains("Settings"));
        assert_eq!(brain_error("bad_event", "internal"), None);
        let failed = |m: &str| brain_error("error", m).unwrap();
        assert!(failed("Model call failed (openai:x): 401 Unauthorized").contains("did not accept your key"));
        assert!(failed("Model call failed (openai:x): ConnectError: [Errno -3]").contains("could not be reached"));
        // A proxy or firewall that refuses the way out says 403 as well.
        assert!(
            failed("Model call failed (openai:x): ProxyError: 403 Forbidden (no rule allows this host)")
                .contains("could not be reached")
        );
        assert!(failed("Model call failed (openai:x): 429 quota").contains("out of credit"));
        assert!(failed("Model call failed (openai:x): 500 boom").contains("could not answer"));
        // The brain's own words (which may quote the screen) are not shown.
        assert!(!failed("Model call failed: read 'Bank PIN 1234'").contains("1234"));
    }
}
