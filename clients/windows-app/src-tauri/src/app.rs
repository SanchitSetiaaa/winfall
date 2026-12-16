//! The app's core, without any window: settings, keys, History, the brain
//! it owns (started, watched, restarted after a crash, stopped on quit) and
//! the one task that may run at a time. The Tauri layer (`lib.rs`) only
//! forwards commands here and events out, so all of this is tested
//! headless, against the real brain.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::approvals::{Broker, InputEvidence};
use crate::brain_host::{self, Brain, BrainSpec, Restarts};
use crate::events::{AssistantStatus, Sink, UiEvent};
use crate::history::{Entry, History, Outcome};
use crate::providers::{self, Provider};
use crate::secrets::{self, KeyStore};
use crate::settings::{Settings, SettingsFile, TaskMode, Voice};
use crate::worker::{self, Connection, Platform, Share, TaskRequest};

/// The longest a task may run.
pub const TASK_BUDGET: Duration = Duration::from_secs(15 * 60);
/// Speech to text for push to talk (needs the OpenAI key).
pub const STT: &str = "openai:gpt-4o-mini-transcribe";
const STT_KEY: &str = "OPENAI_API_KEY";

pub struct Options {
    /// The app's own folder (settings.json, history.json).
    pub dir: PathBuf,
    /// Installed resources (the bundled brain, keycheck.py).
    pub resource_dir: Option<PathBuf>,
    pub keys: Arc<dyn KeyStore>,
    pub platform: Arc<dyn Platform>,
    pub sink: Arc<dyn Sink>,
    pub evidence: InputEvidence,
    /// Turns starting with Windows on or off.
    pub autostart: Box<dyn Fn(bool) -> Result<(), String> + Send + Sync>,
    /// Override the interpreter (tests).
    pub python: Option<(PathBuf, bool)>,
    /// Override speech to text (tests: `fake:...`).
    pub stt: Option<String>,
    /// Tests only: (model spec, safety checker) in place of the chosen
    /// model's, keeping its other rules (no Demo preview-only rule).
    pub brain_override: Option<(String, String)>,
    pub start_wait: Duration,
}

struct Status {
    status: AssistantStatus,
    message: Option<String>,
}

