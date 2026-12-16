//! The hooks a desktop app adds to a session (clients/windows-app): the owner
//! proof for a brain the app started, approvals asked in the app's own
//! dialog, the app's Stop, and push to talk that only transcribes. Fakes
//! only: nothing on this machine is captured or touched.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use freefall_client_core::fakes::{self, FakeHandles};
use freefall_client_core::media::{self, MediaKind};
use freefall_client_core::protocol::*;
use freefall_client_core::safety::ConfirmPolicy;
use freefall_client_core::session::OwnerProof;
use freefall_client_core::transport::{Incoming, MemTransport, Transport, mem_pair};
use freefall_client_core::{Client, ClientConfig};
use serde_json::{Value, json};

const T: Duration = Duration::from_millis(200);

struct Brain(MemTransport);

impl Brain {
    fn say(&mut self, kind: &str, data: Value) {
        let env = json!({"type": kind, "id": "evt_b", "session": "s_1", "ts": 1.0, "data": data});
        self.0.send_text(env.to_string()).unwrap();
    }
    fn next(&mut self) -> (String, Value) {
        match self.0.recv(T).unwrap().expect("client sent nothing") {
            Incoming::Text(t) => {
                let v: Value = serde_json::from_str(&t).unwrap();
                (v["type"].as_str().unwrap().to_string(), v["data"].clone())
            }
            Incoming::Binary(b) => {
                let (kind, _, seq, payload) = media::decode(&b).unwrap();
                (
                    "media".into(),
                    json!({"kind": kind as u8, "seq": seq, "len": payload.len()}),
                )
            }
            Incoming::Closed => panic!("closed"),
        }
    }
    fn expect(&mut self, kind: &str) -> Value {
        let (k, d) = self.next();
        assert_eq!(k, kind, "{d}");
        d
    }
    fn idle(&mut self) -> bool {
        self.0.recv(Duration::from_millis(20)).unwrap().is_none()
    }
}

fn proof() -> OwnerProof {
    OwnerProof {
        nonce: "a".repeat(32),
        app: "1".repeat(64),
        brain: "2".repeat(64),
    }
}

fn client(cfg: ClientConfig) -> (Client<MemTransport>, Brain, FakeHandles) {
    let (client_end, brain_end) = mem_pair();
    let (backends, handles) = fakes::backends(None);
    (Client::new(cfg, client_end, backends), Brain(brain_end), handles)
}

fn started(cfg: ClientConfig) -> (Client<MemTransport>, Brain, FakeHandles) {
    let (mut c, mut brain, h) = client(cfg);
    brain.say("session.created", json!({"session": "s_1", "brain": "freefall/0.2"}));
    c.start(Duration::from_secs(1)).unwrap();
    brain.expect("session.create");
    (c, brain, h)
}

#[test]
fn an_owned_session_sends_the_proof_and_checks_the_brains() {
    let mut cfg = ClientConfig::new("winfall/0.1");
    cfg.owner = Some(proof());
    let (mut c, mut brain, _) = client(cfg.clone());
    brain.say(
        "session.created",
        json!({"session": "s_1", "brain": "freefall/0.2", "owner_proof": "2".repeat(64)}),
    );
    c.start(Duration::from_secs(1)).unwrap();
    let create = brain.expect("session.create");
    assert_eq!(create["owner_nonce"], json!("a".repeat(32)));
    assert_eq!(create["owner_proof"], json!("1".repeat(64)));
    assert!(
        !create.to_string().contains(&"2".repeat(64)),
        "the brain's half never goes out"
    );
    assert_eq!(format!("{:?}", proof()), "OwnerProof([redacted])");

    // Another program on the port: no proof, or the wrong one. Nothing is shared.
    for bad in [json!(null), json!("3".repeat(64)), json!("2".repeat(63))] {
        let (mut c, mut brain, h) = client(cfg.clone());
        brain.say(
            "session.created",
            json!({"session": "s_1", "brain": "x", "owner_proof": bad}),
        );
        let err = c.start(Duration::from_secs(1)).unwrap_err();
        assert!(err.contains("did not prove"), "{err}");
        assert!(c.session.is_none());
        assert_eq!(*h.grabs.borrow(), 0);
    }

    // A message before the proof is refused, not handled.
    let (mut c, mut brain, h) = client(cfg);
    brain.say(
        "computer.commands",
        json!({"cmds": [{"cmd_id": "c1", "line": "click 1 1"}]}),
    );
    let err = c.start(Duration::from_secs(1)).unwrap_err();
    assert!(err.contains("before proving"), "{err}");
    assert!(h.posted.borrow().is_empty());
}

fn confirm(brain: &mut Brain, c: &mut Client<MemTransport>, id: &str) -> Value {
    brain.say(
        "confirm.request",
        json!({"confirm_id": id, "summary": "Send the email to Sam", "countdown_s": 30.0}),
    );
    c.pump(T).unwrap();
    brain.expect("confirm.reply")
}

