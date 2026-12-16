//! The Tauri side: windows, tray, hotkeys, single instance, and the
//! commands the UI calls. Everything that decides something is in
//! `app::Core` and the modules it uses.

use std::str::FromStr;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::app::{Core, Options, StateView};
use crate::apps::AppChoice;
use crate::events::{Sink, UiEvent};
use crate::history::Entry;
use crate::keycheck::CheckResult;
use crate::settings::{Settings, TaskMode, Theme};
use crate::worker::Share;

pub const EVENT: &str = "winfall://event";

/// Sends core events to every window; opens and closes the approval
/// dialog with its question.
struct TauriSink {
    app: AppHandle,
    approval: Mutex<Option<UiEvent>>,
}

impl Sink for TauriSink {
    fn emit(&self, e: UiEvent) {
        match &e {
            UiEvent::Approval { .. } => {
                *self.approval.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.clone());
                if let Some(w) = self.app.get_webview_window("approval") {
                    let _ = w.center();
                    let _ = w.set_always_on_top(true);
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
            }
            UiEvent::ApprovalClosed { .. } => {
                *self.approval.lock().unwrap_or_else(|p| p.into_inner()) = None;
                if let Some(w) = self.app.get_webview_window("approval") {
                    let _ = w.hide();
                }
            }
            UiEvent::Assistant { .. } | UiEvent::TaskStarted { .. } | UiEvent::Finished { .. } => {
                let _ = self.app.emit(EVENT, &e);
                update_tray(&self.app);
                return;
            }
            _ => {}
        }
        let _ = self.app.emit(EVENT, &e);
    }
}

/// App state held by Tauri.
struct Shell {
    core: Arc<Core>,
    sink: Arc<TauriSink>,
    mic: Mutex<Option<crate::mic::Capture>>,
    shortcuts: Mutex<(Option<Shortcut>, Option<Shortcut>)>,
}

type S<'a> = tauri::State<'a, Shell>;

fn show(app: &AppHandle, label: &str) {
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn update_tray(app: &AppHandle) {
    let Some(shell) = app.try_state::<Shell>() else { return };
    let running = shell.core.running_task().is_some();
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(if running {
            "Winfall: working (Esc twice stops)"
        } else {
            "Winfall"
        }));
    }
}

fn apply_theme(app: &AppHandle, theme: Theme) {
    let t = match theme {
        Theme::System => None,
        Theme::Light => Some(tauri::Theme::Light),
        Theme::Dark => Some(tauri::Theme::Dark),
    };
    for w in app.webview_windows().values() {
        let _ = w.set_theme(t);
    }
}

/// Mica on Windows 11; elsewhere the UI paints its own background.
fn apply_mica(w: &WebviewWindow) -> bool {
    #[cfg(windows)]
    {
        use tauri::window::{Effect, EffectsBuilder};
        if windows_build() >= 22000 {
            return w
                .set_effects(EffectsBuilder::new().effect(Effect::Mica).build())
                .is_ok();
        }
        false
    }
    #[cfg(not(windows))]
    {
        let _ = w;
        false
    }
}

#[cfg(windows)]
fn windows_build() -> u32 {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::w;
    let mut buf = [0u16; 32];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: valid key, value and out buffer of `len` bytes.
    let ok = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    }
    .is_ok();
    if !ok {
        return 0;
    }
    let n = (len as usize / 2).saturating_sub(1);
    String::from_utf16_lossy(&buf[..n]).trim().parse().unwrap_or(0)
}

/// A stored hotkey ("Ctrl+Win+Space") as the shortcut library reads it
/// (it calls the Windows key Super).
pub fn shortcut(text: &str) -> Option<Shortcut> {
    let parts: Vec<&str> = text
        .split('+')
        .map(|p| if p.eq_ignore_ascii_case("win") { "Super" } else { p })
        .collect();
    Shortcut::from_str(&parts.join("+")).ok()
}

