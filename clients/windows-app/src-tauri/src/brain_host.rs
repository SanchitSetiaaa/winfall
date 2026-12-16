//! The brain the app starts and owns (after `clients/windows/src/brain.rs`
//! and the Mac app's BrainLaunch/BrainProcess): the bundled Python, hidden
//! (no console window), on a free loopback port, with the chosen model's key
//! and a fresh owner token in its environment only. It exits with the app:
//! its stdin is a pipe the app holds (FREEFALL_EXIT_WITH_APP), and on
//! Windows a job object ends it and anything it started when the app goes,
//! even after a crash. A brain that dies is reported with its own reason.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::providers;
use crate::secrets::redact;

/// The first start can be slow while Windows scans the new files.
pub const START_WAIT: Duration = Duration::from_secs(60);
const KEEP_LINES: usize = 300;

/// What to start: the interpreter and the brain's settings.
#[derive(Clone)]
pub struct BrainSpec {
    pub python: PathBuf,
    /// True for the copy shipped inside the installer.
    pub bundled: bool,
    pub provider: String,
    pub decider: String,
    /// Speech to text; None: the brain's default.
    pub stt: Option<String>,
    /// (environment variable, key) pairs for this brain only.
    pub keys: Vec<(String, String)>,
    /// Other settings for this brain, never secret (the Demo's script).
    pub env: Vec<(String, String)>,
}

impl std::fmt::Debug for BrainSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<_> = self.keys.iter().map(|(k, _)| k.as_str()).collect();
        f.debug_struct("BrainSpec")
            .field("python", &self.python)
            .field("provider", &self.provider)
            .field("decider", &self.decider)
            .field("stt", &self.stt)
            .field("keys", &names)
            .field("env", &self.env)
            .finish()
    }
}

