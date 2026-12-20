use crate::types::Platform;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const MODIFIER_ORDER: &[&str] = &["control", "option", "shift", "command"];

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeyCombo {
    pub modifiers: Vec<String>,
    pub key: String,
}

impl KeyCombo {
    pub fn canonical(&self) -> String {
        let mut parts = self.modifiers.clone();
        parts.push(self.key.clone());
        parts.join("+")
    }

    pub fn has_command_or_control(&self) -> bool {
        self.modifiers.iter().any(|m| m == "command" || m == "control")
    }

    pub fn has_modifier(&self, name: &str) -> bool {
        self.modifiers.iter().any(|m| m == name)
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum KeyError {
    #[error("empty key combo")]
    Empty,
    #[error("unknown key: {0}")]
    UnknownKey(String),
    #[error("too many keys in combo (max 5)")]
    TooManyKeys,
    #[error("combo has only modifiers and no main key")]
    ModifierOnly,
}

pub fn normalize_key(raw: &str, platform: Platform) -> Result<String, KeyError> {
    let k = raw.trim().to_ascii_lowercase();
    if k.is_empty() {
        return Err(KeyError::Empty);
    }

    let mapped = match k.as_str() {
        "cmd" | "command" | "super" | "meta" | "win" | "windows" => "command",
        "ctrl" | "control" => "control",
        "alt" | "opt" | "option" => "option",
        "shift" => "shift",
        "enter" | "return" | "cr" => "return",
        "esc" | "escape" => "escape",
        "tab" => "tab",
        "space" | "spacebar" => "space",
        "bs" | "bksp" | "backspace" => "delete",
        "del" | "delete" => match platform {
            Platform::Macos => "delete",
            Platform::Windows | Platform::Linux => "forwarddelete",
        },
        "forwarddelete" | "fwd_delete" => "forwarddelete",
        "up" | "arrowup" => "up",
        "down" | "arrowdown" => "down",
        "left" | "arrowleft" => "left",
        "right" | "arrowright" => "right",
        "pgup" | "pageup" | "page_up" => "pageup",
        "pgdn" | "pagedown" | "page_down" => "pagedown",
        "home" => "home",
        "end" => "end",
        "capslock" | "caps" => "capslock",
        "plus" => "=",
        "minus" => "-",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "backslash" => "\\",
        "semicolon" => ";",
        "quote" => "'",
        "grave" | "backtick" => "`",
        other if is_canonical_key(other) => other,
        other => return Err(KeyError::UnknownKey(other.to_string())),
    };

    Ok(mapped.to_string())
}

fn is_canonical_key(k: &str) -> bool {
    if k.len() == 1 {
        let c = k.as_bytes()[0];
        return c.is_ascii_alphanumeric() || b"-=[];',./\\`".contains(&c);
    }
    if let Some(num) = k.strip_prefix('f')
        && let Ok(n) = num.parse::<u8>()
    {
        return (1..=20).contains(&n);
    }
    matches!(
        k,
        "command"
            | "control"
            | "option"
            | "shift"
            | "return"
            | "escape"
            | "tab"
            | "space"
            | "delete"
            | "forwarddelete"
            | "up"
            | "down"
            | "left"
            | "right"
            | "pageup"
            | "pagedown"
            | "home"
            | "end"
            | "capslock"
            | "insert"
            | "help"
    )
}

pub fn is_modifier(key: &str) -> bool {
    MODIFIER_ORDER.contains(&key)
}

pub fn parse_combo(raw: &str, platform: Platform) -> Result<KeyCombo, KeyError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(KeyError::Empty);
    }
    let parts: Vec<&str> = trimmed.split('+').map(str::trim).filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return Err(KeyError::Empty);
    }
    if parts.len() > 5 {
        return Err(KeyError::TooManyKeys);
    }

    let mut modifiers = Vec::new();
    let mut main_key: Option<String> = None;

    for part in parts {
        let norm = normalize_key(part, platform)?;
        if is_modifier(&norm) {
            if !modifiers.contains(&norm) {
                modifiers.push(norm);
            }
        } else if main_key.is_none() {
            main_key = Some(norm);
        } else {
            return Err(KeyError::UnknownKey(raw.to_string()));
        }
    }

    modifiers.sort_by_key(|m| MODIFIER_ORDER.iter().position(|x| x == m).unwrap_or(99));
    let key = main_key.ok_or(KeyError::ModifierOnly)?;
    Ok(KeyCombo { modifiers, key })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_platform_combos() {
        let mac = parse_combo("cmd+shift+t", Platform::Macos).unwrap();
        assert_eq!(mac.canonical(), "shift+command+t");

        let win_del = parse_combo("ctrl+del", Platform::Windows).unwrap();
        assert_eq!(win_del.canonical(), "control+forwarddelete");

        assert_eq!(parse_combo("cmd+shift", Platform::Macos), Err(KeyError::ModifierOnly));
        assert_eq!(parse_combo("a+b+c+d+e+f", Platform::Macos), Err(KeyError::TooManyKeys));
    }
}
