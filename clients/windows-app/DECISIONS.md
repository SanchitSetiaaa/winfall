# Winfall: decisions

The choices made while building the Windows app, and why. Newest last.

## Where it lives and what it reuses

- **Own folder, small edits elsewhere.** The app is `clients/windows-app`: a
  Tauri 2 app (Rust in `src-tauri`, TypeScript UI in `src`), with its own
  Cargo workspace so the existing `clients/` workspace and its lock file are
  unchanged. Outside it, the edits are:
  - `clients/core` gained the owner proof, `ConfirmPolicy::Ask` (approvals
    answered in the app), `stop_now`, and a public `private_display`.
  - `clients/protocol` gained a live transcript event.
  - The brain can hold a push-to-talk transcript instead of starting a task.
  - `clients/windows/packaging/build-msi.ps1` gained `-BrainOnly`.
- **No reimplementation.** Capture, UI Automation, input, the hooks, the
  safety gate, Private mode and Esc twice are `freefall-client-core` and
  `freefall-windows`, called directly; no CLI output is parsed.
- **Upstream PRs #1321, #1310 and #1318** (earlier Windows app and voice
  attempts) were read as reference before starting. Winfall's code was
  written separately and copies none of their code.

## The assistant (the brain)

- **The app owns it.** It runs as `python -I -B -u -m freefall.cli serve` on
  a free 127.0.0.1 port, in a job object with no console window. The app
  waits until the brain answers, and shows the brain's own reason (with keys
  removed) if it fails to start.
- **Crashes.** A crashed brain is restarted. If it keeps stopping, the app
  says so and offers Restart instead of looping.
- **Shutdown.** Quitting stops the task, then the brain; the job object ends
  the brain even if the app is killed.
- **Keys** reach the brain only through its environment, as `BrainLaunch`
  passes them, together with an owner proof (HMAC). Every key variable the
  user's own environment may hold is removed first, so the brain sees only
  the key saved for the chosen model.
- **One task at a time**, one brain session per task.
- **The Demo** is the brain's scripted model, with Winfall's own script
  (`resources/demo-script.txt`) so it speaks in plain words. It needs no key
  and no network.
- **Which model checks each step** (the decider) stays with the same company
  as the model the person chose, so nothing goes to a second company.

## Safety

Nothing in the safety gate, confirmations, password-field protection, Private
mode checks, loopback-only binding or Esc twice was removed or loosened.

- **Modes in plain words.**
  - Preview is dry-run and the default.
  - Guide me is guide mode.
  - Do it is background mode, and needs one shared app, never the full screen.
  - The Demo only ever previews.
- **Drive stays blocked.** Winfall does not offer it. The conditions in the
  `clients/core/src/runner.rs` TODO (held keys released on Esc twice,
  takeover and exit; takeover during a batch; drive points and keys refused
  outside the target) have not run on a real Windows desktop from here. Until
  they have, drive is not offered, not even as an experimental setting.
- **Approvals** are asked in Winfall's always-on-top window. Deny is the
  default, and there is no "always allow". Allow counts only when all of
  these hold:
  - the window is on screen;
  - a 700 ms pause has passed, so a key typed before the window appeared
    cannot answer it;
  - the person gave input of their own after that pause, counted by the
    input hooks, which leave out the agent's tagged input;
  - the click on Allow is a real one (`isTrusted`).

  Timeout, closing the window, a lost connection, Stop and Esc twice all
  count as Deny. Esc twice while the window waits also stops the whole task.
- **Stop.** The Stop button, Esc twice and the tray's Stop all call
  `stop_now`, which releases every held key and mouse button.
- **Sharing.** The app picker:
  - suggests one app (the one shared last time, else the frontmost);
  - never lists Winfall itself and refuses terminals;
  - offers the full screen only behind a warning and an "I understand" box.

  While a task runs, what is shared is always on screen.
- **Requests.** Text on screen, in documents or on web pages is never
  permission to act. The app says so in onboarding and in the approval
  window. The brain's gate enforces it.

## Keys, settings, data

- **Keys** live only in Windows Credential Manager, as generic credentials
  named `Winfall/<VARIABLE>`. They never go in the settings file, logs,
  command lines or error text, and the UI never shows them after saving.
  Error text from the brain is never shown raw; the app maps it to plain
  messages.