/// A file shipped in `resources/`: the installed copy, else the source
/// tree's (a developer build).
pub fn resource(resource_dir: Option<&Path>, name: &str) -> PathBuf {
    if let Some(d) = resource_dir {
        let p = d.join("resources").join(name);
        if p.is_file() {
            return p;
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("resources").join(name)
}

impl BrainSpec {
    pub fn secrets(&self) -> Vec<String> {
        self.keys.iter().map(|(_, v)| v.clone()).collect()
    }
}

/// The interpreter: the installer's bundled brain next to the app
/// (`<install>\brain\python\python.exe`), else `WINFALL_PYTHON` (a
/// developer's venv with the brain installed), else, in a debug build, the
/// repository's `.venv`.
pub fn find_python(resource_dir: Option<&Path>) -> Option<(PathBuf, bool)> {
    if let Some(dir) = resource_dir {
        let bundled = dir.join("brain").join("python").join("python.exe");
        if bundled.is_file() {
            return Some((bundled, true));
        }
    }
    if let Some(p) = std::env::var_os("WINFALL_PYTHON").map(PathBuf::from)
        && p.is_file()
    {
        return Some((p, false));
    }
    if cfg!(debug_assertions) {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        for venv in [".venv/bin/python", ".venv/Scripts/python.exe"] {
            let p = repo.join(venv);
            if p.is_file() {
                return Some((p, false));
            }
        }
    }
    None
}

/// A free port on 127.0.0.1 (the OS picks it).
pub fn free_port() -> Result<u16, String> {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| format!("no free local port: {e}"))
}

/// The command for `spec` on `port`. Keys and the owner token go into the
/// environment, never the arguments; every key variable the user's own
/// environment has is removed first, so only the key saved in Winfall for
/// the chosen model reaches this brain.
pub fn command(spec: &BrainSpec, port: u16, token: &str) -> Command {
    let mut cmd = Command::new(&spec.python);
    // -I: isolated from the user's Python (PYTHON* variables, user
    // site-packages). -B: no bytecode written. -u: unbuffered output.
    cmd.args([
        "-I",
        "-B",
        "-u",
        "-m",
        "freefall.cli",
        "serve",
        "--host",
        "127.0.0.1",
        "--port",
    ])
    .arg(port.to_string())
    .arg("--provider")
    .arg(&spec.provider)
    .arg("--decider")
    .arg(&spec.decider);
    if let Some(stt) = &spec.stt {
        cmd.arg("--stt").arg(stt);
    }
    for env in providers::all_key_envs() {
        cmd.env_remove(env);
    }
    for (name, _) in std::env::vars_os() {
        let n = name.to_string_lossy().to_ascii_uppercase();
        if n.starts_with("FREEFALL_") || n.starts_with("PYTHON") {
            cmd.env_remove(&name);
        }
    }
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    let names: Vec<&str> = spec.keys.iter().map(|(k, _)| k.as_str()).collect();
    for (k, v) in &spec.keys {
        cmd.env(k, v);
    }
    #[cfg(test)]
    for (k, v) in TEST_ENV.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        cmd.env(k, v);
    }
    cmd.env("FREEFALL_APP_KEYS", names.join(","))
        .env("FREEFALL_EXIT_WITH_APP", "1")
        .env("FREEFALL_OWNER_TOKEN", token)
        .env("PYTHONUNBUFFERED", "1")
        .env("PYTHONIOENCODING", "utf-8");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Extra brain environment for tests only (a slower or scripted fake model).
#[cfg(test)]
pub static TEST_ENV: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// A running brain. Dropping it stops the brain.
pub struct Brain {
    child: Child,
    pub addr: SocketAddr,
    token: String,
    output: Arc<Mutex<VecDeque<String>>>,
    readers: Vec<JoinHandle<()>>,
    secrets: Vec<String>,
    bundled: bool,
    #[cfg(windows)]
    _job: Option<job::Job>,
}

impl Brain {
    /// Start the brain for `spec` and wait until it listens. A port another
    /// program took first is retried on a new one.
    pub fn start(spec: &BrainSpec, wait: Duration) -> Result<Brain, String> {
        let mut last = String::new();
        for _ in 0..3 {
            let port = free_port()?;
            match Self::start_on(spec, port, wait) {
                Ok(b) => return Ok(b),
                Err(StartError::PortTaken(why)) => last = why,
                Err(StartError::Failed(why)) => return Err(why),
            }
        }
        Err(last)
    }

    fn start_on(spec: &BrainSpec, port: u16, wait: Duration) -> Result<Brain, StartError> {
        let token = crate::owner::random_hex();
        let addr: SocketAddr = ([127, 0, 0, 1], port).into();
        let mut child = command(spec, port, &token)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                StartError::Failed(if spec.bundled {
                    format!("Winfall's assistant could not start ({e}). Reinstall Winfall.")
                } else {
                    format!(
                        "The assistant's Python could not start ({}): {e}",
                        spec.python.display()
                    )
                })
            })?;
        #[cfg(windows)]
        let job = job::Job::kill_on_close(&child).ok();
        let output = Arc::new(Mutex::new(VecDeque::new()));
        let mut readers = Vec::new();
        if let Some(out) = child.stdout.take() {
            readers.push(read_lines(out, output.clone()));
        }
        if let Some(err) = child.stderr.take() {
            readers.push(read_lines(err, output.clone()));
        }
        let mut brain = Brain {
            child,
            addr,
            token,
            output,
            readers,
            secrets: spec.secrets(),
            bundled: spec.bundled,
            #[cfg(windows)]
            _job: job,
        };
        let start = Instant::now();
        loop {
            if let Ok(Some(status)) = brain.child.try_wait() {
                brain.stop();
                let tail = brain.tail();
                if tail.contains("already in use") {
                    return Err(StartError::PortTaken(format!(
                        "Port {port} was taken by another program."
                    )));
                }
                return Err(StartError::Failed(explain(&tail, status, brain.bundled)));
            }
            if TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok() {
                return Ok(brain);
            }
            if start.elapsed() >= wait {
                brain.stop();
                return Err(StartError::Failed(format!(
                    "The assistant did not get ready within {} seconds, so it was stopped. {}",
                    wait.as_secs(),
                    last_line(&brain.tail()).unwrap_or_default()
                )));
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    pub fn url(&self) -> String {
        format!("ws://{}/v1/session", self.addr)
    }

    /// Both halves of the owner proof for one new session.
    pub fn session_proof(&self) -> freefall_client_core::session::OwnerProof {
        crate::owner::session_proof(&self.token)
    }

    /// When the brain has exited: why, in plain words. Repeats nothing.
    pub fn exited(&mut self) -> Option<String> {
        let status = self.child.try_wait().ok().flatten()?;
        self.stop();
        Some(explain(&self.tail(), status, self.bundled))
    }

    /// The brain's notes (a missing key, the checker it uses), redacted.
    pub fn notes(&self) -> Vec<String> {
        self.lines()
            .into_iter()
            .filter(|l| l.starts_with("note:") || l.starts_with("brain listening") || l.starts_with("brain python"))
            .collect()
    }

    /// Everything kept from the brain's output, keys removed.
    pub fn lines(&self) -> Vec<String> {
        let lines = self.output.lock().unwrap_or_else(|e| e.into_inner());
        lines.iter().map(|l| redact(l, &self.secrets)).collect()
    }

    fn tail(&self) -> String {
        self.lines().join("\n")
    }

    /// Close its stdin (the brain exits on its own), then end it. Safe to repeat.
    pub fn stop(&mut self) {
        drop(self.child.stdin.take());
        let deadline = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        for r in self.readers.drain(..) {
            let _ = r.join();
        }
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for Brain {
    fn drop(&mut self) {
        self.stop();
    }
}

enum StartError {
    PortTaken(String),
    Failed(String),
}

fn read_lines(stream: impl Read + Send + 'static, output: Arc<Mutex<VecDeque<String>>>) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut buf = Vec::new();
        while matches!(reader.read_until(b'\n', &mut buf), Ok(n) if n > 0) {
            let line = String::from_utf8_lossy(&buf).trim_end().to_string();
            buf.clear();
            let mut lines = output.lock().unwrap_or_else(|e| e.into_inner());
            lines.push_back(line);
            while lines.len() > KEEP_LINES {
                lines.pop_front();
            }
        }
    })
}

fn last_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .map(|l| l.chars().take(200).collect())
}

/// The brain's output as one plain sentence (after BrainLaunch.explain).
pub fn explain(tail: &str, status: ExitStatus, bundled: bool) -> String {
    if tail.contains("No module named") || tail.contains("ModuleNotFoundError") {
        return if bundled {
            "Winfall's assistant is damaged. Reinstall Winfall.".into()
        } else {
            "The assistant's Python is missing the Freefall brain. In the repository run: make venv".into()
        };
    }
    if tail.contains("requires a different Python") || tail.contains("SyntaxError") {
        return "The assistant needs Python 3.11 or newer.".into();
    }
    let code = status
        .code()
        .map(|c| format!("code {c}"))
        .unwrap_or_else(|| "a signal".into());
    match last_line(tail) {
        Some(last) => format!("The assistant stopped ({code}): {last}"),
        None => format!("The assistant stopped ({code}) without saying why."),
    }
}

/// Watches a brain and restarts it after a crash, a few times at most.
pub struct Restarts {
    times: VecDeque<Instant>,
}

impl Restarts {
    pub const MAX: usize = 3;
    pub const WINDOW: Duration = Duration::from_secs(120);

    pub fn new() -> Self {
        Restarts { times: VecDeque::new() }
    }

    /// Whether another restart is allowed now, and record it if so.
    pub fn allow(&mut self, now: Instant) -> bool {
        while self
            .times
            .front()
            .is_some_and(|t| now.duration_since(*t) > Self::WINDOW)
        {
            self.times.pop_front();
        }
        if self.times.len() >= Self::MAX {
            return false;
        }
        self.times.push_back(now);
        true
    }

    /// How long to wait before the next restart: 1, 2, then 4 seconds.
    pub fn backoff(&self) -> Duration {
        Duration::from_secs(1 << self.times.len().saturating_sub(1).min(2))
    }
}

impl Default for Restarts {
    fn default() -> Self {
        Self::new()
    }
}

/// In-memory fingerprint of what a brain was started with, so a changed
/// model or key restarts it. Never stored.
pub fn fingerprint(spec: &BrainSpec) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (
        &spec.python,
        &spec.provider,
        &spec.decider,
        &spec.stt,
        &spec.keys,
        &spec.env,
    )
        .hash(&mut h);
    h.finish()
}