/// Register the two hotkeys from settings. A taken hotkey is reported, not
/// fatal.
fn register_hotkeys(app: &AppHandle, s: &Settings) -> Result<(), String> {
    let shell = app.state::<Shell>();
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let bar = shortcut(&s.hotkey_bar);
    let talk = shortcut(&s.hotkey_talk);
    let mut problems = Vec::new();
    if let Some(b) = bar
        && gs.register(b).is_err()
    {
        problems.push(format!("{} is used by another app", s.hotkey_bar));
    }
    if s.voice != crate::settings::Voice::Off
        && let Some(t) = talk
        && gs.register(t).is_err()
    {
        problems.push(format!("{} is used by another app", s.hotkey_talk));
    }
    *shell.shortcuts.lock().unwrap_or_else(|p| p.into_inner()) = (bar, talk);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("{}. Pick another hotkey in Settings.", problems.join("; ")))
    }
}

fn on_shortcut(app: &AppHandle, shortcut: &Shortcut, state: ShortcutState) {
    let shell = app.state::<Shell>();
    let (bar, talk) = *shell.shortcuts.lock().unwrap_or_else(|p| p.into_inner());
    if Some(*shortcut) == bar && state == ShortcutState::Pressed {
        if let Some(w) = app.get_webview_window("bar") {
            if w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false) {
                let _ = w.hide();
            } else {
                show(app, "bar");
            }
        }
    } else if Some(*shortcut) == talk {
        match state {
            ShortcutState::Pressed => {
                if let Err(message) = voice_start_inner(&shell) {
                    shell.sink.emit(UiEvent::VoiceError { message });
                }
            }
            ShortcutState::Released => voice_stop_inner(&shell),
        }
    }
}

fn voice_start_inner(shell: &Shell) -> Result<(), String> {
    let conn = shell.core.voice_begin()?;
    let (tx, rx) = channel();
    let mic_name = shell.core.settings().microphone;
    let capture = match crate::mic::start(mic_name.as_deref(), tx) {
        Ok(c) => c,
        Err(e) => {
            shell.core.voice_done();
            return Err(e);
        }
    };
    *shell.mic.lock().unwrap_or_else(|p| p.into_inner()) = Some(capture);
    let core = shell.core.clone();
    let sink: Arc<dyn Sink> = shell.sink.clone();
    std::thread::Builder::new()
        .name("winfall-voice".into())
        .spawn(move || {
            crate::voice::transcribe(&conn.url, conn.proof, rx, sink);
            core.voice_done();
        })
        .map_err(|_| "Push to talk could not start.".to_string())?;
    Ok(())
}

fn voice_stop_inner(shell: &Shell) {
    // Dropping the capture closes the microphone; the recording is sent.
    shell.mic.lock().unwrap_or_else(|p| p.into_inner()).take();
}

// ----- commands ------------------------------------------------------------

#[tauri::command]
fn get_state(s: S) -> StateView {
    s.core.state()
}

#[tauri::command]
fn save_settings(app: AppHandle, s: S, settings: Settings) -> Result<StateView, String> {
    let theme = settings.theme;
    let saved = s.core.save_settings(settings)?;
    apply_theme(&app, theme);
    let hotkeys = register_hotkeys(&app, &saved);
    if let Err(message) = hotkeys {
        s.sink.emit(UiEvent::Notice { task: None, message });
    }
    Ok(s.core.state())
}

#[tauri::command]
fn set_key(s: S, env: String, key: String) -> Result<StateView, String> {
    s.core.set_key(&env, &key)?;
    Ok(s.core.state())
}

#[tauri::command]
fn delete_key(s: S, env: String) -> Result<StateView, String> {
    s.core.delete_key(&env)?;
    Ok(s.core.state())
}

#[tauri::command]
async fn test_connection(app: AppHandle, provider: String, model: String) -> CheckResult {
    let core = app.state::<Shell>().core.clone();
    tauri::async_runtime::spawn_blocking(move || core.test_connection(&provider, &model))
        .await
        .unwrap_or(CheckResult {
            ok: false,
            message: "The test could not run.".into(),
        })
}