- **Test connection** runs one free request per vendor, in a separate
  Python process (`resources/keycheck.py`) that gets the key in its
  environment and prints only a verdict.
- **Settings, history and the log** live in `%APPDATA%\Winfall`. History can
  be cleared. Diagnostics export the version, the OS, the settings, whether
  each key is saved (yes or no) and the last log lines. They leave out keys,
  quoted text, requests and anything after the first ": " of a line, so
  neither screen content nor key values can leak.
- **No telemetry.**

## Desktop behaviour

- **Single instance.** A second launch shows the first.
- **Close to tray.** Closing the main window keeps Winfall in the tray. Quit
  is in the tray menu and in Settings.
- **Hotkeys** (configurable, need a modifier, never Esc):
  - Alt+Shift+W shows the floating bar;
  - Ctrl+Shift+Space is push to talk.

  "Win" is stored as the Super key that the shortcut library reads.
- **Start with Windows** is off by default. It writes the HKCU Run value
  `"Winfall.exe" --background`.
- **Normal user, no admin.** Per-monitor DPI awareness comes from Tauri and
  WebView2. Mica is used on Windows 11 (build 22000 and later).

## Voice

- **Push to talk.** The microphone is open only while the hotkey or the
  button is held, and for at most 60 s. The level meter shows while the
  microphone is open.
- **Transcripts.** The words come back into the task box for the person to
  check. Nothing starts until they press Start.
- **Speech to text.** It uses OpenAI's transcription with the saved OpenAI
  key, and Settings says so.
- **No local speech.** It is not offered, because no local speech engine was
  shown to work on Windows here.

## Design

- **Look.** Segoe UI Variable, Fluent colours in light and dark, rounded
  corners, one primary action per screen. High contrast and reduced motion
  are supported.
- **Safe rendering.** The UI builds text only (no `innerHTML`). Icons are
  only PNG data URLs the app made itself, and there is no remote content.
- **Strict CSP.** No inline script, `connect-src` is IPC only,
  `freezePrototype` is on, and each window gets only the capabilities it
  needs. The approval window cannot start tasks or change settings.
- **No jargon** in the UI: no "brain", "WebSocket", "provider" or "dry run".
- **Original icon**: a window with a falling drop.

## Packaging

- **Format.** A per-user NSIS installer with:
  - a Start menu entry;
  - a desktop shortcut, offered on the last page;
  - an uninstaller.

  It is not signed, so SmartScreen may warn. The README explains this.
  Nothing bypasses SmartScreen.
- **The assistant.** It is staged by the existing MSI script with
  `-BrainOnly`, so the same rules apply:
  - pinned embeddable Python and SHA-256;
  - exact signer checks;
  - hash-locked wheels;
  - no build paths left in the files.
- **Directory, not glob.** The assistant's folder is mapped as a directory.
  A glob flattened it (checked on Linux), which is the same kind of mistake
  as the launchers missing from upstream's v0.2.0 MSI (#1440).
- **Install check.** `check-installer.ps1` installs, checks the installed
  copy, uninstalls, and checks nothing is left.
- **Uninstall.** "Delete the application data" also removes
  `%APPDATA%\Winfall` and the saved keys (`Winfall.exe --forget-keys`).

## Testing from a Linux machine

- **What ran here.** The app was built and tested on Linux, with fake screen
  backends and the real Python brain. The real app ran under Xvfb for
  screenshots, and the Rust code was type-checked and linted for
  `x86_64-pc-windows-msvc`.
- **What ran on Windows.** The CI workflow (`.github/workflows/winfall.yml`)
  on GitHub's `windows-latest` machine:
  - the app's tests with the real assistant;
  - the desktop tests (`src/desktop_tests.rs`, fixture app only): the app
    list, a Demo preview, Allow refused until the person's own key press
    after the pause (a mouse that only moves is refused too), Deny, Esc
    twice, Stop letting go of every key, and a key round trip through
    Credential Manager;
  - the installer: built with the pinned, checked Python; installed,
    checked, and removed by `check-installer.ps1 -DeleteAppData`.
- **What did not.** Nothing ran on a Windows 11 PC with a person at it: the
  look of the windows, the tray, the hotkeys, the microphone, and a task with
  a real model.
