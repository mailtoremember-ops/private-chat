//! The unlocked state: at most one open vault, closed after inactivity.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use vault_core::{Error, Message, Vault};

/// Change this to lock sooner or later.
pub const AUTO_LOCK: Duration = Duration::from_secs(5 * 60);
pub const CHECK_EVERY: Duration = Duration::from_secs(5);

/// Returned to the UI when an action arrives after the chat was locked.
const LOCKED: &str = "LOCKED";

#[derive(serde::Serialize)]
pub struct ChatView {
    names: [String; 2],
    colors: [u8; 2],
    messages: Vec<Message>,
}

impl ChatView {
    fn of(vault: &Vault) -> Self {
        ChatView {
            names: vault.chat().names.clone(),
            colors: vault.chat().colors,
            messages: vault.chat().messages.clone(),
        }
    }
}

pub struct Session {
    vault: Vault,
    // Two clocks, so that time spent in sleep mode is counted as well.
    active_at: Instant,
    active_wall: SystemTime,
}

impl Session {
    fn idle(&self) -> Duration {
        let wall = self.active_wall.elapsed().unwrap_or_default();
        self.active_at.elapsed().max(wall)
    }

    fn mark_active(&mut self) {
        self.active_at = Instant::now();
        self.active_wall = SystemTime::now();
    }
}

pub struct AppState {
    dir: PathBuf,
    session: Mutex<Option<Session>>,
    /// Held for the whole run, so a second window cannot overwrite the file.
    instance_lock: Option<File>,
}

impl AppState {
    pub fn new(dir: PathBuf) -> std::io::Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("app.lock"))?;
        let instance_lock = file.try_lock().is_ok().then_some(file);
        Ok(AppState {
            dir,
            session: Mutex::new(None),
            instance_lock,
        })
    }

    pub fn owns_data_dir(&self) -> bool {
        self.instance_lock.is_some()
    }

    pub fn vault_path(&self) -> PathBuf {
        self.dir.join("chat.vault")
    }

    fn guard(&self) -> MutexGuard<'_, Option<Session>> {
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Dropping the session wipes the key and the decrypted content.
    pub fn lock_now(&self) {
        *self.guard() = None;
    }

    /// Returns true if this call locked the chat.
    pub fn lock_if_idle(&self, limit: Duration) -> bool {
        let mut session = self.guard();
        let expired = session.as_ref().is_some_and(|s| s.idle() >= limit);
        if expired {
            *session = None;
        }
        expired
    }

    pub fn open_session(
        &self,
        open: impl FnOnce(&Path) -> Result<Vault, Error>,
    ) -> Result<ChatView, String> {
        if !self.owns_data_dir() {
            return Err("היישום כבר פתוח בחלון אחר".into());
        }
        let vault = open(&self.vault_path()).map_err(|e| e.to_string())?;
        let view = ChatView::of(&vault);
        *self.guard() = Some(Session {
            vault,
            active_at: Instant::now(),
            active_wall: SystemTime::now(),
        });
        Ok(view)
    }

    pub fn with_session<T>(
        &self,
        action: impl FnOnce(&mut Session) -> Result<T, String>,
    ) -> Result<T, String> {
        // Check expiry first: a late mouse move must not revive the session.
        self.lock_if_idle(AUTO_LOCK);
        let mut guard = self.guard();
        let session = guard.as_mut().ok_or(LOCKED)?;
        session.mark_active();
        action(session)
    }

    pub fn change(
        &self,
        apply: impl FnOnce(&mut Vault) -> Result<(), Error>,
    ) -> Result<ChatView, String> {
        self.with_session(|session| {
            apply(&mut session.vault).map_err(|e| e.to_string())?;
            Ok(ChatView::of(&session.vault))
        })
    }
}