#[tauri::command]
async fn list_apps(app: AppHandle) -> Vec<AppChoice> {
    let last = app.state::<Shell>().core.settings().last_app;
    tauri::async_runtime::spawn_blocking(move || crate::apps::list(std::process::id(), last.as_deref()))
        .await
        .unwrap_or_default()
}

#[tauri::command]
fn start_task(s: S, text: String, mode: TaskMode, share: Share) -> Result<u64, String> {
    s.core.start_task(text, mode, share)
}

#[tauri::command]
fn stop_task(s: S) -> bool {
    s.core.stop_task()
}

#[tauri::command]
fn approval_current(s: S) -> Option<UiEvent> {
    s.sink.approval.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

#[tauri::command]
fn approval_shown(s: S, id: u64) {
    s.core.broker.shown(id);
}

#[tauri::command]
fn approval_armed(s: S, id: u64) {
    s.core.broker.armed(id);
}

#[tauri::command]
fn approval_answer(s: S, id: u64, allow: bool) -> Result<(), String> {
    s.core.broker.answer(id, allow).map_err(|why| match why {
        "too early" | "not shown yet" => "Read the action first.".to_string(),
        "no press by the person" => "Press Allow once with your mouse or keyboard.".to_string(),
        _ => "This question is no longer open.".to_string(),
    })
}

#[tauri::command]
fn get_history(s: S) -> Vec<Entry> {
    s.core.history()
}

#[tauri::command]
fn clear_history(s: S) -> Result<(), String> {
    s.core.clear_history()
}

#[tauri::command]
async fn export_diagnostics(app: AppHandle) -> Result<bool, String> {
    let core = app.state::<Shell>().core.clone();
    let text = tauri::async_runtime::spawn_blocking(move || core.diagnostics())
        .await
        .map_err(|_| "Diagnostics could not be made.".to_string())?;
    let (tx, rx) = tokio_oneshot();
    app.dialog()
        .file()
        .set_title("Save Winfall diagnostics")
        .set_file_name("winfall-diagnostics.txt")
        .add_filter("Text", &["txt"])
        .save_file(move |path| {
            let _ = tx.send(path);
        });
    let Some(path) = rx.await.ok().flatten() else {
        return Ok(false);
    };
    let path = path
        .into_path()
        .map_err(|_| "That place cannot be saved to.".to_string())?;
    std::fs::write(&path, text).map_err(|_| "The file could not be saved there.".to_string())?;
    Ok(true)
}

fn tokio_oneshot<T: Send + 'static>() -> (
    std::sync::mpsc::Sender<T>,
    impl std::future::Future<Output = Result<T, ()>>,
) {
    let (tx, rx) = channel::<T>();
    let fut = async move {
        tauri::async_runtime::spawn_blocking(move || rx.recv().map_err(|_| ()))
            .await
            .map_err(|_| ())?
    };
    (tx, fut)
}

#[tauri::command]
fn restart_assistant(s: S) {
    s.core.restart_assistant();
}

#[tauri::command]
async fn list_microphones() -> Vec<String> {
    tauri::async_runtime::spawn_blocking(crate::mic::list)
        .await
        .unwrap_or_default()
}

#[tauri::command]
fn voice_start(s: S) -> Result<(), String> {
    voice_start_inner(&s)
}

#[tauri::command]
fn voice_stop(s: S) {
    voice_stop_inner(&s);
}

#[tauri::command]
fn show_window(app: AppHandle, label: String) -> Result<(), String> {
    match label.as_str() {
        "main" | "bar" => {
            show(&app, &label);
            Ok(())
        }
        _ => Err("no such window".into()),
    }
}

#[tauri::command]
fn hide_window(window: WebviewWindow) {
    if window.label() != "approval" {
        let _ = window.hide();
    }
}

#[tauri::command]
fn uses_mica(window: WebviewWindow) -> bool {
    apply_mica(&window)
}

#[tauri::command]
fn quit(app: AppHandle) {
    quit_app(&app);
}

