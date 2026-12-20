use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum EgressError {
    #[error("provider `{0}` is not allowed by egress policy")]
    ProviderNotAllowed(String),
    #[error("cloud service `{0}` blocked while keep_local is enabled")]
    KeepLocalViolation(String),
}

/// Controls which model/decider/STT backends may receive frames or audio.
#[derive(Debug, Clone, Default)]
pub struct EgressPolicy {
    pub allowed_providers: Vec<String>,
    pub keep_local: bool,
}

impl EgressPolicy {
    pub fn is_local_backend(name: &str) -> bool {
        let lower = name.trim().to_ascii_lowercase();
        matches!(lower.as_str(), "local" | "fake" | "off" | "ollama" | "lmstudio")
            || lower.starts_with("fake:")
            || lower.starts_with("local:")
            || lower.starts_with("ollama:")
    }

    pub fn check_provider(&self, name: &str) -> Result<(), EgressError> {
        if self.keep_local && !Self::is_local_backend(name) {
            return Err(EgressError::KeepLocalViolation(name.to_string()));
        }
        if !self.allowed_providers.is_empty()
            && !self.allowed_providers.iter().any(|p| p.eq_ignore_ascii_case(name))
        {
            return Err(EgressError::ProviderNotAllowed(name.to_string()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_keep_local_and_allowlist() {
        let p = EgressPolicy {
            allowed_providers: vec!["ollama".into(), "local".into()],
            keep_local: true,
        };
        assert!(p.check_provider("ollama").is_ok());
        assert_eq!(
            p.check_provider("openai"),
            Err(EgressError::KeepLocalViolation("openai".into()))
        );
    }
}
