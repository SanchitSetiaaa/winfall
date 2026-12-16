// The app's commands are listed here so each window is allowed only the
// ones its capability file names (capabilities/*.json).
const COMMANDS: &[&str] = &[
    "get_state",
    "save_settings",
    "set_key",
    "delete_key",
    "test_connection",
    "list_apps",
    "start_task",
    "stop_task",
    "approval_current",
    "approval_shown",
    "approval_armed",
    "approval_answer",
    "get_history",
    "clear_history",
    "export_diagnostics",
    "restart_assistant",
    "list_microphones",
    "voice_start",
    "voice_stop",
    "show_window",
    "hide_window",
    "uses_mica",
    "quit",
];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("tauri build script");
}
