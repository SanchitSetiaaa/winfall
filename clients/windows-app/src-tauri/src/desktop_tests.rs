//! The app core on a real Windows desktop: the real app list, screen
//! capture, UI Automation, input hooks and the approval evidence, against
//! the Freefall fixture app only (a small window with two fields and a
//! button, which prints a line when its button is pressed). Nothing else on
//! the desktop is shared or touched.
//!
//! Run only when WINFALL_DESKTOP_E2E=1 and WINFALL_FIXTURE names the fixture
//! (cargo build -p freefall-windows --bin freefall-fixture), as the Windows
//! CI job does, one test per process (the Windows backends start once per
//! process).

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, MOUSEEVENTF_MOVE,
    MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_F24, VK_LBUTTON, VK_LWIN, VK_MBUTTON, VK_MENU,
    VK_RBUTTON, VK_RWIN, VK_SHIFT,
};

use crate::events::{StepStatus, UiEvent};
use crate::history::Outcome;
use crate::live_tests::{Live, closed, live_on, script};
use crate::settings::TaskMode;
use crate::worker::Share;

struct Fixture {
    child: Child,
    pid: u32,
    lines: Receiver<String>,
}

impl Fixture {
    fn pressed(&self) -> Vec<String> {
        self.lines.try_iter().filter(|l| l.starts_with("pressed")).collect()
    }
    fn share(&self) -> Share {
        Share::App {
            pid: self.pid,
            exe: "freefall-fixture.exe".into(),
            name: "Fixture".into(),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The fixture, shown and ready; None (test skipped) unless asked for.
fn fixture() -> Option<Fixture> {
    if std::env::var("WINFALL_DESKTOP_E2E").as_deref() != Ok("1") {
        eprintln!("skipped: set WINFALL_DESKTOP_E2E=1 and WINFALL_FIXTURE to run on this desktop");
        return None;
    }
    let path = std::env::var("WINFALL_FIXTURE").expect("WINFALL_FIXTURE names freefall-fixture.exe");
    let mut child = Command::new(path)
        .stdout(Stdio::piped())
        .spawn()
        .expect("start the fixture");
    let out = child.stdout.take().unwrap();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let ready = rx
        .recv_timeout(Duration::from_secs(15))
        .expect("the fixture is not ready");
    let pid = ready
        .strip_prefix("ready pid=")
        .and_then(|p| p.trim().parse().ok())
        .expect("ready pid=N");
    Some(Fixture { child, pid, lines: rx })
}

fn real(name: &str, env: &[(&str, &str)], brain: Option<(&str, &str)>) -> Option<Live> {
    live_on(
        name,
        env,
        brain,
        None,
        Arc::from(crate::platform::current()),
        crate::platform::evidence(),
    )
}

fn send(inputs: &[INPUT]) {
    // SAFETY: plain array of fully initialised INPUT structures.
    let n = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    assert_eq!(n as usize, inputs.len(), "SendInput");
}

/// What a person's hand does: a small mouse move with no agent tag.
fn person_moves_the_mouse() {
    let mv = |dx| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy: 0,
                dwFlags: MOUSEEVENTF_MOVE,
                ..Default::default()
            },
        },
    };
    send(&[mv(3), mv(-3)]);
}

fn person_presses(vk: VIRTUAL_KEY) {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    send(&[key(Default::default()), key(KEYEVENTF_KEYUP)]);
}

fn nothing_held() -> Vec<&'static str> {
    [
        (VK_SHIFT, "Shift"),
        (VK_CONTROL, "Ctrl"),
        (VK_MENU, "Alt"),
        (VK_LWIN, "Win"),
        (VK_RWIN, "Win (right)"),
        (VK_LBUTTON, "left button"),
        (VK_RBUTTON, "right button"),
        (VK_MBUTTON, "middle button"),
    ]
    .into_iter()
    // SAFETY: a plain query of the key's state.
    .filter(|(vk, _)| unsafe { GetAsyncKeyState(vk.0 as i32) } as u16 & 0x8000 != 0)
    .map(|(_, name)| name)
    .collect()
}

