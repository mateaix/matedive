use dive_live::LiveKind;
use dive_model::{
    ModelRoutes, ProviderKind, ProviderProfile, RoleRoute, SecretSource,
    default_env_var_for_profile, explicit_env_var_for_profile, find_preset, matches_trusted_origin,
    validate_credential_name,
};
use dive_protocol::Locale;
#[cfg(any(not(target_os = "macos"), test))]
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
#[cfg(any(not(target_os = "macos"), test))]
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_SETTINGS_BYTES: u64 = 64 * 1024;
#[cfg(any(not(target_os = "macos"), test))]
const MAX_CREDS_BYTES: usize = 64 * 1024;
#[cfg(target_os = "macos")]
const KEYCHAIN_SERVICE: &str = "dev.matedive.desktop";
#[cfg(any(not(target_os = "macos"), test))]
static CRED_FILE_LOCK: Mutex<()> = Mutex::new(());

pub const LEGACY_CRED_PROVIDER: &str = "legacy-provider";
pub const LEGACY_CRED_STT: &str = "legacy-stt";
pub const LEGACY_CRED_LIVE: &str = "legacy-live";

/// Cross-platform private JSON credential map backed by `dive_safety::private_fs`.
/// Used on Windows/Linux for persistent API keys (avoiding silent key loss) and unit-tested
/// on every platform. Serializes RMW mutations via `CRED_FILE_LOCK` and fails closed on
/// read/parse errors so corrupt or transiently locked files are never wiped.
#[cfg(any(not(target_os = "macos"), test))]
#[derive(Debug, Clone)]
pub struct PrivateCredentialFile {
    path: PathBuf,
}

#[cfg(any(not(target_os = "macos"), test))]
impl PrivateCredentialFile {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    fn try_load_map(&self) -> Result<BTreeMap<String, String>, String> {
        let Some(bytes) =
            dive_safety::private_fs::read_bounded_private(&self.path, MAX_CREDS_BYTES)?
        else {
            return Ok(BTreeMap::new());
        };
        serde_json::from_slice(&bytes)
            .map_err(|_| "credentials file is corrupt; refusing to overwrite".to_string())
    }

    fn save_map(&self, map: &BTreeMap<String, String>) -> Result<(), String> {
        let data = serde_json::to_vec_pretty(map)
            .map_err(|e| format!("failed to serialize credentials: {e}"))?;
        dive_safety::private_fs::write_atomic_private(&self.path, &data, MAX_CREDS_BYTES)
    }

    pub fn get(&self, key: &str) -> Option<String> {
        let _guard = CRED_FILE_LOCK.lock();
        let map = self.try_load_map().ok()?;
        map.get(key).filter(|v| !v.trim().is_empty()).cloned()
    }

    pub fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let _guard = CRED_FILE_LOCK.lock();
        let mut map = self.try_load_map()?;
        map.insert(key.to_string(), trimmed.to_string());
        self.save_map(&map)
    }

    pub fn delete(&self, key: &str) -> Result<(), String> {
        let _guard = CRED_FILE_LOCK.lock();
        let mut map = self.try_load_map()?;
        if map.remove(key).is_some() {
            self.save_map(&map)?;
        }
        Ok(())
    }
}

