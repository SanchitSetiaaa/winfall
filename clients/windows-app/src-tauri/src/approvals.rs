//! Approvals: the brain's `confirm.request`, asked in Winfall's own
//! always-on-top dialog with Allow once and Deny. Deny is the default:
//! a timeout, closing the dialog, Stop, Esc twice or a lost connection
//! all deny. There is no "always allow".
//!
//! Neither the agent nor keys typed earlier can answer it:
//! - the session is blocked inside `ask` while the dialog is open, so the
//!   agent posts nothing at all until it is answered;
//! - Allow counts only after the dialog was shown and focused and then
//!   `ARM` passed (keys typed before it appeared are ignored, and the
//!   dialog itself ignores a key whose press it did not see);
//! - on Windows, Allow also needs a real press by the person after arming:
//!   the low-level hooks count only input without the agent's tag.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::events::{Sink, UiEvent};

/// How long the dialog ignores Allow after it is shown and focused.
pub const ARM: Duration = Duration::from_millis(700);
/// The longest the dialog waits, whatever the brain asks for.
pub const MAX_WAIT: Duration = Duration::from_secs(120);
const MIN_WAIT: Duration = Duration::from_secs(5);

/// Counts the person's own key and button presses (never the agent's
/// tagged input). None where it cannot be told (fakes, other OSes).
pub type InputEvidence = Arc<dyn Fn() -> Option<u64> + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denied {
    Timeout,
    Closed,
    Stopped,
}

struct Pending {
    id: u64,
    shown: Option<Instant>,
    /// The person's input count when the dialog armed.
    baseline: Option<u64>,
    answer: Option<bool>,
    closed: bool,
}

pub struct Broker {
    state: Mutex<Option<Pending>>,
    wake: Condvar,
    next: AtomicU64,
    sink: Arc<dyn Sink>,
    evidence: InputEvidence,
    arm: Duration,
}

impl Broker {
    pub fn new(sink: Arc<dyn Sink>, evidence: InputEvidence) -> Self {
        Broker {
            state: Mutex::new(None),
            wake: Condvar::new(),
            next: AtomicU64::new(1),
            sink,
            evidence,
            arm: ARM,
        }
    }

    #[cfg(test)]
    fn with_arm(mut self, arm: Duration) -> Self {
        self.arm = arm;
        self
    }

    /// Ask and wait. True only for an explicit, armed Allow by the person.
    /// `tick` runs about every 50 ms while waiting (the worker drains the
    /// input hooks there); true from it, or `stop`, denies at once.
    pub fn ask(&self, summary: &str, countdown_s: f64, stop: &AtomicBool, tick: &mut dyn FnMut() -> bool) -> bool {
        self.decide(summary, countdown_s, stop, tick).is_ok()
    }

    pub fn decide(
        &self,
        summary: &str,
        countdown_s: f64,
        stop: &AtomicBool,
        tick: &mut dyn FnMut() -> bool,
    ) -> Result<(), Denied> {
        let wait = if countdown_s.is_finite() && countdown_s > 0.0 {
            Duration::from_secs_f64(countdown_s).clamp(MIN_WAIT, MAX_WAIT)
        } else {
            MAX_WAIT
        };
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        *self.lock() = Some(Pending {
            id,
            shown: None,
            baseline: None,
            answer: None,
            closed: false,
        });
        self.sink.emit(UiEvent::Approval {
            id,
            summary: summary.chars().take(500).collect(),
            seconds: wait.as_secs(),
        });
        let deadline = Instant::now() + wait;
        let outcome = loop {
            if stop.load(Ordering::SeqCst) || tick() {
                break Err(Denied::Stopped);
            }
            let mut g = self.lock();
            match g.as_ref() {
                Some(p) if p.id == id => {
                    if let Some(a) = p.answer {
                        break if a { Ok(()) } else { Err(Denied::Closed) };
                    }
                    if p.closed {
                        break Err(Denied::Closed);
                    }
                }
                _ => break Err(Denied::Closed),
            }
            let now = Instant::now();
            if now >= deadline {
                break Err(Denied::Timeout);
            }
            let step = (deadline - now).min(Duration::from_millis(50));
            g = self
                .wake
                .wait_timeout(g, step)
                .map(|(g, _)| g)
                .unwrap_or_else(|e| e.into_inner().0);
            drop(g);
        };
        *self.lock() = None;
        self.sink.emit(UiEvent::ApprovalClosed {
            id,
            approved: outcome.is_ok(),
        });
        outcome
    }