#[test]
fn ask_shows_the_exact_action_and_only_an_explicit_allow_approves() {
    let mut cfg = ClientConfig::new("winfall/0.1");
    cfg.confirm = ConfirmPolicy::Ask;
    let (mut c, mut brain, _) = started(cfg.clone());
    // No dialog wired: deny.
    assert_eq!(confirm(&mut brain, &mut c, "k0")["approved"], json!(false));

    let seen = Rc::new(RefCell::new(Vec::new()));
    let answers = Rc::new(RefCell::new(vec![true, false]));
    let (s, a) = (seen.clone(), answers.clone());
    c.set_confirm_asker(Box::new(move |r| {
        s.borrow_mut().push(r.summary.clone());
        a.borrow_mut().remove(0)
    }));
    assert_eq!(
        confirm(&mut brain, &mut c, "k1"),
        json!({"confirm_id": "k1", "approved": true})
    );
    assert_eq!(confirm(&mut brain, &mut c, "k2")["approved"], json!(false));
    assert_eq!(*seen.borrow(), ["Send the email to Sam", "Send the email to Sam"]);
}

#[test]
fn a_stop_while_the_dialog_is_open_denies_and_stops() {
    let mut cfg = ClientConfig::new("winfall/0.1");
    cfg.confirm = ConfirmPolicy::Ask;
    let (mut c, mut brain, _) = started(cfg);
    let stop = Arc::new(AtomicBool::new(false));
    c.set_stop_signal(stop.clone());
    let s = stop.clone();
    // The person presses Stop while deciding, then (too late) Allow.
    c.set_confirm_asker(Box::new(move |_| {
        s.store(true, Ordering::SeqCst);
        true
    }));
    brain.say(
        "confirm.request",
        json!({"confirm_id": "k1", "summary": "Delete it", "countdown_s": 30.0}),
    );
    c.pump(T).unwrap();
    assert_eq!(brain.expect("computer.input.nack")["scope"], json!("escape"));
    assert_eq!(
        brain.expect("confirm.reply"),
        json!({"confirm_id": "k1", "approved": false})
    );
    assert!(c.stopped());

    // Already stopped: the dialog is never even asked.
    let asked = Rc::new(RefCell::new(0));
    let n = asked.clone();
    c.set_confirm_asker(Box::new(move |_| {
        *n.borrow_mut() += 1;
        true
    }));
    assert_eq!(confirm(&mut brain, &mut c, "k2")["approved"], json!(false));
    assert_eq!(*asked.borrow(), 0);
}

#[test]
fn the_apps_stop_acts_like_esc_twice_and_lets_go_of_everything() {
    let mut cfg = ClientConfig::new("winfall/0.1");
    cfg.mode = Mode::Drive;
    cfg.drive_consent = true;
    let (mut c, mut brain, h) = started(cfg);
    assert!(c.capture_once().unwrap());
    while !brain.idle() {}
    let stop = Arc::new(AtomicBool::new(false));
    c.set_stop_signal(stop.clone());
    let cmd = |id: &str, line: &str| json!({"cmd_id": id, "line": line, "frame_seq": 1, "mode": "drive"});
    brain.say(
        "computer.commands",
        json!({"cmds": [cmd("c1", "hold shift"), cmd("c2", "hold mouse"), cmd("c3", "wait 5000"), cmd("c4", "press a")]}),
    );
    c.pump(T).unwrap();
    brain.expect("computer.command.results");
    assert_eq!(h.held.borrow().names(), ["shift", "mouse_left"]);

    stop.store(true, Ordering::SeqCst);
    // The app's loop polls like the runner's: between brain messages.
    assert_eq!(c.poll_user().unwrap(), freefall_client_core::safety::Decision::KillAll);
    assert_eq!(
        brain.expect("computer.input.nack"),
        json!({"scope": "escape", "cmd_ids": ["c3", "c4"], "released": ["shift", "mouse_left"]})
    );
    let refused = brain.expect("computer.command.results")["results"].clone();
    assert_eq!(refused.as_array().unwrap().len(), 2);
    assert!(c.stopped());
    assert!(h.held.borrow().is_empty());
    let posted: Vec<String> = h.posted.borrow().iter().map(|(_, e)| e.to_string()).collect();
    assert!(!posted.iter().any(|e| e.contains("key_down a")), "{posted:?}");

    // Stopping again sends nothing more; later commands never run.
    c.stop_now().unwrap();
    brain.say("computer.commands", json!({"cmds": [cmd("c5", "press b")]}));
    c.pump(T).unwrap();
    let r = brain.expect("computer.command.results")["results"][0].clone();
    assert_eq!(r["ok"], json!(false));
    assert!(brain.idle());
}

#[test]
fn push_to_talk_sends_whole_samples_and_can_ask_for_the_text_only() {
    let (mut c, mut brain, _) = started(ClientConfig::new("winfall/0.1"));
    assert!(c.send_audio(&[]).is_err());
    assert!(c.send_audio(&[1, 2, 3]).is_err(), "half a sample");
    c.send_audio(&[0; 480]).unwrap();
    c.send_audio(&[0; 480]).unwrap();
    let first = brain.expect("media");
    assert_eq!(first["kind"], json!(MediaKind::AudioIn as u8));
    assert_eq!((first["seq"].clone(), first["len"].clone()), (json!(1), json!(480)));
    assert_eq!(brain.expect("media")["seq"], json!(2));
    c.end_audio(true).unwrap();
    assert_eq!(brain.expect("input.audio.end"), json!({"hold": true}));
    c.end_audio(false).unwrap();
    assert_eq!(brain.expect("input.audio.end"), json!({}));
}