#[cfg(not(target_os = "macos"))]
pub fn credentials_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join("credentials.json"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretSlot {
    Provider,
    Stt,
    Live,
}

impl SecretSlot {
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
    #[cfg(target_os = "windows")]
    {
        let account = slot.account_name();
        if let Some(val) = dive_windows::cred_get(account) {
            return Some(val);
        }
        // Seamless one-time migration from legacy plaintext `credentials.json`.
        let path = credentials_path()?;
        let store = PrivateCredentialFile::new(path);
        let legacy = store.get(account)?;
        if dive_windows::cred_set(account, &legacy).is_ok() {
            let _ = store.delete(account);
        }
        Some(legacy)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        credentials_path().and_then(|p| PrivateCredentialFile::new(p).get(slot.account_name()))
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
    #[cfg(target_os = "windows")]
    {
        let account = slot.account_name();
        dive_windows::cred_set(account, trimmed)?;
        if let Some(p) = credentials_path() {
            let _ = PrivateCredentialFile::new(p).delete(account);
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let path =
            credentials_path().ok_or_else(|| "unable to resolve data directory".to_string())?;
        PrivateCredentialFile::new(path).set(slot.account_name(), trimmed)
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
    #[cfg(target_os = "windows")]
    {
        let account = slot.account_name();
        dive_windows::cred_delete(account);
        if let Some(p) = credentials_path() {
            let _ = PrivateCredentialFile::new(p).delete(account);
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Some(p) = credentials_path() {
            let _ = PrivateCredentialFile::new(p).delete(slot.account_name());
        }
    }
}

fn legacy_slot_for_name(name: &str) -> Option<SecretSlot> {
    match name {
        LEGACY_CRED_PROVIDER => Some(SecretSlot::Provider),
        LEGACY_CRED_STT => Some(SecretSlot::Stt),
        LEGACY_CRED_LIVE => Some(SecretSlot::Live),
        _ => None,
    }
}

pub fn get_named_secret(name: &str) -> Option<String> {
    validate_credential_name(name).ok()?;
    if let Some(slot) = legacy_slot_for_name(name) {
        return get_secret(slot);
    }
    #[cfg(target_os = "macos")]
    {
        let account = format!("cred:{name}");
        let bytes =
            security_framework::passwords::get_generic_password(KEYCHAIN_SERVICE, &account).ok()?;
        let s = String::from_utf8(bytes).ok()?;
        if s.trim().is_empty() { None } else { Some(s) }
    }
    #[cfg(target_os = "windows")]
    {
        let key = format!("cred:{name}");
        if let Some(val) = dive_windows::cred_get(&key) {
            return Some(val);
        }
        let path = credentials_path()?;
        let store = PrivateCredentialFile::new(path);
        let legacy = store.get(&key)?;
        if dive_windows::cred_set(&key, &legacy).is_ok() {
            let _ = store.delete(&key);
        }
        Some(legacy)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let key = format!("cred:{name}");
        credentials_path().and_then(|p| PrivateCredentialFile::new(p).get(&key))
    }
}

pub fn set_named_secret(name: &str, value: &str) -> Result<(), String> {
    validate_credential_name(name)?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if let Some(slot) = legacy_slot_for_name(name) {
        return set_secret(slot, trimmed);
    }
    #[cfg(target_os = "macos")]
    {
        let account = format!("cred:{name}");
        security_framework::passwords::set_generic_password(
            KEYCHAIN_SERVICE,
            &account,
            trimmed.as_bytes(),
        )
        .map_err(|e| format!("keychain write failed: {e}"))
    }
    #[cfg(target_os = "windows")]
    {
        let key = format!("cred:{name}");
        dive_windows::cred_set(&key, trimmed)?;
        if let Some(p) = credentials_path() {
            let _ = PrivateCredentialFile::new(p).delete(&key);
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let key = format!("cred:{name}");
        let path =
            credentials_path().ok_or_else(|| "unable to resolve data directory".to_string())?;
        PrivateCredentialFile::new(path).set(&key, trimmed)
    }
}

pub fn delete_named_secret(name: &str) {
    if validate_credential_name(name).is_err() {
        return;
    }
    if let Some(slot) = legacy_slot_for_name(name) {
        delete_secret(slot);
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let account = format!("cred:{name}");
        let _ = security_framework::passwords::delete_generic_password(KEYCHAIN_SERVICE, &account);
    }
    #[cfg(target_os = "windows")]
    {
        let key = format!("cred:{name}");
        dive_windows::cred_delete(&key);
        if let Some(p) = credentials_path() {
            let _ = PrivateCredentialFile::new(p).delete(&key);
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let key = format!("cred:{name}");
        if let Some(p) = credentials_path() {
            let _ = PrivateCredentialFile::new(p).delete(&key);
        }
    }
}

/// Resolves a profile's API key strictly in order:
/// 1. Explicit `profile.api_key_env` (`EnvVar`)
/// 2. Named OS Keychain / private credential file (`Keychain` | `PrivateFile`)
/// 3. Origin-guarded implicit preset default env var (`EnvVar`)
/// 4. Loopback endpoint (`Keyless`)
/// 5. Otherwise (`Missing`)
pub fn resolve_profile_secret(profile: &ProviderProfile) -> (Option<String>, SecretSource) {
    if profile.kind == ProviderKind::Cli {
        return (None, SecretSource::Keyless);
    }
    if let Some(explicit_env) = explicit_env_var_for_profile(profile)
        && let Ok(val) = std::env::var(&explicit_env)
        && !val.trim().is_empty()
    {
        return (Some(val.trim().to_string()), SecretSource::EnvVar);
    }
    if let Some(cred) = profile.credential_name.as_deref()
        && let Some(val) = get_named_secret(cred)
    {
        let src = if cfg!(any(target_os = "macos", target_os = "windows")) {
            SecretSource::Keychain
        } else {
            SecretSource::PrivateFile
        };
        return (Some(val), src);
    }
    if let Some(env_var) = default_env_var_for_profile(profile)
        && let Ok(val) = std::env::var(&env_var)
        && !val.trim().is_empty()
    {
        return (Some(val.trim().to_string()), SecretSource::EnvVar);
    }
    if profile.is_loopback() {
        return (None, SecretSource::Keyless);
    }
    (None, SecretSource::Missing)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CursorSpeedPreset {
    Slow,
    #[default]
    Normal,
    Fast,
}

impl CursorSpeedPreset {
    pub fn multiplier(self) -> f64 {
        match self {
            Self::Slow => 0.55,
            Self::Normal => 1.0,
            Self::Fast => 1.6,
        }
    }

    pub fn settle_delay(self) -> std::time::Duration {
        match self {
            Self::Slow => std::time::Duration::from_millis(220),
            Self::Normal => std::time::Duration::from_millis(120),
            Self::Fast => std::time::Duration::from_millis(60),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ModelSpeedPreset {
    Fast,
    #[default]
    Default,
    Detailed,
}

impl ModelSpeedPreset {
    pub fn tuning_override(self) -> Option<dive_model::TuningProfile> {
        match self {
            Self::Fast => Some(dive_model::TuningProfile::Fast),
            Self::Default => None,
            Self::Detailed => Some(dive_model::TuningProfile::Detailed),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TypeWhileWorkingMode {
    #[default]
    Automatic,
    Pause,
}

impl TypeWhileWorkingMode {
    pub fn is_automatic(self) -> bool {
        matches!(self, Self::Automatic)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PointerTolerancePreset {
    #[default]
    Standard,
    Sensitive,
    Assistive,
}

impl PointerTolerancePreset {
    pub fn into_safety(self) -> dive_safety::PointerTolerance {
        match self {
            Self::Standard => dive_safety::PointerTolerance::Standard,
            Self::Sensitive => dive_safety::PointerTolerance::Sensitive,
            Self::Assistive => dive_safety::PointerTolerance::Assistive,
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_bare_modifier_summon() -> String {
    if cfg!(target_os = "macos") { "double-option".to_string() } else { "off".to_string() }
}

pub const DEFAULT_MODEL_SCAN_INTERVAL_MINS: u32 = 60;
pub const ALLOWED_MODEL_SCAN_INTERVALS: [u32; 5] = [0, 30, 60, 360, 1440];
const MAX_DISCOVERY_CACHE_BYTES: usize = 128 * 1024;

fn default_model_scan_interval_mins() -> u32 {
    DEFAULT_MODEL_SCAN_INTERVAL_MINS
}

pub fn validate_model_scan_interval(mins: u32) -> Result<u32, String> {
    if ALLOWED_MODEL_SCAN_INTERVALS.contains(&mins) {
        Ok(mins)
    } else {
        Err("scan interval must be one of 0, 30, 60, 360, or 1440 minutes".to_string())
    }
}

/// Non-secret persisted user settings. NEVER stores API keys, bearer/HMAC tokens,
/// or `drive_consent` (Drive consent always requires explicit per-session opt-in).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    #[serde(default)]
    pub providers: Vec<ProviderProfile>,
    #[serde(default)]
    pub routes: ModelRoutes,
    #[serde(default)]
    pub max_budget_micro_usd: Option<u64>,
    #[serde(default)]
    pub cursor_speed: CursorSpeedPreset,
    #[serde(default)]
    pub model_speed: ModelSpeedPreset,
    #[serde(default)]
    pub type_while_working: TypeWhileWorkingMode,
    #[serde(default)]
    pub pointer_tolerance: PointerTolerancePreset,
    #[serde(default = "default_bare_modifier_summon")]
    pub bare_modifier_summon: String,
    #[serde(default = "default_true")]
    pub sound_cues_enabled: bool,
    #[serde(default)]
    pub custom_instructions: String,
    #[serde(default = "default_model_scan_interval_mins")]
    pub model_scan_interval_mins: u32,
}

impl Default for PersistedSettings {
    fn default() -> Self {
        Self {
            locale: None,
            keep_local: false,
            provider: None,
            stt: None,
            live: None,
            hotkeys: None,
            providers: Vec::new(),
            routes: ModelRoutes::default(),
            max_budget_micro_usd: None,
            cursor_speed: CursorSpeedPreset::default(),
            model_speed: ModelSpeedPreset::default(),
            type_while_working: TypeWhileWorkingMode::default(),
            pointer_tolerance: PointerTolerancePreset::default(),
            bare_modifier_summon: default_bare_modifier_summon(),
            sound_cues_enabled: default_true(),
            custom_instructions: String::new(),
            model_scan_interval_mins: default_model_scan_interval_mins(),
        }
    }
}

impl PersistedSettings {
    /// One-time non-destructive migration from legacy single-slot `provider`/`stt`/`live`
    /// fields into multi-provider `providers` + `routes` while preserving existing Keychain
    /// / credential slots (`legacy-provider`, `legacy-stt`, `legacy-live`).
    pub fn migrate_legacy_if_needed(&mut self) -> bool {
        if !self.providers.is_empty() {
            return false;
        }
        let mut migrated = false;
        if let Some(pp) = &self.provider {
            let preset_id = match pp.kind {
                ProviderKind::Openai => Some("openai"),
                ProviderKind::Anthropic => Some("anthropic"),
                ProviderKind::Gemini => Some("gemini"),
                ProviderKind::OpenaiCompat | ProviderKind::Cli => None,
            }
            .map(str::to_string);
            let effective_base = pp
                .base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| pp.kind.default_base_url());
            let is_local = dive_model::is_loopback_base_url(effective_base);
            let name = preset_id
                .as_deref()
                .and_then(find_preset)
                .map(|p| p.name.to_string())
                .unwrap_or_else(|| pp.kind.as_str().to_string());
            self.providers.push(ProviderProfile {
                id: "legacy-brain".to_string(),
                name,
                preset_id,
                kind: pp.kind,
                base_url: pp.base_url.clone(),
                default_model: pp.model.clone(),
                models: vec![pp.model.clone()],
                credential_name: Some(LEGACY_CRED_PROVIDER.to_string()),
                api_key_env: None,
                is_local,
                coordinate_space: None,
                tuning: dive_model::TuningProfile::default(),
                vision_max_edge: None,
                prompt_caching: None,
                timeout_secs: None,
            });
            self.routes.brain = RoleRoute::Profile {
                provider_id: "legacy-brain".to_string(),
                model: Some(pp.model.clone()),
            };
            migrated = true;
        }
        if let Some(ps) = &self.stt {
            let clean_url = ps.base_url.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let is_trusted_openai =
                clean_url.is_none_or(|u| matches_trusted_origin(u, "https://api.openai.com/v1"));
            let kind =
                if is_trusted_openai { ProviderKind::Openai } else { ProviderKind::OpenaiCompat };
            let is_local = clean_url.is_some_and(dive_model::is_loopback_base_url);
            self.providers.push(ProviderProfile {
                id: "legacy-stt".to_string(),
                name: "Legacy STT".to_string(),
                preset_id: is_trusted_openai.then(|| "openai".to_string()),
                kind,
                base_url: ps.base_url.clone(),
                default_model: ps.model.clone(),
                models: vec![ps.model.clone()],
                credential_name: Some(LEGACY_CRED_STT.to_string()),
                api_key_env: None,
                is_local,
                coordinate_space: None,
                tuning: dive_model::TuningProfile::default(),
                vision_max_edge: None,
                prompt_caching: None,
                timeout_secs: None,
            });
            self.routes.stt = RoleRoute::Profile {
                provider_id: "legacy-stt".to_string(),
                model: Some(ps.model.clone()),
            };
            migrated = true;
        }
        if let Some(pl) = &self.live {
            let clean_url = pl.url.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let (kind, preset_id, name, base_url, is_local) = match (pl.kind, clean_url) {
                (LiveKind::GeminiLive, None) => (
                    ProviderKind::Gemini,
                    Some("gemini".to_string()),
                    "Gemini Live".to_string(),
                    Some("https://generativelanguage.googleapis.com".to_string()),
                    false,
                ),
                (LiveKind::OpenaiRealtime, None) => (
                    ProviderKind::Openai,
                    Some("openai".to_string()),
                    "OpenAI Realtime".to_string(),
                    Some("https://api.openai.com/v1".to_string()),
                    false,
                ),
                (LiveKind::GeminiLive, Some(u))
                    if matches_trusted_origin(u, "https://generativelanguage.googleapis.com")
                        || matches_trusted_origin(u, "wss://generativelanguage.googleapis.com") =>
                {
                    (
                        ProviderKind::Gemini,
                        Some("gemini".to_string()),
                        "Gemini Live".to_string(),
                        Some(u.to_string()),
                        false,
                    )
                }
                (LiveKind::OpenaiRealtime, Some(u))
                    if matches_trusted_origin(u, "https://api.openai.com/v1")
                        || matches_trusted_origin(u, "wss://api.openai.com/v1/realtime") =>
                {
                    (
                        ProviderKind::Openai,
                        Some("openai".to_string()),
                        "OpenAI Realtime".to_string(),
                        Some(u.to_string()),
                        false,
                    )
                }
                (live_kind, Some(u)) => (
                    ProviderKind::OpenaiCompat,
                    None,
                    match live_kind {
                        LiveKind::GeminiLive => "Gemini Live (Custom)".to_string(),
                        LiveKind::OpenaiRealtime => "OpenAI Realtime (Custom)".to_string(),
                    },
                    Some(u.to_string()),
                    dive_model::is_loopback_base_url(u),
                ),
            };
            self.providers.push(ProviderProfile {
                id: "legacy-live".to_string(),
                name,
                preset_id,
                kind,
                base_url,
                default_model: pl.model.clone(),
                models: vec![pl.model.clone()],
                credential_name: Some(LEGACY_CRED_LIVE.to_string()),
                api_key_env: None,
                is_local,
                coordinate_space: None,
                tuning: dive_model::TuningProfile::default(),
                vision_max_edge: None,
                prompt_caching: None,
                timeout_secs: None,
            });
            self.routes.live = RoleRoute::Profile {
                provider_id: "legacy-live".to_string(),
                model: Some(pl.model.clone()),
            };
            migrated = true;
        }
        migrated
    }
}

pub fn data_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("MateDive"))
}

pub fn settings_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join("settings.json"))
}

pub fn discovery_cache_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join("discovery-cache.json"))
}

pub fn load_discovery_cache<T: serde::de::DeserializeOwned>() -> Option<T> {
    let path = discovery_cache_path()?;
    load_discovery_cache_from(&path)
}

pub fn save_discovery_cache<T: Serialize>(report: &T) -> Result<(), String> {
    let path =
        discovery_cache_path().ok_or_else(|| "unable to resolve data directory".to_string())?;
    save_discovery_cache_to(&path, report)
}

pub fn load_discovery_cache_from<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let Ok(Some(bytes)) =
        dive_safety::private_fs::read_bounded_private(path, MAX_DISCOVERY_CACHE_BYTES)
    else {
        return None;
    };
    serde_json::from_slice(&bytes).ok()
}

pub fn save_discovery_cache_to<T: Serialize>(path: &Path, report: &T) -> Result<(), String> {
    let data = serde_json::to_vec_pretty(report)
        .map_err(|e| format!("failed to serialize discovery cache: {e}"))?;
    dive_safety::private_fs::write_atomic_private(path, &data, MAX_DISCOVERY_CACHE_BYTES)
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

/// Directory for crash-safe `HeldJournal` records.
pub fn held_journal_dir() -> Option<PathBuf> {
    data_dir().map(|d| d.join("held_journal"))
}

pub fn load_settings() -> PersistedSettings {
    settings_path().map(|p| load_settings_from(&p)).unwrap_or_default()
}

pub fn save_settings(settings: &PersistedSettings) -> Result<(), String> {
    let path = settings_path().ok_or_else(|| "unable to resolve data directory".to_string())?;
    save_settings_to(&path, settings)
}

pub fn load_settings_from(path: &Path) -> PersistedSettings {
    let Ok(Some(bytes)) =
        dive_safety::private_fs::read_bounded_private(path, MAX_SETTINGS_BYTES as usize)
    else {
        return PersistedSettings::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save_settings_to(path: &Path, settings: &PersistedSettings) -> Result<(), String> {
    let data = serde_json::to_vec_pretty(settings)
        .map_err(|e| format!("failed to serialize settings: {e}"))?;
    dive_safety::private_fs::write_atomic_private(path, &data, MAX_SETTINGS_BYTES as usize)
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
            providers: vec![],
            routes: ModelRoutes::default(),
            max_budget_micro_usd: Some(500_000),
            cursor_speed: CursorSpeedPreset::Fast,
            model_speed: ModelSpeedPreset::Fast,
            type_while_working: TypeWhileWorkingMode::Automatic,
            pointer_tolerance: PointerTolerancePreset::Standard,
            bare_modifier_summon: "double-option".into(),
            sound_cues_enabled: true,
            custom_instructions: "Prefer concise replies.".into(),
            model_scan_interval_mins: DEFAULT_MODEL_SCAN_INTERVAL_MINS,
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
        assert!(held_journal_dir().is_some_and(|p| p.ends_with("MateDive/held_journal")));

        // Legacy JSON omitting `model_scan_interval_mins` deserializes cleanly under `deny_unknown_fields`.
        let legacy_json =
            r#"{"locale":"en","keep_local":false,"provider":null,"stt":null,"live":null}"#;
        let legacy: PersistedSettings = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(legacy.model_scan_interval_mins, DEFAULT_MODEL_SCAN_INTERVAL_MINS);

        // Backward-compat: legacy settings.json omitting model_scan_interval_mins defaults to 60.
        let legacy_json = r#"{"keep_local":false,"providers":[],"routes":{"brain":{"type":"disabled"},"live":{"type":"disabled"},"stt":{"type":"disabled"},"decider":{"type":"local"}}}"#;
        let legacy_parsed: PersistedSettings = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(legacy_parsed.model_scan_interval_mins, DEFAULT_MODEL_SCAN_INTERVAL_MINS);

        // Legacy migration synthesizes profiles + routes without losing config or writing keys.
        let mut migrated = settings.clone();
        assert!(migrated.migrate_legacy_if_needed());
        assert_eq!(migrated.providers.len(), 3);
        assert!(!migrated.migrate_legacy_if_needed());
        assert!(matches!(migrated.routes.brain, RoleRoute::Profile { .. }));
        assert!(matches!(migrated.routes.stt, RoleRoute::Profile { .. }));
        assert!(matches!(migrated.routes.live, RoleRoute::Profile { .. }));
        save_settings_to(&path, &migrated).unwrap();
        let raw_migrated = std::fs::read_to_string(&path).unwrap();
        assert!(!raw_migrated.contains("sk-"));

        // PrivateCredentialFile round-trip, permissions, delete, and symlink rejection.
        let cred_path = dir.join("credentials.json");
        let store = PrivateCredentialFile::new(cred_path.clone());
        store.set("cred:openai", "sk-test-roundtrip").unwrap();
        assert_eq!(store.get("cred:openai").as_deref(), Some("sk-test-roundtrip"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&cred_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        // Corrupt JSON must fail closed without wiping stored credentials.
        let corrupt_path = dir.join("corrupt.json");
        std::fs::write(&corrupt_path, b"{not json").unwrap();
        assert!(PrivateCredentialFile::new(corrupt_path.clone()).set("cred:a", "secret").is_err());
        assert_eq!(std::fs::read(&corrupt_path).unwrap(), b"{not json");

        // Custom legacy STT/Live URLs preserve their host and never promote to cloud preset.
        let mut custom_legacy = settings.clone();
        custom_legacy.stt = Some(PersistedStt {
            model: "whisper-local".into(),
            base_url: Some("http://127.0.0.1:8080/v1".into()),
        });
        custom_legacy.live = Some(PersistedLive {
            kind: LiveKind::GeminiLive,
            model: "gemini-custom".into(),
            url: Some("wss://proxy.example.com/ws".into()),
            voice: None,
        });
        assert!(custom_legacy.migrate_legacy_if_needed());
        let stt_prof = custom_legacy.providers.iter().find(|p| p.id == "legacy-stt").unwrap();
        assert_eq!(stt_prof.kind, ProviderKind::OpenaiCompat);
        assert!(stt_prof.is_local);
        let live_prof = custom_legacy.providers.iter().find(|p| p.id == "legacy-live").unwrap();
        assert_eq!(live_prof.base_url.as_deref(), Some("wss://proxy.example.com/ws"));
        assert_eq!(live_prof.preset_id, None);
        assert_eq!(live_prof.kind, ProviderKind::OpenaiCompat);

        store.delete("cred:openai").unwrap();
        assert_eq!(store.get("cred:openai"), None);
        #[cfg(unix)]
        {
            let sym_cred = dir.join("sym_cred.json");
            std::os::unix::fs::symlink(&cred_path, &sym_cred).unwrap();
            assert!(PrivateCredentialFile::new(sym_cred).set("cred:x", "secret").is_err());
        }

        // Unknown field (e.g. injected api_key) must fall back to Default cleanly.
        std::fs::write(&path, r#"{"keep_local":true,"api_key":"leaked"}"#).unwrap();
        assert_eq!(load_settings_from(&path), PersistedSettings::default());

        // Legacy settings JSON without pointer_tolerance / model_speed / type_while_working defaults cleanly.
        std::fs::write(&path, r#"{"locale":null,"provider":null,"stt":null,"live":null}"#).unwrap();
        let legacy = load_settings_from(&path);
        assert_eq!(legacy.pointer_tolerance, PointerTolerancePreset::Standard);
        assert_eq!(legacy.model_speed, ModelSpeedPreset::Default);
        assert_eq!(legacy.type_while_working, TypeWhileWorkingMode::Automatic);
        assert_eq!(CursorSpeedPreset::Fast.settle_delay(), std::time::Duration::from_millis(60));
        assert_eq!(CursorSpeedPreset::Normal.settle_delay(), std::time::Duration::from_millis(120));
        assert_eq!(CursorSpeedPreset::Slow.settle_delay(), std::time::Duration::from_millis(220));
        let mut with_tol = settings.clone();
        with_tol.pointer_tolerance = PointerTolerancePreset::Assistive;
        with_tol.model_speed = ModelSpeedPreset::Detailed;
        with_tol.type_while_working = TypeWhileWorkingMode::Pause;
        save_settings_to(&path, &with_tol).unwrap();
        let reloaded = load_settings_from(&path);
        assert_eq!(reloaded.pointer_tolerance, PointerTolerancePreset::Assistive);
        assert_eq!(reloaded.model_speed, ModelSpeedPreset::Detailed);
        assert_eq!(reloaded.type_while_working, TypeWhileWorkingMode::Pause);
        assert_eq!(
            with_tol.pointer_tolerance.into_safety(),
            dive_safety::PointerTolerance::Assistive
        );

        // Symlink target must be rejected fail-closed.
        #[cfg(unix)]
        {
            let sym = dir.join("sym.json");
            std::os::unix::fs::symlink(&path, &sym).unwrap();
            assert!(save_settings_to(&sym, &settings).is_err());
            assert_eq!(load_settings_from(&sym), PersistedSettings::default());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