#[test]
fn the_app_list_shows_the_fixture_and_never_winfall_itself() {
    let Some(fx) = fixture() else { return };
    let deadline = Instant::now() + Duration::from_secs(10);
    let apps = loop {
        let apps = crate::apps::list(std::process::id(), None);
        if apps.iter().any(|a| a.pid == fx.pid) || Instant::now() > deadline {
            break apps;
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    let mine = apps.iter().find(|a| a.pid == fx.pid).expect("the fixture is listed");
    assert!(mine.blocked.is_none(), "{mine:?}");
    assert!(mine.exe.eq_ignore_ascii_case("freefall-fixture.exe"), "{mine:?}");
    assert!(apps.iter().all(|a| a.pid != std::process::id()));
    assert!(apps.iter().filter(|a| a.recommended).count() <= 1);
}

#[test]
fn a_demo_preview_on_the_real_desktop_plans_and_touches_nothing() {
    let Some(fx) = fixture() else { return };
    let Some(mut l) = real("desktop-demo", &[], None) else {
        return;
    };
    l.ready();
    let id = l
        .core
        // Not "Type hello": the assistant answers that with its instant
        // shortcut (one step), without the Demo's script.
        .start_task("Write a short thank-you note".into(), TaskMode::Preview, fx.share())
        .unwrap();
    let (outcome, summary) = l.finished(id, Duration::from_secs(60));
    assert_eq!(outcome, Outcome::Done, "{summary} {:#?}", l.seen);
    let steps = l.steps(id);
    assert!(steps.len() >= 2, "{steps:?}");
    assert!(steps.iter().all(|(_, s)| *s == StepStatus::Planned), "{steps:?}");
    assert!(fx.pressed().is_empty());
}

/// A scripted model asks to type into the fixture in Do mode; the safety
/// gate asks first. Returns the run and whether Allow was refused before the
/// person moved.
fn ask_on_the_desktop(name: &str, fx: &Fixture, answer: impl FnOnce(&Live, u64)) -> (Live, u64) {
    let file = script(name, "type \"Pay the invoice now\"\n---\ndone \"finished\"\n");
    let mut l = real(
        name,
        &[("FREEFALL_FAKE_SCRIPT_FILE", file.as_str())],
        Some(("fake:pay", "local")),
    )
    .unwrap();
    l.ready();
    let id = l
        .core
        .start_task("Pay the invoice".into(), TaskMode::Do, fx.share())
        .unwrap();
    let q = l.until("approval", Duration::from_secs(60), |e| {
        matches!(e, UiEvent::Approval { .. })
    });
    let UiEvent::Approval { id: qid, summary, .. } = q else {
        unreachable!()
    };
    assert!(summary.contains("Pay the invoice now"), "{summary}");
    answer(&l, qid);
    (l, id)
}

#[test]
fn on_the_real_desktop_allow_needs_the_persons_own_input_after_the_pause() {
    let Some(fx) = fixture() else { return };
    let (mut l, id) = ask_on_the_desktop("desktop-allow", &fx, |l, qid| {
        let b = l.core.broker.clone();
        b.shown(qid);
        // A key pressed before the pause never counts.
        person_presses(VK_F24);
        assert!(b.answer(qid, true).is_err(), "before the pause");
        std::thread::sleep(crate::approvals::ARM + Duration::from_millis(100));
        b.armed(qid);
        // No input since the dialog was armed: Allow is refused.
        assert!(b.answer(qid, true).is_err(), "no input of the person's own");
        // A mouse that only moves is not an answer either.
        person_moves_the_mouse();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(b.answer(qid, true), Err("no press by the person"));
        // A key press of the person's own (F24: no app uses it) is.
        person_presses(VK_F24);
        std::thread::sleep(Duration::from_millis(300));
        b.answer(qid, true).expect("Allow after the person's own press");
    });
    let (_, summary) = l.finished(id, Duration::from_secs(60));
    assert_eq!(closed(&l.seen), Some(true), "{summary}");
    assert!(fx.pressed().is_empty(), "nothing pressed the fixture's button");
}

#[test]
fn on_the_real_desktop_deny_and_esc_twice_never_run_the_step() {
    let Some(fx) = fixture() else { return };
    let (mut l, id) = ask_on_the_desktop("desktop-deny", &fx, |l, qid| {
        let b = l.core.broker.clone();
        b.shown(qid);
        std::thread::sleep(crate::approvals::ARM + Duration::from_millis(100));
        b.armed(qid);
        b.answer(qid, false).unwrap();
    });
    let (_, summary) = l.finished(id, Duration::from_secs(60));
    assert_eq!(closed(&l.seen), Some(false), "{summary}");
    let typed = |l: &Live, id| {
        l.steps(id)
            .iter()
            .any(|(t, s)| t.starts_with("Typed") && *s == StepStatus::Done)
    };
    assert!(!typed(&l, id));
    drop(l);

    // Esc twice from the person while Winfall waits: the task stops.
    let (mut l, id) = ask_on_the_desktop("desktop-esc", &fx, |_, _| {
        std::thread::sleep(Duration::from_millis(300));
        person_presses(VK_ESCAPE);
        std::thread::sleep(Duration::from_millis(150));
        person_presses(VK_ESCAPE);
    });
    let (outcome, summary) = l.finished(id, Duration::from_secs(10));
    assert_eq!(outcome, Outcome::Stopped, "{summary}");
    assert_eq!(closed(&l.seen), Some(false));
    assert!(!typed(&l, id));
    assert!(nothing_held().is_empty(), "held: {:?}", nothing_held());
    assert!(fx.pressed().is_empty());
}

#[test]
fn stop_on_the_real_desktop_ends_the_task_at_once_and_lets_go_of_everything() {
    let Some(fx) = fixture() else { return };
    let (mut l, id) = ask_on_the_desktop("desktop-stop", &fx, |l, _| {
        l.core.stop_task();
    });
    let started = Instant::now();
    let (outcome, summary) = l.finished(id, Duration::from_secs(5));
    assert_eq!(outcome, Outcome::Stopped, "{summary}");
    assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    assert!(nothing_held().is_empty(), "held: {:?}", nothing_held());
    assert!(fx.pressed().is_empty());
}

#[test]
fn a_key_is_kept_in_credential_manager_only_and_forgotten_on_request() {
    use crate::secrets::{CredentialManager, KeyStore};
    if std::env::var("WINFALL_DESKTOP_E2E").as_deref() != Ok("1") {
        eprintln!("skipped: set WINFALL_DESKTOP_E2E=1 to use this PC's Credential Manager");
        return;
    }
    let (store, name) = (CredentialManager, "DEEPSEEK_API_KEY");
    // Never touch a key someone saved: only an empty slot is used.
    if store.get(name).unwrap().is_some() {
        eprintln!("skipped: a {name} is already saved on this PC");
        return;
    }
    let listed = || {
        let out = Command::new("cmdkey").arg("/list").output().expect("cmdkey");
        String::from_utf8_lossy(&out.stdout).contains(&format!("Winfall/{name}"))
    };
    let dummy = "sk-winfall-test-0000000000";
    store.set(name, dummy).unwrap();
    assert_eq!(store.get(name).unwrap().as_deref(), Some(dummy));
    assert!(store.has(name));
    assert!(listed(), "saved in Windows Credential Manager as Winfall/{name}");
    // Names the app does not offer are refused, saved or read.
    assert!(store.set("PATH", dummy).is_err());
    assert!(store.get("PATH").is_err());
    store.delete(name).unwrap();
    assert_eq!(store.get(name).unwrap(), None);
    assert!(!listed());
    // Forgetting what is not there is fine (the uninstaller does that).
    store.delete(name).unwrap();
}

#[test]
fn a_do_it_click_reaches_the_shared_app_under_another_window() {
    use freefall_client_core::lines::Button;
    use freefall_client_core::plan::PlannedEvent;
    use freefall_client_core::protocol::Mode;
    let Some(shared) = fixture() else { return };
    // A second copy opens at the same place, on top: what Winfall's own
    // window does to the shared app after Start.
    let cover = fixture().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let mut p = crate::platform::current()
        .prepare(&shared.share(), Mode::Background)
        .unwrap();
    let target = p.binding.unwrap();
    // The shared copy's button (its window is at 120,120 with a 1 px border).
    let (x, y) = (291.0, 248.0);
    let click = [
        PlannedEvent::MouseMove { x, y },
        PlannedEvent::MouseDown { button: Button::Left },
        PlannedEvent::MouseUp { button: Button::Left },
    ];
    p.backends
        .input
        .post(&click, Mode::Background, Some(target))
        .expect("a click on the shared app, even under another window");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut pressed = Vec::new();
    while pressed.is_empty() && Instant::now() < deadline {
        pressed = shared.pressed();
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!pressed.is_empty(), "the shared copy's button was pressed");
    assert!(cover.pressed().is_empty(), "the window on top was never touched");
    // A point outside every window of the shared app is still refused.
    let outside = [
        PlannedEvent::MouseMove { x: 5.0, y: 5.0 },
        PlannedEvent::MouseDown { button: Button::Left },
        PlannedEvent::MouseUp { button: Button::Left },
    ];
    assert_eq!(
        p.backends.input.post(&outside, Mode::Background, Some(target)),
        Err("off_target_window".to_string())
    );
}
