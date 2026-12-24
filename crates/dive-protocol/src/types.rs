use serde::{Deserialize, Serialize};

/// Operating modes controlling how actions affect the host OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    #[default]
    DryRun,
    Guide,
    Background,
    Drive,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::DryRun => "dry-run",
            Mode::Guide => "guide",
            Mode::Background => "background",
            Mode::Drive => "drive",
        }
    }

    pub fn acts_on_os(self) -> bool {
        matches!(self, Mode::Background | Mode::Drive)
    }

    pub fn requires_consent(self) -> bool {
        matches!(self, Mode::Drive)
    }
}

/// Target operating system identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Macos,
    Windows,
    Linux,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Platform::Macos
        } else if cfg!(target_os = "windows") {
            Platform::Windows
        } else {
            Platform::Linux
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Platform::Macos => "macos",
            Platform::Windows => "windows",
            Platform::Linux => "linux",
        }
    }
}

/// Supported UI and protocol locales (matching the 5-language `mateone` standard).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Locale {
    #[default]
    #[serde(rename = "en")]
    En,
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "ja")]
    Ja,
    #[serde(rename = "es")]
    Es,
    #[serde(rename = "ko")]
    Ko,
}

impl Locale {
    pub const ALL: &'static [Locale] =
        &[Locale::En, Locale::ZhCn, Locale::Ja, Locale::Es, Locale::Ko];

    pub fn code(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::ZhCn => "zh-CN",
            Locale::Ja => "ja",
            Locale::Es => "es",
            Locale::Ko => "ko",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Locale::En => "English",
            Locale::ZhCn => "简体中文",
            Locale::Ja => "日本語",
            Locale::Es => "Español",
            Locale::Ko => "한국어",
        }
    }

    pub fn normalize(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("zh") {
            Some(Locale::ZhCn)
        } else if lower.starts_with("ja") {
            Some(Locale::Ja)
        } else if lower.starts_with("ko") {
            Some(Locale::Ko)
        } else if lower.starts_with("es") {
            Some(Locale::Es)
        } else if lower.starts_with("en") {
            Some(Locale::En)
        } else {
            None
        }
    }
}

/// Model coordinate space used for pointer actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CoordinateSpace {
    #[default]
    Pixel,
    Norm1000,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    pub fn center(self) -> Point {
        Point::new(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn contains(self, p: Point) -> bool {
        p.x >= self.x && p.x <= self.x + self.w && p.y >= self.y && p.y <= self.y + self.h
    }

    pub fn area(self) -> f64 {
        (self.w.max(0.0)) * (self.h.max(0.0))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisplayGeometry {
    pub id: u32,
    pub width_pt: f64,
    pub height_pt: f64,
    pub scale: f64,
    pub origin: Point,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AxLayer {
    Menu,
    Popover,
    Sheet,
    Dialog,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AxElement {
    pub n: u32,
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ancestor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dialog: Option<String>,
    pub frame: Rect,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layer: Option<AxLayer>,
}

impl AxElement {
    /// Human-readable best name excluding `value` (used for safety & staleness checks).
    pub fn display_name(&self) -> Option<&str> {
        self.title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.label.as_deref().filter(|s| !s.trim().is_empty()))
            .or_else(|| self.placeholder.as_deref().filter(|s| !s.trim().is_empty()))
            .or_else(|| self.id.as_deref().filter(|s| !s.trim().is_empty()))
    }

    pub fn is_text_field(&self) -> bool {
        matches!(self.role.as_str(), "AXTextField" | "AXSearchField" | "AXTextArea" | "AXComboBox")
    }

    pub fn is_secure_field(&self) -> bool {
        let role = self.role.to_ascii_lowercase();
        matches!(
            role.as_str(),
            "axsecuretextfield" | "password" | "passwordbox" | "entry-password" | "securetextfield"
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ObservedVia {
    AxPress,
    AxFocus,
    AxInsert,
    AxValue,
    AxConfirm,
    PidEvents,
    HidEvents,
    DryRun,
    Noop,
    Overlay,
}

impl ObservedVia {
    pub fn as_str(self) -> &'static str {
        match self {
            ObservedVia::AxPress => "ax-press",
            ObservedVia::AxFocus => "ax-focus",
            ObservedVia::AxInsert => "ax-insert",
            ObservedVia::AxValue => "ax-value",
            ObservedVia::AxConfirm => "ax-confirm",
            ObservedVia::PidEvents => "pid-events",
            ObservedVia::HidEvents => "hid-events",
            ObservedVia::DryRun => "dry-run",
            ObservedVia::Noop => "noop",
            ObservedVia::Overlay => "overlay",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_ignores_whitespace_only_fields() {
        let el = AxElement {
            n: 1,
            role: "AXButton".into(),
            title: Some("   \t ".into()),
            label: Some("Send".into()),
            placeholder: Some("Fallback".into()),
            id: Some("btn-send".into()),
            value: None,
            help: None,
            ancestor: None,
            dialog: None,
            frame: Rect::new(0.0, 0.0, 40.0, 24.0),
            enabled: true,
            layer: None,
        };
        assert_eq!(el.display_name(), Some("Send"));
    }
}
