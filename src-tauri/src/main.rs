#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod session;
mod window_state;

use std::fs;

use tauri::Manager;
use zeroize::Zeroizing;

use session::{AppState, ChatView, Session, AUTO_LOCK, CHECK_EVERY};

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    exists: bool,
    already_running: bool,
}

/// Called whenever the page loads. A freshly loaded page always starts locked.
#[tauri::command]
fn status(state: tauri::State<'_, AppState>) -> Status {
    state.lock_now();
    Status {
        exists: state.vault_path().exists(),
        already_running: !state.owns_data_dir(),
    }
}

// `async` keeps the slow key derivation off the UI thread.
#[tauri::command]
async fn create_vault(
    state: tauri::State<'_, AppState>,
    password: String,
    names: [String; 2],
) -> Result<ChatView, String> {
    let password = Zeroizing::new(password);
    state.open_session(|path| vault_core::Vault::create(path, &password, names))
}

#[tauri::command]
async fn unlock(state: tauri::State<'_, AppState>, password: String) -> Result<ChatView, String> {
    let password = Zeroizing::new(password);
    state.open_session(|path| vault_core::Vault::open(path, &password))
}

#[tauri::command]
fn lock(state: tauri::State<'_, AppState>) {
    state.lock_now();
}

#[tauri::command]
fn touch(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.with_session(|_: &mut Session| Ok(()))
}

#[tauri::command]
fn send_message(
    state: tauri::State<'_, AppState>,
    sender: u8,
    text: String,
    reply_to: Option<u64>,
) -> Result<ChatView, String> {
    let text = Zeroizing::new(text);
    state.change(|vault| vault.send(sender, &text, reply_to))
}

#[tauri::command]
fn edit_message(
    state: tauri::State<'_, AppState>,
    id: u64,
    text: String,
) -> Result<ChatView, String> {
    let text = Zeroizing::new(text);
    state.change(|vault| vault.edit(id, &text))
}

#[tauri::command]
fn delete_message(state: tauri::State<'_, AppState>, id: u64) -> Result<ChatView, String> {
    state.change(|vault| vault.delete(id))
}

#[tauri::command]
fn clear_chat(state: tauri::State<'_, AppState>) -> Result<ChatView, String> {
    state.change(|vault| vault.clear())
}

#[tauri::command]
fn set_profile(
    state: tauri::State<'_, AppState>,
    names: [String; 2],
    colors: [u8; 2],
) -> Result<ChatView, String> {
    state.change(|vault| vault.set_profile(names, colors))
}

#[tauri::command]
async fn change_password(
    state: tauri::State<'_, AppState>,
    current: String,
    new_password: String,
) -> Result<ChatView, String> {
    let current = Zeroizing::new(current);
    let new_password = Zeroizing::new(new_password);
    state.change(|vault| vault.change_password(&current, &new_password))
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let dir = app
                .path_resolver()
                .app_data_dir()
                .ok_or("no app data directory")?;
            fs::create_dir_all(&dir)?;
            app.manage(AppState::new(dir)?);

            if let Some(window) = app.get_window("main") {
                window_state::restore(&window);
            }

            // The timer lives in Rust: webview timers slow down when minimized.
            let handle = app.handle();
            std::thread::spawn(move || loop {
                std::thread::sleep(CHECK_EVERY);
                if handle.state::<AppState>().lock_if_idle(AUTO_LOCK) {
                    let _ = handle.emit_all("locked", ());
                }
            });
            Ok(())
        })
        .on_window_event(|event| {
            if let tauri::WindowEvent::CloseRequested { .. } = event.event() {
                window_state::save(event.window());
            }
        })
        .invoke_handler(tauri::generate_handler![
            status,
            create_vault,
            unlock,
            lock,
            touch,
            send_message,
            edit_message,
            delete_message,
            clear_chat,
            set_profile,
            change_password
        ])
        .run(tauri::generate_context!())
        .expect("failed to start the application");
}
