# Winfall for Windows

Winfall is a Windows 11 desktop app for the Freefall voice and screen agent.
You ask for something on your PC in plain words, and Winfall works out the
clicks and typing. You need no terminal. It:

- looks only at the one app you share;
- starts in Preview, which shows each step without doing it;
- asks before anything sensitive;
- stops at once with the Stop button or Esc twice.

Winfall is built on [Freefall](https://github.com/walidboulanouar/freefall)
by the Freefall contributors, under the MIT License (see [LICENSE](../../LICENSE)).

> **Status: test build, not signed.** On Linux: every app, interface and
> assistant test, and the real app (the screenshots below). On Windows, in
> the repository's CI on GitHub's `windows-latest` machine (Windows Server,
> no person at it): the app's tests with the real assistant; the desktop
> tests against the fixture app (the app list, screen capture, UI
> Automation, approvals with the real input hook, Deny, Esc twice, Stop
> letting go of every key, a key saved in Credential Manager); and the
> installer, built, installed, checked and removed. Not yet seen on a
> Windows 11 PC with a person at it: see [Known limits](#known-limits).

## Screenshots

These come from the real app, running on Linux, where screen sharing is
simulated, hence the "Test build" note:

| First run | What leaves your computer | Choose a model |
|---|---|---|
| ![Welcome](docs/screenshots/onboarding-welcome.png) | ![Privacy](docs/screenshots/onboarding-what-leaves.png) | ![Model](docs/screenshots/onboarding-model.png) |

| Demo preview finished | Key saved, connection tested | Model not reachable |
|---|---|---|
| ![Demo result](docs/screenshots/demo-preview-result.png) | ![Key saved](docs/screenshots/settings-key-saved.png) | ![Unreachable](docs/screenshots/task-model-unreachable.png) |

These are the built interface, rendered in Chromium with a stand-in for the
app behind it (`scripts/screenshots.mjs`). The script also checks that
nothing overflows and every control has a name a screen reader can read:

| Asking before it acts | Floating bar | A task in dark mode |
|---|---|---|
| ![Approval](docs/screenshots/approval.png) | ![Bar](docs/screenshots/bar.png) | ![Dark](docs/screenshots/home-running-dark.png) |

| Full screen needs a clear choice | Smallest window at 200% | History |
|---|---|---|
| ![Full screen warning](docs/screenshots/picker-full-screen-warning.png) | ![200%](docs/screenshots/home-smallest-200pct.png) | ![History](docs/screenshots/history.png) |

## Install

1. Run `Winfall_0.1.0_x64-setup.exe`. It installs for you only and asks for
   no administrator rights.

   **SmartScreen.** The installer is not signed yet, so Windows may show
   "Windows protected your PC". To run it anyway, choose **More info**, then
   **Run anyway**, but only if you got the file from a source you trust.
   You can check its SHA-256 against the `.sha256` file built with it:

   ```powershell
   Get-FileHash .\Winfall_0.1.0_x64-setup.exe
   ```

2. Open **Winfall** from the Start menu. A desktop shortcut is offered on
   the installer's last page.
3. Follow the four first-run steps. The Demo shows a task without a key or
   the internet.
4. To do real tasks, open **Settings**, choose a model, paste its key and
   press **Save and test**. The key is kept in Windows Credential Manager.

To remove Winfall, go to **Settings > Apps > Installed apps > Winfall >
Uninstall**. Tick "Delete the application data" to also remove your
settings, history and saved keys.

## What it does

| | |
|---|---|
| Models | OpenAI, Anthropic, Google Gemini, OpenRouter, DeepSeek, Vercel AI Gateway, Ollama on this PC, and Demo. **Test connection** answers in plain words. |
| Modes | **Preview** (the default) shows each step and does nothing. **Guide me** shows and explains. **Do it** acts inside the one shared app, without taking over your mouse and keyboard. |
| Sharing | Pick one app: one is suggested, and terminals are refused. The full screen needs an extra, explicit choice. While a task runs, what is shared is always on screen. |
| Approvals | A window that stays on top shows the exact action. Deny is the default. **Allow once** works only after a short pause, and only by your own click or key. Timeout, closing, Stop and Esc twice all deny. |
| Stop | The large Stop button, Esc twice anywhere, and the tray's Stop end the task at once and release every key and mouse button. |
| Floating bar | Alt+Shift+W (you can change it). The tray has Open, Stop, Settings and Quit. |
| Push to talk | Off until you turn it on. Hold Ctrl+Shift+Space (you can change it). The microphone is open only while you hold the key. Your words show in the task box before anything starts. Speech goes to OpenAI to become text. |
| Settings | Model, keys, hotkeys, microphone, theme, start with Windows (off by default), and Export diagnostics (keys, screen content and requests left out). |

Winfall collects no usage data. Text on screen, in documents or on web pages
is never permission to act.

## Build from source

You need, on Windows 11 x64:

- Rust 1.98.1 (`rustup toolchain install 1.98.1`) and the Visual Studio
  Build Tools with "Desktop development with C++";
- Node.js 22 LTS;
- Python 3.13, used only to build the bundled assistant;
- WebView2, which Windows 11 already has.

From a clone of this repository, run:

```powershell
pwsh clients/windows-app/packaging/build-installer.ps1 -HostPython python
```

This builds `clients/windows-app/packaging/out/Winfall_0.1.0_x64-setup.exe`
and its `.sha256`. Then check the installed copy on a **test** PC; it
installs, checks and uninstalls:

```powershell
pwsh clients/windows-app/packaging/check-installer.ps1 -Setup clients/windows-app/packaging/out/Winfall_0.1.0_x64-setup.exe -DeleteAppData
```

For development, without the installer:

```powershell
python -m venv .venv; .venv\Scripts\pip install -e ".[dev]"   # the assistant, from the repository root
cd clients/windows-app
npm ci
npx tauri dev
```

### Tests

From `clients/windows-app`, run:

```powershell
npm test                                        # the interface: helpers and the approval window's rules
cd src-tauri
cargo test --lib                                # the app with the real assistant and simulated sharing
cargo clippy --all-targets -- -D warnings
```

The tests on a real desktop act only on the Freefall fixture app, a small
test window, never on your other apps:

```powershell
cargo build --manifest-path ..\..\clients\Cargo.toml -p freefall-windows --bin freefall-fixture
$env:WINFALL_DESKTOP_E2E = "1"
$env:WINFALL_FIXTURE = (Resolve-Path ..\..\clients\target\debug\freefall-fixture.exe).Path
cargo test --lib desktop_tests:: -- --test-threads=1
```

The repository's CI runs all of this on `windows-latest`
(`.github/workflows/winfall.yml`), including building, installing, checking
and removing the installer.

## Known limits

- **Windows: seen in CI only.** The CI machine is Windows Server with no
  person, screen to look at, microphone or speakers. These ran there and
  passed: the app's tests with the real assistant (including a crash and
  restart, and no process left after quitting); the desktop tests (fixture
  app only); a key saved, read and forgotten in Credential Manager; and the
  installer (install, the files, Settings > Apps, the Start menu entry,
  Winfall starting its assistant on 127.0.0.1 only, a second launch, no
  process left, and a clean uninstall that also removes a saved key).
  These have **not** been seen on Windows yet:
  - the windows themselves on Windows 11: Mica, the look, 100–200% scaling;
  - the tray, the hotkeys and the floating bar;
  - the approval window clicked by a person (the rule behind it ran);
  - the app picker's icons;
  - the microphone and push to talk;
  - a task with a real model and key, in Notepad or any other app.
- **Drive mode is not offered.** It needs every condition in
  `clients/core/src/runner.rs` to be tested on a real Windows desktop first.
- **No local speech.** Push to talk uses OpenAI and needs an OpenAI key.
  Local speech is hidden because no local engine was shown to work on
  Windows.
- **Not signed.** SmartScreen may warn, as described above.
- **One task at a time.** Every task starts fresh; there is no memory
  between tasks.
- **Floating bar size.** The bar's size and transparency were seen only on
  Linux without a compositor, where it showed a dark area under it.
- **Design choices are in [DECISIONS.md](DECISIONS.md).**
