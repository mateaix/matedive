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

    /// Matches a configured allowlist entry (`"ollama"`, `"openai-compat"`) against a runtime
    /// provider name (`"ollama"` or `"ollama:llama3"`), without allowing prefix spoofing
    /// such as `"ollama"` matching `"ollama-evil"`.
    pub fn provider_matches(allowed: &str, name: &str) -> bool {
        let a = allowed.trim();
        let n = name.trim();
        if a.is_empty() || n.is_empty() {
            return false;
        }
        n.eq_ignore_ascii_case(a)
            || n.split_once(':')
                .is_some_and(|(pfx, rest)| pfx.eq_ignore_ascii_case(a) && !rest.trim().is_empty())
    }

    pub fn is_loopback_endpoint(endpoint: &str) -> bool {
        let Ok(url) = url::Url::parse(endpoint.trim()) else {
            return false;
        };
        match url.host() {
            Some(url::Host::Domain(d)) => d.trim_end_matches('.').eq_ignore_ascii_case("localhost"),
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        }
    }

    pub fn check_endpoint(&self, name: &str, endpoint: Option<&str>) -> Result<(), EgressError> {
        self.check_endpoint_with_offline(name, endpoint, false)
    }

    /// Strict egress check: when `keep_local` is true, allows only backends that are
    /// explicitly marked `is_offline` (in-process/zero-network) OR have an explicit loopback URL.
    pub fn check_endpoint_with_offline(
        &self,
        name: &str,
        endpoint: Option<&str>,
        is_offline: bool,
    ) -> Result<(), EgressError> {
        if self.keep_local {
            let local_by_url = endpoint.is_some_and(Self::is_loopback_endpoint);
            if !is_offline && !local_by_url {
                return Err(EgressError::KeepLocalViolation(name.to_string()));
            }
            if endpoint.is_some() && !local_by_url {
                return Err(EgressError::KeepLocalViolation(name.to_string()));
            }
        }
        if !self.allowed_providers.is_empty()
            && !self.allowed_providers.iter().any(|p| Self::provider_matches(p, name))
        {
            return Err(EgressError::ProviderNotAllowed(name.to_string()));
        }
        Ok(())
    }

    pub fn check_provider(&self, name: &str) -> Result<(), EgressError> {
        self.check_endpoint_with_offline(name, None, Self::is_local_backend(name))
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
        assert!(EgressPolicy::provider_matches("ollama", "ollama"));
        assert!(EgressPolicy::provider_matches("ollama", "ollama:llama3"));
        assert!(!EgressPolicy::provider_matches("ollama", "ollama-evil"));
        assert!(!EgressPolicy::provider_matches("ollama", "ollama:"));
        assert!(!EgressPolicy::provider_matches("ollama", "openai:gpt-4o"));
    }
}