fn quit_app(app: &AppHandle) {
    if let Some(shell) = app.try_state::<Shell>() {
        voice_stop_inner(&shell);
        shell.core.shutdown();
    }
    app.exit(0);
}

fn tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Winfall", true, None::<&str>)?;
    let stop = MenuItem::with_id(app, "stop", "Stop", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Winfall", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &stop, &settings, &sep, &quit])?;
    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("Winfall")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show(app, "main"),
            "stop" => {
                app.state::<Shell>().core.stop_task();
            }
            "settings" => {
                show(app, "main");
                let _ = app.emit_to("main", "winfall://navigate", "settings");
            }
            "quit" => quit_app(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show(tray.app_handle(), "main");
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

pub fn run() {
    // The uninstaller, when asked to delete the app's data, removes the saved
    // keys this way: no window, no second instance, nothing else touched.
    if std::env::args().any(|a| a == crate::secrets::FORGET_KEYS_ARG) {
        #[cfg(windows)]
        std::process::exit(crate::secrets::forget_all(&crate::secrets::CredentialManager).min(1) as i32);
        #[cfg(not(windows))]
        return;
    }
    let background = std::env::args().any(|a| a == crate::autostart::BACKGROUND_ARG);
    tauri::Builder::default()
        // First: a second launch only brings this one forward.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show(app, "main")))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| on_shortcut(app, shortcut, event.state()))
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let handle = app.handle().clone();
            let dir = handle
                .path()
                .config_dir()
                .map(|d| d.join("Winfall"))
                .map_err(|_| "no settings folder")?;
            let resource_dir = handle.path().resource_dir().ok();
            let sink = Arc::new(TauriSink {
                app: handle.clone(),
                approval: Mutex::new(None),
            });
            #[cfg(windows)]
            let keys: Arc<dyn crate::secrets::KeyStore> = Arc::new(crate::secrets::CredentialManager);
            // A developer build off Windows keeps keys in memory only.
            #[cfg(not(windows))]
            let keys: Arc<dyn crate::secrets::KeyStore> = Arc::new(crate::secrets::MemStore::default());
            let core = Core::new(Options {
                dir,
                resource_dir,
                keys,
                platform: Arc::from(crate::platform::current()),
                sink: sink.clone(),
                evidence: crate::platform::evidence(),
                autostart: Box::new(crate::autostart::set),
                python: None,
                stt: None,
                brain_override: None,
                start_wait: crate::brain_host::START_WAIT,
            });
            let settings = core.settings();
            app.manage(Shell {
                core: core.clone(),
                sink,
                mic: Mutex::new(None),
                shortcuts: Mutex::new((None, None)),
            });
            core.start();
            apply_theme(&handle, settings.theme);
            if let Err(message) = register_hotkeys(&handle, &settings) {
                app.state::<Shell>().sink.emit(UiEvent::Notice { task: None, message });
            }
            tray(&handle)?;
            if !background {
                show(&handle, "main");
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
                // Closing the question is Deny.
                if window.label() == "approval"
                    && let Some(shell) = window.app_handle().try_state::<Shell>()
                    && let Some(id) = shell.core.broker.pending()
                {
                    shell.core.broker.closed(id);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            save_settings,
            set_key,
            delete_key,
            test_connection,
            list_apps,
            start_task,
            stop_task,
            approval_current,
            approval_shown,
            approval_armed,
            approval_answer,
            get_history,
            clear_history,
            export_diagnostics,
            restart_assistant,
            list_microphones,
            voice_start,
            voice_stop,
            show_window,
            hide_window,
            uses_mica,
            quit,
        ])
        .build(tauri::generate_context!())
        .expect("Winfall could not start")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { api, code, .. } = &event
                && code.is_none()
            {
                // Closing the last window keeps Winfall in the tray.
                api.prevent_exit();
            }
            if let tauri::RunEvent::Exit = event
                && let Some(shell) = app.try_state::<Shell>()
            {
                shell.core.shutdown();
            }
        });
}