#[cfg(windows)]
mod job {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    /// Ends the brain and everything it started when the app's last handle
    /// closes: on exit, a crash, or an end-task.
    pub struct Job(HANDLE);

    // SAFETY: a job handle may be used and closed from any thread.
    unsafe impl Send for Job {}

    impl Job {
        pub fn kill_on_close(child: &Child) -> Result<Job, String> {
            // SAFETY: plain Win32 calls with owned handles; the job is closed in Drop.
            unsafe {
                let job = CreateJobObjectW(None, None).map_err(|e| e.to_string())?;
                let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
                .map_err(|e| e.to_string())?;
                AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())).map_err(|e| e.to_string())?;
                Ok(Job(job))
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: closing the only handle ends what is left in the job.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(python: &str) -> BrainSpec {
        BrainSpec {
            python: PathBuf::from(python),
            bundled: false,
            provider: "fake:demo".into(),
            decider: "local".into(),
            stt: None,
            keys: vec![("ANTHROPIC_API_KEY".into(), "sk-ant-test-0123456789".into())],
            env: Vec::new(),
        }
    }

    #[test]
    fn keys_and_the_token_go_in_the_environment_never_the_arguments() {
        // SAFETY: test-only; no other thread reads these variables.
        unsafe {
            std::env::set_var("OPENAI_API_KEY", "sk-users-own-env-key");
            std::env::set_var("FREEFALL_OWNER_TOKEN", "stale");
        }
        let s = spec("python.exe");
        let token = "t".repeat(64);
        let cmd = command(&s, 8799, &token);
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into()).collect();
        assert_eq!(
            args,
            [
                "-I",
                "-B",
                "-u",
                "-m",
                "freefall.cli",
                "serve",
                "--host",
                "127.0.0.1",
                "--port",
                "8799",
                "--provider",
                "fake:demo",
                "--decider",
                "local"
            ]
        );
        let joined = args.join(" ");
        assert!(!joined.contains("sk-") && !joined.contains(&token));
        let envs: Vec<(String, Option<String>)> = cmd
            .get_envs()
            .map(|(k, v)| (k.to_string_lossy().into(), v.map(|v| v.to_string_lossy().into())))
            .collect();
        let get = |k: &str| envs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        assert_eq!(get("ANTHROPIC_API_KEY"), Some(Some("sk-ant-test-0123456789".into())));
        assert_eq!(
            get("OPENAI_API_KEY"),
            Some(None),
            "the user's own key variable is removed"
        );
        assert_eq!(get("FREEFALL_OWNER_TOKEN"), Some(Some(token.clone())));
        assert_eq!(get("FREEFALL_APP_KEYS"), Some(Some("ANTHROPIC_API_KEY".into())));
        assert_eq!(get("FREEFALL_EXIT_WITH_APP"), Some(Some("1".into())));
        assert!(!format!("{s:?}").contains("sk-ant"), "Debug never shows a key");
        // SAFETY: as above.
        unsafe {
            std::env::remove_var("OPENAI_API_KEY");
            std::env::remove_var("FREEFALL_OWNER_TOKEN");
        }
    }

