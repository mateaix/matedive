use dive_live::LiveKind;
use dive_model::ProviderKind;
use dive_protocol::Locale;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MAX_SETTINGS_BYTES: u64 = 64 * 1024;
#[cfg(target_os = "macos")]
const KEYCHAIN_SERVICE: &str = "dev.matedive.desktop";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretSlot {
    Provider,
    Stt,
    Live,
}

impl SecretSlot {
    #[cfg(target_os = "macos")]
    fn account_name(self) -> &'static str {
        match self {
            Self::Provider => "provider-api-key",
            Self::Stt => "stt-api-key",
            Self::Live => "live-api-key",
        }
    }
}

pub fn get_secret(slot: SecretSlot) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let bytes = security_framework::passwords::get_generic_password(
            KEYCHAIN_SERVICE,
            slot.account_name(),
        )
        .ok()?;
        let s = String::from_utf8(bytes).ok()?;
        if s.trim().is_empty() { None } else { Some(s) }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = slot;
        None
    }
}

pub fn set_secret(slot: SecretSlot, value: &str) -> Result<(), String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        security_framework::passwords::set_generic_password(
            KEYCHAIN_SERVICE,
            slot.account_name(),
            trimmed.as_bytes(),
        )
        .map_err(|e| format!("keychain write failed: {e}"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (slot, trimmed);
        Ok(())
    }
}

pub fn delete_secret(slot: SecretSlot) {
    #[cfg(target_os = "macos")]
    {
        let _ = security_framework::passwords::delete_generic_password(
            KEYCHAIN_SERVICE,
            slot.account_name(),
        );
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = slot;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedProvider {
    pub kind: ProviderKind,
    pub model: String,
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedStt {
    pub model: String,
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedLive {
    pub kind: LiveKind,
    pub model: String,
    pub url: Option<String>,
    pub voice: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedHotkeys {
    pub toggle_assistant: String,
    pub hold_to_talk: String,
    pub emergency_stop: String,
}

/// Non-secret persisted user settings. NEVER stores API keys, bearer/HMAC tokens,
/// or `drive_consent` (Drive consent always requires explicit per-session opt-in).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedSettings {
    pub locale: Option<Locale>,
    #[serde(default)]
    pub keep_local: bool,
    pub provider: Option<PersistedProvider>,
    pub stt: Option<PersistedStt>,
    pub live: Option<PersistedLive>,
    #[serde(default)]
    pub hotkeys: Option<PersistedHotkeys>,
}

pub fn data_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("MateDive"))
}

pub fn settings_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join("settings.json"))
}

pub fn audit_log_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join("audit.jsonl"))
}

pub fn app_notes_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join("app_notes.json"))
}

pub fn run_history_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join("run_history.json"))
}

pub fn load_settings() -> PersistedSettings {
    settings_path().map(|p| load_settings_from(&p)).unwrap_or_default()
}

pub fn save_settings(settings: &PersistedSettings) -> Result<(), String> {
    let path = settings_path().ok_or_else(|| "unable to resolve data directory".to_string())?;
    save_settings_to(&path, settings)
}

pub fn load_settings_from(path: &Path) -> PersistedSettings {
    use std::io::Read;
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let Ok(f) = opts.open(path) else {
        return PersistedSettings::default();
    };
    let Ok(meta) = f.metadata() else {
        return PersistedSettings::default();
    };
    if !meta.file_type().is_file() || meta.len() > MAX_SETTINGS_BYTES {
        return PersistedSettings::default();
    }
    let mut bytes = Vec::with_capacity(meta.len().min(MAX_SETTINGS_BYTES) as usize);
    if f.take(MAX_SETTINGS_BYTES + 1).read_to_end(&mut bytes).is_err()
        || bytes.len() as u64 > MAX_SETTINGS_BYTES
    {
        return PersistedSettings::default();
    }
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save_settings_to(path: &Path, settings: &PersistedSettings) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "settings path missing parent directory".to_string())?;
    std::fs::create_dir_all(parent).map_err(|e| format!("failed to create data dir: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let pmeta = std::fs::symlink_metadata(parent)
            .map_err(|e| format!("failed to inspect data dir: {e}"))?;
        if pmeta.file_type().is_symlink() || !pmeta.is_dir() {
            return Err("refusing to write settings inside symlink/non-directory".to_string());
        }
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("failed to secure data dir permissions: {e}"))?;
        if let Ok(meta) = std::fs::symlink_metadata(path)
            && meta.file_type().is_symlink()
        {
            return Err("refusing to overwrite symlink settings file".to_string());
        }
    }
    let data = serde_json::to_vec_pretty(settings)
        .map_err(|e| format!("failed to serialize settings: {e}"))?;
    if data.len() as u64 > MAX_SETTINGS_BYTES {
        return Err("settings payload exceeds maximum size".to_string());
    }
    let tmp = parent.join(format!(".settings-{}.tmp", uuid::Uuid::new_v4()));
    {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp).map_err(|e| format!("failed to create temp settings: {e}"))?;
        f.write_all(&data).map_err(|e| format!("failed to write temp settings: {e}"))?;
        f.sync_all().map_err(|e| format!("failed to sync temp settings: {e}"))?;
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("failed to commit settings atomically: {e}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_permissions_and_rejects_secrets_or_symlinks() {
        let dir = std::env::temp_dir().join(format!("matedive-storage-{}", uuid::Uuid::new_v4()));
        let path = dir.join("settings.json");

        let settings = PersistedSettings {
            locale: Some(Locale::ZhCn),
            keep_local: true,
            provider: Some(PersistedProvider {
                kind: ProviderKind::OpenaiCompat,
                model: "qwen2.5-vl".into(),
                base_url: Some("http://127.0.0.1:11434/v1".into()),
            }),
            stt: Some(PersistedStt { model: "whisper-1".into(), base_url: None }),
            live: Some(PersistedLive {
                kind: LiveKind::GeminiLive,
                model: "gemini-2.5-flash".into(),
                url: None,
                voice: None,
            }),
            hotkeys: Some(PersistedHotkeys {
                toggle_assistant: "Shift+Cmd+Space".into(),
                hold_to_talk: "Ctrl+Shift+M".into(),
                emergency_stop: "Alt+Shift+Esc".into(),
            }),
        };
        save_settings_to(&path, &settings).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("api_key"));
        assert!(!raw.contains("drive_consent"));
        assert!(!raw.contains("bearer_token"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        assert_eq!(load_settings_from(&path), settings);

        // Unknown field (e.g. injected api_key) must fall back to Default cleanly.
        std::fs::write(&path, r#"{"keep_local":true,"api_key":"leaked"}"#).unwrap();
        assert_eq!(load_settings_from(&path), PersistedSettings::default());

        // Symlink target must be rejected fail-closed.
        let sym = dir.join("sym.json");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&path, &sym).unwrap();
            assert!(save_settings_to(&sym, &settings).is_err());
            assert_eq!(load_settings_from(&sym), PersistedSettings::default());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
