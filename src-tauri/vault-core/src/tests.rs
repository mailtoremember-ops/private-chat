use super::*;

const PASSWORD: &str = "סיסמה-ארוכה-1";

/// Cheap parameters so the tests run fast. The app uses `KdfParams::default()`.
fn fast() -> KdfParams {
    KdfParams {
        m_cost_kib: 64,
        t_cost: 1,
        p_cost: 1,
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("vault-core-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
    fn file(&self) -> PathBuf {
        self.0.join("chat.vault")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn names() -> [String; 2] {
    ["דוד".into(), "שרה".into()]
}

fn new_vault(dir: &TempDir) -> Vault {
    Vault::create_with(&dir.file(), PASSWORD, names(), fast()).unwrap()
}

#[test]
fn round_trip_send_reply_edit_delete() {
    let dir = TempDir::new("round-trip");
    let mut vault = new_vault(&dir);
    vault.send(0, "  שלום  ", None).unwrap();
    vault.send(1, "מה נשמע?", Some(1)).unwrap();
    vault.edit(1, "שלום לך").unwrap();

    let mut vault = Vault::open(&dir.file(), PASSWORD).unwrap();
    assert_eq!(vault.chat().names, names());
    assert_eq!(vault.chat().messages[0].text, "שלום לך");
    assert!(vault.chat().messages[0].edited);
    assert_eq!(vault.chat().messages[1].reply_to, Some(1));

    vault.delete(1).unwrap();
    let vault = Vault::open(&dir.file(), PASSWORD).unwrap();
    assert_eq!(vault.chat().messages.len(), 1);
    assert_eq!(vault.chat().messages[0].id, 2);
}

#[test]
fn ids_are_not_reused_after_delete() {
    let dir = TempDir::new("ids");
    let mut vault = new_vault(&dir);
    vault.send(0, "א", None).unwrap();
    vault.delete(1).unwrap();
    vault.send(0, "ב", None).unwrap();
    assert_eq!(vault.chat().messages[0].id, 2);
}

#[test]
fn wrong_password_is_rejected() {
    let dir = TempDir::new("password");
    new_vault(&dir);
    assert!(matches!(
        Vault::open(&dir.file(), "סיסמה-אחרת-1"),
        Err(Error::WrongPassword)
    ));
}

#[test]
fn nothing_is_readable_in_the_file() {
    let dir = TempDir::new("plaintext");
    let mut vault = new_vault(&dir);
    vault.send(0, "secret-text-marker", None).unwrap();
    let bytes = fs::read(dir.file()).unwrap();
    for needle in ["secret-text-marker", "דוד", "שרה", "messages"] {
        assert!(!bytes.windows(needle.len()).any(|w| w == needle.as_bytes()));
    }
    assert!(!dir.0.join("chat.vault.tmp").exists());
}

#[test]
fn any_modified_byte_is_detected() {
    let dir = TempDir::new("tamper");
    new_vault(&dir);
    let original = fs::read(dir.file()).unwrap();
    for i in [0, 4, 9, 17, HEADER_LEN - 1, HEADER_LEN, original.len() - 1] {
        let mut bytes = original.clone();
        bytes[i] ^= 1;
        fs::write(dir.file(), &bytes).unwrap();
        assert!(Vault::open(&dir.file(), PASSWORD).is_err(), "byte {i}");
    }
}

#[test]
fn every_write_uses_a_new_nonce() {
    let dir = TempDir::new("nonce");
    let mut vault = new_vault(&dir);
    let first = fs::read(dir.file()).unwrap();
    vault.send(0, "א", None).unwrap();
    let second = fs::read(dir.file()).unwrap();
    assert_ne!(first[HEADER_LEN - NONCE_LEN..HEADER_LEN], second[HEADER_LEN - NONCE_LEN..HEADER_LEN]);
}

#[test]
fn invalid_input_is_rejected_and_existing_file_is_kept() {
    let dir = TempDir::new("invalid");
    let create = |password: &str, n: [String; 2]| Vault::create_with(&dir.file(), password, n, fast());
    assert!(create("", names()).is_err());
    assert!(create(PASSWORD, ["דוד".into(), " ".into()]).is_err());
    assert!(create(PASSWORD, ["דוד".into(), "דוד".into()]).is_err());

    let mut vault = new_vault(&dir);
    assert!(matches!(create(PASSWORD, names()), Err(Error::AlreadyExists)));
    assert!(vault.send(2, "א", None).is_err());
    assert!(vault.send(0, "   ", None).is_err());
    assert!(vault.send(0, "א", Some(99)).is_err());
    assert!(vault.edit(99, "א").is_err());
    assert!(vault.delete(99).is_err());
    assert!(vault.chat().messages.is_empty());
}

#[test]
fn names_and_colors_can_be_changed() {
    let dir = TempDir::new("profile");
    let mut vault = new_vault(&dir);
    assert_eq!(vault.chat().colors, [0, 1]);
    vault.set_profile([" אבא ".into(), "אמא".into()], [2, 3]).unwrap();
    assert!(vault.set_profile(names(), [4, 4]).is_err());
    assert!(vault.set_profile(names(), [0, COLOR_COUNT]).is_err());
    assert!(vault.set_profile(["א".into(), "א".into()], [0, 1]).is_err());

    let vault = Vault::open(&dir.file(), PASSWORD).unwrap();
    assert_eq!(vault.chat().names, ["אבא".to_string(), "אמא".to_string()]);
    assert_eq!(vault.chat().colors, [2, 3]);
}

#[test]
fn password_can_be_changed() {
    let dir = TempDir::new("change-password");
    let mut vault = new_vault(&dir);
    vault.send(0, "א", None).unwrap();
    assert!(vault.change_password("wrong-password", "new-password-1").is_err());
    assert!(vault.change_password(PASSWORD, "").is_err());
    vault.change_password(PASSWORD, "new-password-1").unwrap();
    vault.send(0, "ב", None).unwrap();

    assert!(Vault::open(&dir.file(), PASSWORD).is_err());
    let vault = Vault::open(&dir.file(), "new-password-1").unwrap();
    assert_eq!(vault.chat().messages.len(), 2);
}

#[test]
fn files_from_version_1_0_still_load() {
    let json = r#"{"names":["a","b"],"messages":[],"nextId":1}"#;
    let chat: Chat = serde_json::from_str(json).unwrap();
    assert_eq!(chat.colors, [0, 1]);
}

#[test]
fn a_one_character_password_is_allowed() {
    let dir = TempDir::new("short-password");
    Vault::create_with(&dir.file(), "1", names(), fast()).unwrap();
    assert!(Vault::open(&dir.file(), "1").is_ok());
}

#[test]
fn chat_can_be_cleared() {
    let dir = TempDir::new("clear");
    let mut vault = new_vault(&dir);
    vault.send(0, "א", None).unwrap();
    vault.send(1, "ב", Some(1)).unwrap();
    vault.clear().unwrap();
    vault.send(0, "ג", None).unwrap();

    let vault = Vault::open(&dir.file(), PASSWORD).unwrap();
    assert_eq!(vault.chat().messages.len(), 1);
    assert_eq!(vault.chat().messages[0].id, 3);
    assert_eq!(vault.chat().names, names());
}