struct Running {
    id: u64,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

enum Msg {
    Reconfigure,
    Restart,
    Quit,
}

pub struct Core {
    settings_file: SettingsFile,
    settings: Mutex<Settings>,
    history: History,
    keys: Arc<dyn KeyStore>,
    resource_dir: Option<PathBuf>,
    platform: Arc<dyn Platform>,
    pub sink: Arc<dyn Sink>,
    pub broker: Arc<Broker>,
    autostart: Box<dyn Fn(bool) -> Result<(), String> + Send + Sync>,
    python: Option<(PathBuf, bool)>,
    stt: Option<String>,
    brain_override: Option<(String, String)>,
    start_wait: Duration,
    brain: Mutex<Option<Brain>>,
    status: Mutex<Status>,
    ready: Condvar,
    task: Mutex<Option<Running>>,
    next_task: AtomicU64,
    voice_busy: AtomicBool,
    supervisor: Mutex<Option<(Sender<Msg>, JoinHandle<()>)>>,
    quitting: AtomicBool,
}

/// What the UI shows on open and after each change.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StateView {
    pub version: &'static str,
    pub settings: Settings,
    pub providers: Vec<ProviderView>,
    pub assistant: AssistantStatus,
    pub assistant_message: Option<String>,
    pub task: Option<u64>,
    /// False in a developer build off Windows: nothing real is shared.
    pub real_screen: bool,
    pub voice_ready: bool,
    pub voice_note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderView {
    #[serde(flatten)]
    pub provider: Provider,
    pub key_saved: bool,
    /// Who receives the screen and the request; None: nothing leaves this PC.
    pub recipient: Option<String>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Core {
    pub fn new(o: Options) -> Arc<Core> {
        let settings_file = SettingsFile::new(&o.dir);
        let settings = settings_file.load();
        let broker = Arc::new(Broker::new(o.sink.clone(), o.evidence));
        Arc::new(Core {
            settings_file,
            settings: Mutex::new(settings),
            history: History::new(&o.dir),
            keys: o.keys,
            resource_dir: o.resource_dir,
            platform: o.platform,
            sink: o.sink,
            broker,
            autostart: o.autostart,
            python: o.python,
            stt: o.stt,
            brain_override: o.brain_override,
            start_wait: o.start_wait,
            brain: Mutex::new(None),
            status: Mutex::new(Status {
                status: AssistantStatus::Starting,
                message: None,
            }),
            ready: Condvar::new(),
            task: Mutex::new(None),
            next_task: AtomicU64::new(1),
            voice_busy: AtomicBool::new(false),
            supervisor: Mutex::new(None),
            quitting: AtomicBool::new(false),
        })
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    fn provider(&self) -> &'static Provider {
        providers::by_id(&lock(&self.settings).provider).unwrap_or_else(providers::demo)
    }

    pub fn state(&self) -> StateView {
        let settings = self.settings();
        let st = lock(&self.status);
        let (voice_ready, voice_note) = self.voice_status(&settings);
        StateView {
            version: env!("CARGO_PKG_VERSION"),
            providers: providers::PROVIDERS
                .iter()
                .map(|p| ProviderView {
                    provider: *p,
                    key_saved: p.key_env.is_some_and(|k| self.keys.has(k)),
                    recipient: providers::recipient(
                        p,
                        if p.id == settings.provider && !settings.model.is_empty() {
                            &settings.model
                        } else {
                            p.default_model
                        },
                    ),
                })
                .collect(),
            settings,
            assistant: st.status,
            assistant_message: st.message.clone(),
            task: lock(&self.task).as_ref().map(|r| r.id),
            real_screen: crate::platform::REAL,
            voice_ready,
            voice_note,
        }
    }

    fn voice_status(&self, s: &Settings) -> (bool, Option<String>) {
        if s.voice == Voice::Off {
            return (false, None);
        }
        if !crate::platform::REAL && self.stt.is_none() {
            return (false, Some("Push to talk works on Windows only.".into()));
        }
        if self.stt.is_none() && !self.keys.has(STT_KEY) {
            return (
                false,
                Some("Push to talk turns speech into text with OpenAI. Add an OpenAI key to use it.".into()),
            );
        }
        (true, None)
    }

    fn set_status(&self, status: AssistantStatus, message: Option<String>) {
        {
            let mut st = lock(&self.status);
            st.status = status;
            st.message = message.clone();
        }
        self.ready.notify_all();
        self.sink.emit(UiEvent::Assistant { status, message });
    }

    // ----- settings, keys, History -------------------------------------

    pub fn save_settings(&self, mut new: Settings) -> Result<Settings, String> {
        new.validate()?;
        // Stored as Winfall writes them: "Ctrl+Alt+B".
        new.hotkey_bar = crate::settings::parse_hotkey(&new.hotkey_bar)?;
        new.hotkey_talk = crate::settings::parse_hotkey(&new.hotkey_talk)?;
        if providers::by_id(&new.provider).is_none() {
            return Err("Pick a model from the list.".into());
        }
        let old = self.settings();
        if new.start_with_windows != old.start_with_windows {
            (self.autostart)(new.start_with_windows)?;
        }
        self.settings_file.save(&new)?;
        *lock(&self.settings) = new.clone();
        if (&new.provider, &new.model, new.voice) != (&old.provider, &old.model, old.voice) {
            self.reconfigure();
        }
        Ok(new)
    }

    /// Save a key in Credential Manager. The key is never returned, logged
    /// or shown again; errors never repeat it.
    pub fn set_key(&self, env: &str, raw: &str) -> Result<(), String> {
        secrets::check_name(env)?;
        let key = secrets::clean_key(raw)?;
        self.keys.set(env, &key)?;
        self.reconfigure();
        Ok(())
    }

    pub fn delete_key(&self, env: &str) -> Result<(), String> {
        secrets::check_name(env)?;
        self.keys.delete(env)?;
        self.reconfigure();
        Ok(())
    }

    pub fn history(&self) -> Vec<Entry> {
        self.history.list()
    }

    pub fn clear_history(&self) -> Result<(), String> {
        self.history.clear()
    }

    // ----- Test connection and diagnostics -------------------------------

    pub fn test_connection(&self, provider: &str, model: &str) -> crate::keycheck::CheckResult {
        let Some(p) = providers::by_id(provider) else {
            return crate::keycheck::CheckResult {
                ok: false,
                message: "Pick a model from the list.".into(),
            };
        };
        let Some((python, _)) = self.python() else {
            return crate::keycheck::CheckResult {
                ok: false,
                message: "Winfall's assistant is missing. Reinstall Winfall.".into(),
            };
        };
        let key = p.key_env.and_then(|k| self.keys.get(k).ok().flatten());
        let model = if providers::valid_model(model.trim()) {
            model.trim()
        } else {
            p.default_model
        };
        let script = crate::keycheck::script(self.resource_dir.as_deref());
        crate::keycheck::check(&python, &script, p, model, key.as_deref())
    }

    pub fn diagnostics(&self) -> String {
        let settings = self.settings();
        let st = self.state();
        let (lines, secrets) = match lock(&self.brain).as_ref() {
            Some(b) => (b.lines(), Vec::new()),
            None => (Vec::new(), Vec::new()),
        };
        // Lines are already redacted with the brain's own keys; redact again
        // with every saved key, read only to scrub, never written out.
        let mut secrets = secrets;
        for env in providers::all_key_envs() {
            if let Ok(Some(k)) = self.keys.get(env) {
                secrets.push(k);
            }
        }
        let info = crate::diagnostics::Info {
            version: env!("CARGO_PKG_VERSION"),
            os: crate::diagnostics::os_description(),
            settings: &settings,
            keys: providers::all_key_envs()
                .into_iter()
                .map(|k| (k, self.keys.has(k)))
                .collect(),
            assistant: format!("{:?}", st.assistant),
            real_screen: st.real_screen,
        };
        crate::diagnostics::report(&info, &lines, &secrets)
    }

    // ----- the brain ------------------------------------------------------

    fn python(&self) -> Option<(PathBuf, bool)> {
        self.python
            .clone()
            .or_else(|| brain_host::find_python(self.resource_dir.as_deref()))
    }

    /// What the brain should be started with now; Err: it should not run,
    /// with the reason in plain words.
    fn desired(&self) -> Result<BrainSpec, (AssistantStatus, String)> {
        let s = self.settings();
        let p = self.provider();
        let (python, bundled) = self.python().ok_or((
            AssistantStatus::Failed,
            "Winfall's assistant is missing. Reinstall Winfall.".to_string(),
        ))?;
        let mut keys = Vec::new();
        if let Some(env) = p.key_env {
            match self.keys.get(env) {
                Ok(Some(k)) => keys.push((env.to_string(), k)),
                Ok(None) => {
                    return Err((
                        AssistantStatus::Off,
                        format!("Add your {} key in Settings to use {}.", p.name, p.name),
                    ));
                }
                Err(_) => {
                    return Err((
                        AssistantStatus::Failed,
                        "Windows Credential Manager could not be read. Restart Winfall.".into(),
                    ));
                }
            }
        }
        let mut stt = None;
        if s.voice == Voice::Cloud {
            if let Some(test) = &self.stt {
                stt = Some(test.clone());
            } else if let Ok(Some(k)) = self.keys.get(STT_KEY) {
                if !keys.iter().any(|(e, _)| e == STT_KEY) {
                    keys.push((STT_KEY.to_string(), k));
                }
                stt = Some(STT.to_string());
            }
        }
        let mut env = Vec::new();
        let (provider, decider) = match &self.brain_override {
            Some((spec, decider)) => (spec.clone(), decider.clone()),
            None if p.id == "demo" => {
                // Winfall's own Demo script, in its own words.
                let script = brain_host::resource(self.resource_dir.as_deref(), "demo-script.txt");
                env.push((
                    "FREEFALL_FAKE_SCRIPT_FILE".to_string(),
                    script.to_string_lossy().into_owned(),
                ));
                ("fake:winfall".to_string(), providers::decider(p, &s.model))
            }
            None => (providers::spec(p, &s.model), providers::decider(p, &s.model)),
        };
        Ok(BrainSpec {
            python,
            bundled,
            provider,
            decider,
            stt,
            keys,
            env,
        })
    }

    /// Start watching the brain. Call once.
    pub fn start(self: &Arc<Self>) {
        let (tx, rx) = channel();
        let me = self.clone();
        let thread = std::thread::Builder::new()
            .name("winfall-brain".into())
            .spawn(move || me.supervise(rx))
            .expect("spawn the brain supervisor");
        *lock(&self.supervisor) = Some((tx, thread));
    }

    fn send(&self, m: Msg) {
        if let Some((tx, _)) = lock(&self.supervisor).as_ref() {
            let _ = tx.send(m);
        }
    }

    /// Settings or keys changed: restart the brain once nothing runs.
    pub fn reconfigure(&self) {
        self.send(Msg::Reconfigure);
    }

    /// "Try again" after the brain gave up.
    pub fn restart_assistant(&self) {
        self.send(Msg::Restart);
    }

    fn busy(&self) -> bool {
        lock(&self.task).is_some() || self.voice_busy.load(Ordering::SeqCst)
    }

    fn supervise(&self, rx: Receiver<Msg>) {
        let mut dirty = true;
        let mut current: Option<u64> = None;
        let mut restarts = Restarts::new();
        let mut retry_at: Option<Instant> = None;
        loop {
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(Msg::Reconfigure) => dirty = true,
                Ok(Msg::Restart) => {
                    dirty = true;
                    current = None;
                    restarts = Restarts::new();
                }
                Ok(Msg::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.quitting.load(Ordering::SeqCst) {
                break;
            }
            // A brain that died on its own.
            let died = {
                let mut b = lock(&self.brain);
                match b.as_mut().and_then(|b| b.exited()) {
                    Some(reason) => {
                        *b = None;
                        Some(reason)
                    }
                    None => None,
                }
            };
            if let Some(reason) = died {
                current = None;
                if restarts.allow(Instant::now()) {
                    self.set_status(
                        AssistantStatus::Restarting,
                        Some(format!("Winfall's assistant stopped ({reason}). Restarting it…")),
                    );
                    retry_at = Some(Instant::now() + restarts.backoff());
                } else {
                    self.set_status(
                        AssistantStatus::Failed,
                        Some(format!("Winfall's assistant keeps stopping: {reason}")),
                    );
                    retry_at = None;
                }
            }
            let due = retry_at.is_some_and(|t| Instant::now() >= t);
            if !(dirty && !self.busy()) && !due {
                continue;
            }
            dirty = false;
            retry_at = None;
            let spec = match self.desired() {
                Ok(spec) => spec,
                Err((status, message)) => {
                    self.stop_brain();
                    current = None;
                    self.set_status(status, Some(message));
                    continue;
                }
            };
            let fp = brain_host::fingerprint(&spec);
            if current == Some(fp) && lock(&self.brain).is_some() {
                continue;
            }
            self.stop_brain();
            self.set_status(AssistantStatus::Starting, None);
            match Brain::start(&spec, self.start_wait) {
                Ok(brain) => {
                    if self.quitting.load(Ordering::SeqCst) {
                        drop(brain);
                        break;
                    }
                    *lock(&self.brain) = Some(brain);
                    current = Some(fp);
                    self.set_status(AssistantStatus::Ready, None);
                }
                Err(why) => {
                    current = None;
                    if restarts.allow(Instant::now()) {
                        self.set_status(AssistantStatus::Restarting, Some(format!("{why} Trying again…")));
                        retry_at = Some(Instant::now() + restarts.backoff());
                    } else {
                        self.set_status(AssistantStatus::Failed, Some(why));
                    }
                }
            }
        }
        self.stop_brain();
    }

    fn stop_brain(&self) {
        let old = lock(&self.brain).take();
        if let Some(mut b) = old {
            b.stop();
        }
    }

    /// The brain's pid, for tests and diagnostics.
    pub fn brain_pid(&self) -> Option<u32> {
        lock(&self.brain).as_ref().map(|b| b.pid())
    }

    /// Wait until the brain is ready (or `stop`, or `wait` passes), then a
    /// fresh owner proof for one session.
    pub fn connection(&self, stop: &AtomicBool, wait: Duration) -> Result<Connection, String> {
        let deadline = Instant::now() + wait;
        let mut st = lock(&self.status);
        loop {
            if stop.load(Ordering::SeqCst) {
                return Err("Stopped before it started.".into());
            }
            match st.status {
                AssistantStatus::Ready => {
                    if let Some(b) = lock(&self.brain).as_ref() {
                        return Ok(Connection {
                            url: b.url(),
                            proof: Some(b.session_proof()),
                        });
                    }
                }
                AssistantStatus::Failed | AssistantStatus::Off => {
                    return Err(st
                        .message
                        .clone()
                        .unwrap_or_else(|| "Winfall's assistant is not running.".into()));
                }
                _ => {}
            }
            let now = Instant::now();
            if now >= deadline {
                return Err("Winfall's assistant is still getting ready. Try again in a moment.".into());
            }
            st = self
                .ready
                .wait_timeout(st, (deadline - now).min(Duration::from_millis(100)))
                .map(|(g, _)| g)
                .unwrap_or_else(|e| e.into_inner().0);
        }
    }

    // ----- tasks ----------------------------------------------------------

    /// Start a task on its own thread. Returns its id at once.
    pub fn start_task(self: &Arc<Self>, text: String, mode: TaskMode, share: Share) -> Result<u64, String> {
        if self.quitting.load(Ordering::SeqCst) {
            return Err("Winfall is closing.".into());
        }
        crate::platform::refuse(&share, std::process::id())?;
        let p = self.provider();
        let mut task = lock(&self.task);
        if task.is_some() {
            return Err("A task is already running. Stop it first.".into());
        }
        if self.voice_busy.load(Ordering::SeqCst) {
            return Err("Finish talking first.".into());
        }
        let id = self.next_task.fetch_add(1, Ordering::SeqCst);
        let req = TaskRequest {
            id,
            text,
            mode,
            share,
            model_name: p.name.to_string(),
            scripted: p.scripted && self.brain_override.is_none(),
            budget: TASK_BUDGET,
        };
        worker::check_request(&req)?;
        // Remember the mode and the app for next time.
        {
            let mut s = lock(&self.settings);
            let mut changed = false;
            if !p.scripted && s.mode != mode {
                s.mode = mode;
                changed = true;
            }
            if let Share::App { exe, .. } = &req.share
                && s.last_app.as_deref() != Some(exe)
            {
                s.last_app = Some(exe.clone());
                changed = true;
            }
            if changed {
                let _ = self.settings_file.save(&s);
            }
        }
        let stop = Arc::new(AtomicBool::new(false));
        let me = self.clone();
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name(format!("winfall-task-{id}"))
            .spawn(move || me.run_task(req, flag))
            .map_err(|_| "Winfall could not start the task.".to_string())?;
        *task = Some(Running { id, stop, thread });
        Ok(id)
    }

    fn run_task(self: Arc<Self>, req: TaskRequest, stop: Arc<AtomicBool>) {
        let id = req.id;
        let entry = match self.connection(&stop, self.start_wait + Duration::from_secs(5)) {
            Ok(conn) => worker::run(
                req,
                conn,
                self.platform.as_ref(),
                self.sink.clone(),
                self.broker.clone(),
                stop.clone(),
            ),
            Err(why) => {
                let stopped = stop.load(Ordering::SeqCst);
                let outcome = if stopped { Outcome::Stopped } else { Outcome::Failed };
                let summary = if stopped {
                    "Stopped. Nothing was done.".to_string()
                } else {
                    why
                };
                self.sink.emit(UiEvent::TaskStarted {
                    task: id,
                    text: req.text.clone(),
                    sharing: req.share.label(),
                    mode: req.mode,
                });
                Entry {
                    at: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0),
                    text: req.text,
                    mode: req.mode,
                    model: req.model_name,
                    shared: req.share.label(),
                    outcome,
                    summary,
                }
            }
        };
        // Saved and the slot free before anyone hears the task ended: the
        // History list then has it, and Start works at once.
        let (outcome, summary) = (entry.outcome, entry.summary.clone());
        let _ = self.history.add(entry);
        let mut task = lock(&self.task);
        if task.as_ref().is_some_and(|r| r.id == id) {
            *task = None;
        }
        drop(task);
        self.sink.emit(UiEvent::Finished {
            task: id,
            outcome,
            summary,
        });
        // A change made while the task ran applies now.
        self.reconfigure();
    }

    /// Stop the running task at once: deny any open question, stop the
    /// session (as Esc twice does), let go of every key and button.
    pub fn stop_task(&self) -> bool {
        let task = lock(&self.task);
        let Some(r) = task.as_ref() else {
            return false;
        };
        r.stop.store(true, Ordering::SeqCst);
        drop(task);
        self.broker.cancel_all();
        true
    }

    pub fn running_task(&self) -> Option<u64> {
        lock(&self.task).as_ref().map(|r| r.id)
    }

    /// Wait for the running task's thread to end (tests, quitting).
    pub fn wait_task(&self, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            let done = lock(&self.task).as_ref().is_none_or(|r| r.thread.is_finished());
            if done {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    // ----- push to talk ---------------------------------------------------

    /// A brain connection for one push-to-talk recording; marks voice busy
    /// until `voice_done`.
    pub fn voice_begin(&self) -> Result<Connection, String> {
        let (ready, note) = self.voice_status(&self.settings());
        if !ready {
            return Err(note.unwrap_or_else(|| "Turn on push to talk in Settings first.".into()));
        }
        if lock(&self.task).is_some() {
            return Err("A task is running. Stop it first.".into());
        }
        if self.voice_busy.swap(true, Ordering::SeqCst) {
            return Err("Already listening.".into());
        }
        let never = AtomicBool::new(false);
        self.connection(&never, Duration::from_secs(2)).inspect_err(|_| {
            self.voice_busy.store(false, Ordering::SeqCst);
        })
    }

    pub fn voice_done(&self) {
        self.voice_busy.store(false, Ordering::SeqCst);
        self.reconfigure();
    }

    // ----- quitting -------------------------------------------------------

    /// Stop the task, deny any question, stop the brain. Safe to call twice.
    pub fn shutdown(&self) {
        self.quitting.store(true, Ordering::SeqCst);
        self.stop_task();
        self.wait_task(Duration::from_secs(4));
        let sup = lock(&self.supervisor).take();
        if let Some((tx, thread)) = sup {
            let _ = tx.send(Msg::Quit);
            // A brain still starting ends with the app anyway (job object,
            // stdin closed); never hold up quitting for it.
            let deadline = Instant::now() + Duration::from_secs(3);
            while !thread.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        self.stop_brain();
    }
}