    /// The dialog is on screen and focused: start arming.
    pub fn shown(&self, id: u64) {
        let mut g = self.lock();
        if let Some(p) = g.as_mut().filter(|p| p.id == id && p.shown.is_none()) {
            p.shown = Some(Instant::now());
            p.baseline = None;
        }
    }

    /// The person's answer. Deny always counts. Allow counts only when the
    /// dialog has armed and, where it can be told, the person pressed a key
    /// or button since then. An early or unproven Allow is refused and the
    /// dialog stays open.
    pub fn answer(&self, id: u64, allow: bool) -> Result<(), &'static str> {
        let mut g = self.lock();
        let p = g.as_mut().filter(|p| p.id == id).ok_or("no such request")?;
        if !allow {
            p.answer = Some(false);
            self.wake.notify_all();
            return Ok(());
        }
        let shown = p.shown.ok_or("not shown yet")?;
        if shown.elapsed() < self.arm {
            return Err("too early");
        }
        let now = (self.evidence)();
        match (p.baseline, now) {
            // Never armed: start counting now; this Allow cannot count.
            (None, Some(n)) => {
                p.baseline = Some(n);
                return Err("no press by the person");
            }
            (Some(base), Some(n)) if n <= base => return Err("no press by the person"),
            _ => {}
        }
        p.answer = Some(true);
        self.wake.notify_all();
        Ok(())
    }

    /// Call once the arm time has passed (the dialog does, when it enables
    /// Allow): records the person's input count to compare against.
    pub fn armed(&self, id: u64) {
        let mut g = self.lock();
        if let Some(p) = g.as_mut().filter(|p| p.id == id)
            && p.shown.is_some_and(|s| s.elapsed() >= self.arm)
            && p.baseline.is_none()
        {
            p.baseline = (self.evidence)();
        }
    }

    /// The dialog was closed without an answer: deny.
    pub fn closed(&self, id: u64) {
        let mut g = self.lock();
        if let Some(p) = g.as_mut().filter(|p| p.id == id) {
            p.closed = true;
            self.wake.notify_all();
        }
    }

    /// Stop, a lost connection or quitting: deny whatever is open.
    pub fn cancel_all(&self) {
        let mut g = self.lock();
        if let Some(p) = g.as_mut() {
            p.closed = true;
            self.wake.notify_all();
        }
    }

    pub fn pending(&self) -> Option<u64> {
        self.lock().as_ref().map(|p| p.id)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Pending>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A broker shared with the UI commands.
pub type SharedBroker = Arc<Broker>;

pub fn no_evidence() -> InputEvidence {
    Arc::new(|| None)
}

/// Stop flag shared by the Stop button, the tray and the bar.
pub type StopFlag = Arc<AtomicBool>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::Recorder;
    use std::sync::atomic::AtomicU64 as Counter;

    fn broker(arm_ms: u64, evidence: InputEvidence) -> (Arc<Broker>, Arc<Recorder>) {
        let rec = Arc::new(Recorder::default());
        let b = Arc::new(Broker::new(rec.clone(), evidence).with_arm(Duration::from_millis(arm_ms)));
        (b, rec)
    }

    /// Run `ask` on a thread; `ui` plays the dialog once the request is open.
    fn ask_with(b: &Arc<Broker>, seconds: f64, ui: impl FnOnce(&Broker, u64) + Send + 'static) -> Result<(), Denied> {
        let stop = Arc::new(AtomicBool::new(false));
        let b2 = b.clone();
        let h = std::thread::spawn(move || {
            let id = loop {
                if let Some(id) = b2.pending() {
                    break id;
                }
                std::thread::sleep(Duration::from_millis(5));
            };
            ui(&b2, id);
        });
        let r = b.decide("Send the email to Sam", seconds, &stop, &mut || false);
        h.join().unwrap();
        r
    }

    #[test]
    fn an_armed_allow_approves_and_the_ui_hears_open_and_close() {
        let (b, rec) = broker(50, no_evidence());
        let r = ask_with(&b, 30.0, |b, id| {
            b.shown(id);
            std::thread::sleep(Duration::from_millis(80));
            b.armed(id);
            b.answer(id, true).unwrap();
        });
        assert_eq!(r, Ok(()));
        let ev = rec.take();
        assert!(matches!(&ev[0], UiEvent::Approval { summary, seconds: 30, .. } if summary == "Send the email to Sam"));
        assert!(matches!(
            ev.last(),
            Some(UiEvent::ApprovalClosed { approved: true, .. })
        ));
        assert_eq!(b.pending(), None);
    }

    #[test]
    fn deny_closing_and_wrong_ids_never_approve() {
        let (b, _) = broker(10, no_evidence());
        assert_eq!(
            ask_with(&b, 30.0, |b, id| b.answer(id, false).unwrap()),
            Err(Denied::Closed)
        );
        assert_eq!(ask_with(&b, 30.0, |b, id| b.closed(id)), Err(Denied::Closed));
        let r = ask_with(&b, 30.0, |b, id| {
            b.shown(id);
            std::thread::sleep(Duration::from_millis(30));
            assert_eq!(b.answer(id + 1, true), Err("no such request"));
            b.cancel_all();
        });
        assert_eq!(r, Err(Denied::Closed));
    }

    #[test]
    fn allow_before_the_dialog_armed_is_ignored_typed_ahead_keys_cannot_answer() {
        let (b, _) = broker(300, no_evidence());
        let r = ask_with(&b, 30.0, |b, id| {
            // Enter pressed while the dialog was appearing.
            assert_eq!(b.answer(id, true), Err("not shown yet"));
            b.shown(id);
            assert_eq!(b.answer(id, true), Err("too early"));
            b.answer(id, false).unwrap();
        });
        assert_eq!(r, Err(Denied::Closed));
    }

    #[test]
    fn allow_needs_a_real_press_by_the_person_after_arming() {
        let presses = Arc::new(Counter::new(10));
        let p = presses.clone();
        let (b, _) = broker(20, Arc::new(move || Some(p.load(Ordering::SeqCst))));
        let pr = presses.clone();
        let r = ask_with(&b, 30.0, move |b, id| {
            b.shown(id);
            std::thread::sleep(Duration::from_millis(40));
            b.armed(id);
            // The agent's own tagged input never counts, so nothing moved.
            assert_eq!(b.answer(id, true), Err("no press by the person"));
            pr.fetch_add(1, Ordering::SeqCst); // the person clicks Allow
            b.answer(id, true).unwrap();
        });
        assert_eq!(r, Ok(()));
    }

    #[test]
    fn a_timeout_denies() {
        let (b, rec) = broker(10, no_evidence());
        let stop = AtomicBool::new(false);
        // The brain's countdown is clamped to at least MIN_WAIT; use the
        // clamp's floor directly by asking with 0.001 s and a short-circuit.
        let start = Instant::now();
        let mut n = 0;
        let r = b.decide("x", 0.001, &stop, &mut || {
            n += 1;
            false
        });
        assert_eq!(r, Err(Denied::Timeout));
        assert!(start.elapsed() >= MIN_WAIT && start.elapsed() < MIN_WAIT + Duration::from_secs(2));
        assert!(n > 10, "tick runs while waiting");
        assert!(matches!(
            rec.take().last(),
            Some(UiEvent::ApprovalClosed { approved: false, .. })
        ));
    }

    #[test]
    fn stop_or_esc_twice_while_waiting_denies_at_once() {
        let (b, _) = broker(10, no_evidence());
        let stop = AtomicBool::new(true);
        let t = Instant::now();
        assert_eq!(b.decide("x", 30.0, &stop, &mut || false), Err(Denied::Stopped));
        let stop = AtomicBool::new(false);
        assert_eq!(b.decide("x", 30.0, &stop, &mut || true), Err(Denied::Stopped));
        assert!(t.elapsed() < Duration::from_secs(1));
    }
}
