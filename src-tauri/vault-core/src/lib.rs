//! Encrypted chat file. No UI and no Tauri here, so it can be tested on its own.
//!
//! File layout (integers are little endian):
//!   magic "CVLT" | version u8 | m_cost u32 | t_cost u32 | p_cost u32
//!   | salt [16] | nonce [24] | XChaCha20-Poly1305 ciphertext + tag
//! Everything before the ciphertext is authenticated as associated data.

use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

const MAGIC: &[u8; 4] = b"CVLT";
const FORMAT_VERSION: u8 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
const HEADER_LEN: usize = 4 + 1 + 4 * 3 + SALT_LEN + NONCE_LEN;

pub const MAX_NAME_CHARS: usize = 20;
pub const MAX_MESSAGE_CHARS: usize = 10_000;
/// Number of colors in the UI palette (`COLORS` in ui/app.js).
pub const COLOR_COUNT: u8 = 8;

#[derive(Debug)]
pub enum Error {
    /// Wrong password and a tampered file are indistinguishable by design.
    WrongPassword,
    Corrupt,
    AlreadyExists,
    Invalid(&'static str),
    NotFound,
    Io(std::io::Error),
    Crypto,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::WrongPassword => f.write_str("הסיסמה שגויה, או שקובץ השיחה פגום"),
            Error::Corrupt => f.write_str("קובץ השיחה פגום או מגרסה לא מוכרת"),
            Error::AlreadyExists => f.write_str("כבר קיימת שיחה במחשב הזה"),
            Error::Invalid(reason) => f.write_str(reason),
            Error::NotFound => f.write_str("ההודעה לא נמצאה"),
            Error::Io(e) => write!(f, "שגיאה בגישה לקובץ: {e}"),
            Error::Crypto => f.write_str("שגיאת הצפנה"),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct KdfParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Default for KdfParams {
    fn default() -> Self {
        KdfParams {
            m_cost_kib: 64 * 1024,
            t_cost: 3,
            p_cost: 1,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: u64,
    /// 0 or 1, index into the names.
    pub sender: u8,
    pub text: String,
    pub edited: bool,
    pub reply_to: Option<u64>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub names: [String; 2],
    /// Palette index per writer. Files from version 1.0 have no such field.
    #[serde(default = "default_colors")]
    pub colors: [u8; 2],
    pub messages: Vec<Message>,
    next_id: u64,
}

fn default_colors() -> [u8; 2] {
    [0, 1]
}

impl Drop for Chat {
    fn drop(&mut self) {
        for name in &mut self.names {
            name.zeroize();
        }
        for message in &mut self.messages {
            message.text.zeroize();
        }
    }
}

/// An open (decrypted) chat. Dropping it wipes the key and the content.
pub struct Vault {
    path: PathBuf,
    key: Zeroizing<[u8; 32]>,
    salt: [u8; SALT_LEN],
    params: KdfParams,
    chat: Chat,
}

impl Vault {
    pub fn create(path: &Path, password: &str, names: [String; 2]) -> Result<Self, Error> {
        Self::create_with(path, password, names, KdfParams::default())
    }

    fn create_with(
        path: &Path,
        password: &str,
        names: [String; 2],
        params: KdfParams,
    ) -> Result<Self, Error> {
        if path.exists() {
            return Err(Error::AlreadyExists);
        }
        check_password(password)?;
        let names = clean_names(names)?;

        let mut salt = [0u8; SALT_LEN];
        getrandom::getrandom(&mut salt).map_err(|_| Error::Crypto)?;
        let vault = Vault {
            path: path.to_path_buf(),
            key: derive_key(password, &salt, params)?,
            salt,
            params,
            chat: Chat {
                names,
                colors: default_colors(),
                messages: Vec::new(),
                next_id: 1,
            },
        };
        vault.write(&vault.chat)?;
        Ok(vault)
    }

    pub fn open(path: &Path, password: &str) -> Result<Self, Error> {
        let bytes = fs::read(path)?;
        if bytes.len() < HEADER_LEN || &bytes[..4] != MAGIC || bytes[4] != FORMAT_VERSION {
            return Err(Error::Corrupt);
        }
        let u32_at = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        let params = KdfParams {
            m_cost_kib: u32_at(5),
            t_cost: u32_at(9),
            p_cost: u32_at(13),
        };
        // The header is read before it can be authenticated: bound the cost.
        if params.m_cost_kib > 1024 * 1024 || params.t_cost > 10 || params.p_cost > 4 {
            return Err(Error::Corrupt);
        }
        let salt: [u8; SALT_LEN] = bytes[17..17 + SALT_LEN].try_into().unwrap();
        let nonce = &bytes[17 + SALT_LEN..HEADER_LEN];

        let key = derive_key(password, &salt, params)?;
        let cipher = XChaCha20Poly1305::new_from_slice(key.as_slice()).map_err(|_| Error::Crypto)?;
        let plain = Zeroizing::new(
            cipher
                .decrypt(
                    XNonce::from_slice(nonce),
                    Payload {
                        msg: &bytes[HEADER_LEN..],
                        aad: &bytes[..HEADER_LEN],
                    },
                )
                .map_err(|_| Error::WrongPassword)?,
        );
        let chat: Chat = serde_json::from_slice(&plain).map_err(|_| Error::Corrupt)?;

        Ok(Vault {
            path: path.to_path_buf(),
            key,
            salt,
            params,
            chat,
        })
    }

    pub fn chat(&self) -> &Chat {
        &self.chat
    }

    pub fn send(&mut self, sender: u8, text: &str, reply_to: Option<u64>) -> Result<(), Error> {
        if sender > 1 {
            return Err(Error::Invalid("כותב לא מוכר"));
        }
        let text = clean_text(text)?;
        self.change(|chat| {
            if let Some(id) = reply_to {
                find(chat, id)?;
            }
            chat.messages.push(Message {
                id: chat.next_id,
                sender,
                text,
                edited: false,
                reply_to,
            });
            chat.next_id += 1;
            Ok(())
        })
    }

    pub fn edit(&mut self, id: u64, text: &str) -> Result<(), Error> {
        let text = clean_text(text)?;
        self.change(|chat| {
            let index = find(chat, id)?;
            let message = &mut chat.messages[index];
            if message.text != text {
                message.text.zeroize();
                message.text = text;
                message.edited = true;
            }
            Ok(())
        })
    }

    /// Removes the message for good. Replies keep only the dangling id,
    /// never a copy of the deleted text.
    pub fn delete(&mut self, id: u64) -> Result<(), Error> {
        self.change(|chat| {
            let index = find(chat, id)?;
            chat.messages.remove(index).text.zeroize();
            Ok(())
        })
    }

    /// Removes every message for good. Names, colors and password stay.
    /// Ids keep counting, so an id is never reused.
    pub fn clear(&mut self) -> Result<(), Error> {
        self.change(|chat| {
            for message in &mut chat.messages {
                message.text.zeroize();
            }
            chat.messages.clear();
            Ok(())
        })
    }

    pub fn set_profile(&mut self, names: [String; 2], colors: [u8; 2]) -> Result<(), Error> {
        let names = clean_names(names)?;
        if colors.iter().any(|&c| c >= COLOR_COUNT) || colors[0] == colors[1] {
            return Err(Error::Invalid("יש לבחור שני צבעים שונים"));
        }
        self.change(|chat| {
            chat.names = names;
            chat.colors = colors;
            Ok(())
        })
    }

    /// Re-encrypts the file with a key from the new password and a new salt.
    pub fn change_password(&mut self, current: &str, new: &str) -> Result<(), Error> {
        if *derive_key(current, &self.salt, self.params)? != *self.key {
            return Err(Error::Invalid("הסיסמה הנוכחית שגויה"));
        }
        check_password(new)?;

        let mut salt = [0u8; SALT_LEN];
        getrandom::getrandom(&mut salt).map_err(|_| Error::Crypto)?;
        let key = derive_key(new, &salt, self.params)?;

        let old_salt = std::mem::replace(&mut self.salt, salt);
        let old_key = std::mem::replace(&mut self.key, key);
        let written = self.write(&self.chat);
        if written.is_err() {
            self.salt = old_salt;
            self.key = old_key;
        }
        written
    }

    /// Memory is updated only after the file was written successfully.
    fn change(&mut self, apply: impl FnOnce(&mut Chat) -> Result<(), Error>) -> Result<(), Error> {
        let mut next = self.chat.clone();
        apply(&mut next)?;
        self.write(&next)?;
        self.chat = next;
        Ok(())
    }

    /// Atomic write: temporary file, flush to disk, then rename over the old one.
    fn write(&self, chat: &Chat) -> Result<(), Error> {
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::getrandom(&mut nonce).map_err(|_| Error::Crypto)?;

        let mut out = Vec::with_capacity(HEADER_LEN);
        out.extend_from_slice(MAGIC);
        out.push(FORMAT_VERSION);
        for value in [self.params.m_cost_kib, self.params.t_cost, self.params.p_cost] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&self.salt);
        out.extend_from_slice(&nonce);

        let plain = Zeroizing::new(serde_json::to_vec(chat).map_err(|_| Error::Crypto)?);
        let cipher =
            XChaCha20Poly1305::new_from_slice(self.key.as_slice()).map_err(|_| Error::Crypto)?;
        let sealed = cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &plain,
                    aad: &out,
                },
            )
            .map_err(|_| Error::Crypto)?;
        out.extend_from_slice(&sealed);

        let tmp = self.path.with_extension("vault.tmp");
        let mut file = fs::File::create(&tmp)?;
        file.write_all(&out)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

fn derive_key(
    password: &str,
    salt: &[u8],
    params: KdfParams,
) -> Result<Zeroizing<[u8; 32]>, Error> {
    let params = Params::new(params.m_cost_kib, params.t_cost, params.p_cost, Some(32))
        .map_err(|_| Error::Corrupt)?;
    let mut key = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, key.as_mut_slice())
        .map_err(|_| Error::Crypto)?;
    Ok(key)
}

fn find(chat: &Chat, id: u64) -> Result<usize, Error> {
    chat.messages
        .iter()
        .position(|m| m.id == id)
        .ok_or(Error::NotFound)
}

/// The users choose the length. Only an empty password is refused.
fn check_password(password: &str) -> Result<(), Error> {
    if password.is_empty() {
        return Err(Error::Invalid("יש להזין סיסמה"));
    }
    Ok(())
}

fn clean_names(names: [String; 2]) -> Result<[String; 2], Error> {
    let names = names.map(|n| n.trim().to_string());
    if names
        .iter()
        .any(|n| n.is_empty() || n.chars().count() > MAX_NAME_CHARS)
    {
        return Err(Error::Invalid("יש להזין שני שמות, עד 20 תווים כל אחד"));
    }
    if names[0] == names[1] {
        return Err(Error::Invalid("שני השמות חייבים להיות שונים"));
    }
    Ok(names)
}

fn clean_text(text: &str) -> Result<String, Error> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Error::Invalid("אי אפשר לשלוח הודעה ריקה"));
    }
    if text.chars().count() > MAX_MESSAGE_CHARS {
        return Err(Error::Invalid("ההודעה ארוכה מדי"));
    }
    Ok(text.to_string())
}

#[cfg(test)]
mod tests;