    #[test]
    fn a_missing_interpreter_says_so_plainly() {
        let err = Brain::start(&spec("/no/such/python"), Duration::from_secs(5))
            .err()
            .unwrap();
        assert!(err.contains("could not start"), "{err}");
        let mut bundled = spec("/no/such/python");
        bundled.bundled = true;
        let err = Brain::start(&bundled, Duration::from_secs(5)).err().unwrap();
        assert!(err.contains("Reinstall Winfall"), "{err}");
    }

    #[cfg(unix)]
    fn script(body: &str) -> BrainSpec {
        let dir = std::env::temp_dir().join(format!("winfall-brain-{}-{}", std::process::id(), body.len()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("python");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        spec(path.to_str().unwrap())
    }

    #[cfg(unix)]
    #[test]
    fn a_brain_that_fails_shows_its_own_reason_without_the_key() {
        let s = script("echo 'error: bad key sk-ant-test-0123456789 refused' >&2; exit 3");
        let err = Brain::start(&s, Duration::from_secs(10)).err().unwrap();
        assert!(
            err.starts_with("The assistant stopped (code 3): error: bad key [redacted] refused"),
            "{err}"
        );
        let s = script("echo 'ModuleNotFoundError: No module named freefall' >&2; exit 1");
        let err = Brain::start(&s, Duration::from_secs(10)).err().unwrap();
        assert!(err.contains("make venv"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn a_brain_that_never_listens_is_stopped() {
        let s = script("exec sleep 30");
        let start = Instant::now();
        let err = Brain::start(&s, Duration::from_millis(600)).err().unwrap();
        assert!(err.contains("did not get ready"), "{err}");
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn restarts_back_off_and_give_up_after_three_in_two_minutes() {
        let mut r = Restarts::new();
        let t = Instant::now();
        assert!(r.allow(t));
        assert_eq!(r.backoff(), Duration::from_secs(1));
        assert!(r.allow(t + Duration::from_secs(1)));
        assert_eq!(r.backoff(), Duration::from_secs(2));
        assert!(r.allow(t + Duration::from_secs(3)));
        assert_eq!(r.backoff(), Duration::from_secs(4));
        assert!(
            !r.allow(t + Duration::from_secs(5)),
            "a fourth crash in two minutes: stop trying"
        );
        assert!(r.allow(t + Duration::from_secs(200)), "later, it may try again");
    }

    #[test]
    fn the_fingerprint_changes_with_the_model_or_a_key() {
        let a = spec("p");
        let mut b = a.clone();
        assert_eq!(fingerprint(&a), fingerprint(&b));
        b.keys[0].1 = "sk-ant-other-0123456789".into();
        assert_ne!(fingerprint(&a), fingerprint(&b));
        let mut c = a.clone();
        c.provider = "anthropic:x".into();
        assert_ne!(fingerprint(&a), fingerprint(&c));
    }
}
