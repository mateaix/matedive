//! One-command MCP registration (`matedive-cli connect`) for major coding-agent hosts.
//! Edits ONLY the `matedive` MCP entry while preserving all other user configuration untouched.

use clap::ValueEnum;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::fs;
use std::path::{Component, Path, PathBuf};
use toml_edit::{Array, DocumentMut, Item, Table, value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AgentHost {
    #[value(alias = "claude")]
    ClaudeCode,
    Codex,
    #[value(name = "opencode", alias = "open-code")]
    OpenCode,
    Cursor,
    #[value(alias = "agy")]
    Antigravity,
}

impl AgentHost {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::Cursor => "cursor",
            Self::Antigravity => "antigravity",
        }
    }

    pub fn default_path(self) -> Result<PathBuf, String> {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .ok_or_else(|| "home directory unavailable".to_string())?;
        Ok(home.join(match self {
            Self::ClaudeCode => ".claude.json",
            Self::Codex => ".codex/config.toml",
            Self::OpenCode => ".config/opencode/opencode.json",
            Self::Cursor => ".cursor/mcp.json",
            Self::Antigravity => ".gemini/config/mcp_config.json",
        }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectOutcome {
    Added,
    Updated,
    AlreadyConnected,
    Removed,
    AlreadyDisconnected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConnectReport {
    pub host: AgentHost,
    pub path: PathBuf,
    pub outcome: ConnectOutcome,
    pub dry_run: bool,
    pub command: String,
    pub args: Vec<String>,
}

fn validate_config_path(path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("config path must not be empty".to_string());
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("config path must not contain `..`".to_string());
    }
    if path.file_name().is_none() {
        return Err("config path has invalid filename".to_string());
    }
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(format!(
                    "refusing to modify symlink or non-regular config file: {}",
                    path.display()
                ));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("config stat failed: {e}")),
    }
    // Check the deepest existing ancestor so missing subdirectories under a symlink fail closed
    // without rejecting OS root symlinks like macOS `/var -> /private/var`.
    for ancestor in path.ancestors().skip(1) {
        if ancestor.as_os_str().is_empty() {
            break;
        }
        match fs::symlink_metadata(ancestor) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                    return Err(format!(
                        "refusing to traverse symlink or non-directory ancestor: {}",
                        ancestor.display()
                    ));
                }
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("config ancestor stat failed: {e}")),
        }
    }
    Ok(())
}

fn read_config_bounded(path: &Path) -> Result<Option<String>, String> {
    use std::io::Read;
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let f = match opts.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("failed to open config: {e}")),
    };
    let meta = f.metadata().map_err(|e| format!("failed to stat config: {e}"))?;
    if !meta.file_type().is_file() {
        return Err("refusing to read non-regular config file".to_string());
    }
    let max_u64 = MAX_HOST_CONFIG_BYTES as u64;
    if meta.len() > max_u64 {
        return Err("existing host config exceeds 4 MiB limit".to_string());
    }
    let mut buf = Vec::new();
    f.take(max_u64.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("failed to read config: {e}"))?;
    if buf.len() as u64 > max_u64 {
        return Err("existing host config grew beyond 4 MiB limit".to_string());
    }
    String::from_utf8(buf).map(Some).map_err(|_| "config file is not valid UTF-8".to_string())
}

fn update_json_config(
    host: AgentHost,
    raw: Option<&str>,
    binary_str: &str,
    disconnect: bool,
) -> Result<(ConnectOutcome, Option<String>), String> {
    let mut root: Value = match raw {
        Some(text) if !text.trim().is_empty() => {
            serde_json::from_str(text).map_err(|e| format!("invalid JSON config: {e}"))?
        }
        _ => json!({}),
    };
    let root_obj = root
        .as_object_mut()
        .ok_or_else(|| "expected top-level JSON object in host config".to_string())?;
    let table_key = match host {
        AgentHost::OpenCode => "mcp",
        _ => "mcpServers",
    };

    if disconnect {
        let removed = root_obj
            .get_mut(table_key)
            .and_then(Value::as_object_mut)
            .and_then(|tbl| tbl.remove("matedive"))
            .is_some();
        if !removed {
            return Ok((ConnectOutcome::AlreadyDisconnected, None));
        }
        let encoded = serde_json::to_string_pretty(&root)
            .map_err(|e| format!("failed to serialize JSON: {e}"))?;
        return Ok((ConnectOutcome::Removed, Some(format!("{encoded}\n"))));
    }

    let desired = match host {
        AgentHost::OpenCode => json!({
            "type": "local",
            "command": [binary_str, "mcp", "--stdio"],
            "enabled": true
        }),
        _ => json!({
            "command": binary_str,
            "args": ["mcp", "--stdio"]
        }),
    };

    let tbl = root_obj
        .entry(table_key.to_string())
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| format!("expected `{table_key}` to be a JSON object"))?;

    let outcome = match tbl.get("matedive") {
        Some(existing) if *existing == desired => {
            return Ok((ConnectOutcome::AlreadyConnected, None));
        }
        Some(_) => ConnectOutcome::Updated,
        None => ConnectOutcome::Added,
    };
    tbl.insert("matedive".to_string(), desired);
    let encoded = serde_json::to_string_pretty(&root)
        .map_err(|e| format!("failed to serialize JSON: {e}"))?;
    Ok((outcome, Some(format!("{encoded}\n"))))
}

fn update_codex_toml(
    raw: Option<&str>,
    binary_str: &str,
    disconnect: bool,
) -> Result<(ConnectOutcome, Option<String>), String> {
    let mut doc: DocumentMut = match raw {
        Some(text) if !text.trim().is_empty() => {
            text.parse::<DocumentMut>().map_err(|e| format!("invalid TOML config: {e}"))?
        }
        _ => DocumentMut::new(),
    };

    if disconnect {
        let removed = doc
            .get_mut("mcp_servers")
            .and_then(Item::as_table_mut)
            .and_then(|tbl| tbl.remove("matedive"))
            .is_some();
        if !removed {
            return Ok((ConnectOutcome::AlreadyDisconnected, None));
        }
        return Ok((ConnectOutcome::Removed, Some(doc.to_string())));
    }

    if !doc.contains_key("mcp_servers") {
        doc.insert("mcp_servers", Item::Table(Table::new()));
    }
    let servers = doc
        .get_mut("mcp_servers")
        .and_then(Item::as_table_mut)
        .ok_or_else(|| "expected `[mcp_servers]` to be a TOML table".to_string())?;

    let matches_existing = servers.get("matedive").and_then(Item::as_table).is_some_and(|t| {
        let cmd_ok = t.get("command").and_then(Item::as_str) == Some(binary_str);
        let args_ok = t.get("args").and_then(Item::as_array).is_some_and(|arr| {
            let items: Vec<Option<&str>> = arr.iter().map(|v| v.as_str()).collect();
            items == vec![Some("mcp"), Some("--stdio")]
        });
        cmd_ok && args_ok
    });
    if matches_existing {
        return Ok((ConnectOutcome::AlreadyConnected, None));
    }

    let outcome = if servers.contains_key("matedive") {
        ConnectOutcome::Updated
    } else {
        ConnectOutcome::Added
    };
    let mut entry = Table::new();
    entry.insert("command", value(binary_str));
    let mut args = Array::new();
    args.push("mcp");
    args.push("--stdio");
    entry.insert("args", value(args));
    servers.insert("matedive", Item::Table(entry));
    Ok((outcome, Some(doc.to_string())))
}

/// Adds, updates, or removes ONLY the `matedive` MCP entry in a coding-agent host configuration.
pub fn connect_host(
    host: AgentHost,
    binary_path: &Path,
    config_override: Option<&Path>,
    disconnect: bool,
    dry_run: bool,
) -> Result<ConnectReport, String> {
    let target_path = match config_override {
        Some(p) if p.parent().is_none_or(|parent| parent.as_os_str().is_empty()) => {
            Path::new(".").join(p)
        }
        Some(p) => p.to_path_buf(),
        None => host.default_path()?,
    };
    validate_config_path(&target_path)?;

    let binary_str =
        binary_path.to_str().ok_or_else(|| "binary path contains invalid UTF-8".to_string())?;
    let raw = read_config_bounded(&target_path)?;

    let (outcome, new_content) = match host {
        AgentHost::Codex => update_codex_toml(raw.as_deref(), binary_str, disconnect)?,
        _ => update_json_config(host, raw.as_deref(), binary_str, disconnect)?,
    };

    if !dry_run && let Some(content) = new_content {
        write_config_atomic(&target_path, content.as_bytes())?;
    }

    Ok(ConnectReport {
        host,
        path: target_path,
        outcome,
        dry_run,
        command: binary_str.to_string(),
        args: vec!["mcp".to_string(), "--stdio".to_string()],
    })
}

const MAX_HOST_CONFIG_BYTES: usize = 4 * 1024 * 1024;

/// Atomically replaces a coding-agent host config without altering parent directory permissions
/// (e.g. never `chmod 0o700 $HOME` for `~/.claude.json`).
fn write_config_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;

    if bytes.len() > MAX_HOST_CONFIG_BYTES {
        return Err("updated host config exceeds 4 MiB limit".to_string());
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "config path has no parent directory".to_string())?;
    let leaf = path.file_name().ok_or_else(|| "config path has invalid filename".to_string())?;
    if !parent.exists() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create config directory: {e}"))?;
    }
    // Re-check symlink status immediately before creating temp file.
    validate_config_path(path)?;

    #[cfg(unix)]
    let existing_mode = {
        use std::os::unix::fs::PermissionsExt;
        fs::symlink_metadata(path).ok().map(|m| m.permissions().mode() & 0o777)
    };

    let tmp_name = dive_safety::private_fs::temporary_file_name(leaf);
    let tmp_path = parent.join(tmp_name);
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(existing_mode.unwrap_or(0o600));
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file =
        opts.open(&tmp_path).map_err(|e| format!("failed to create temp config file: {e}"))?;
    let res = (|| -> Result<(), String> {
        file.write_all(bytes).map_err(|e| format!("failed to write temp config: {e}"))?;
        file.sync_all().map_err(|e| format!("failed to sync temp config: {e}"))?;
        drop(file);
        let mut attempt = 0u32;
        loop {
            match fs::rename(&tmp_path, path) {
                Ok(()) => return Ok(()),
                Err(e)
                    if dive_safety::private_fs::should_retry_atomic_replace(
                        e.kind(),
                        e.raw_os_error(),
                        attempt,
                        dive_safety::private_fs::MAX_REPLACE_RETRIES,
                        cfg!(windows),
                    ) =>
                {
                    attempt += 1;
                    std::thread::sleep(std::time::Duration::from_millis(10 * u64::from(attempt)));
                }
                Err(e) => return Err(format!("failed to replace config atomically: {e}")),
            }
        }
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("matedive-connect-{tag}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn connects_and_disconnects_all_json_hosts_preserving_existing_entries() {
        let dir = temp_dir("json");
        let bin = Path::new("/usr/local/bin/matedive-cli");

        for (host, key, fname, seed) in [
            (
                AgentHost::ClaudeCode,
                "mcpServers",
                "claude.json",
                r#"{"theme":"dark","mcpServers":{"other":{"command":"foo","args":[]}}}"#,
            ),
            (
                AgentHost::Cursor,
                "mcpServers",
                "cursor.json",
                r#"{"mcpServers":{"other":{"command":"bar","args":[]}}}"#,
            ),
            (
                AgentHost::Antigravity,
                "mcpServers",
                "agy.json",
                r#"{"mcpServers":{"other":{"command":"baz","args":[]}}}"#,
            ),
            (
                AgentHost::OpenCode,
                "mcp",
                "opencode.json",
                r#"{"mcp":{"other":{"type":"local","command":["op"]}}}"#,
            ),
        ] {
            let cfg = dir.join(fname);
            fs::write(&cfg, seed).unwrap();

            // Dry-run does not modify file
            let dry = connect_host(host, bin, Some(&cfg), false, true).unwrap();
            assert_eq!(dry.outcome, ConnectOutcome::Added);
            assert_eq!(fs::read_to_string(&cfg).unwrap(), seed);

            // Real connect adds only matedive
            let added = connect_host(host, bin, Some(&cfg), false, false).unwrap();
            assert_eq!(added.outcome, ConnectOutcome::Added);
            let parsed: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
            assert!(parsed[key]["other"].is_object());
            assert!(parsed[key]["matedive"].is_object());

            // Idempotent
            let again = connect_host(host, bin, Some(&cfg), false, false).unwrap();
            assert_eq!(again.outcome, ConnectOutcome::AlreadyConnected);

            // Update binary path
            let updated =
                connect_host(host, Path::new("/opt/bin/matedive-cli"), Some(&cfg), false, false)
                    .unwrap();
            assert_eq!(updated.outcome, ConnectOutcome::Updated);

            // Disconnect preserves existing entries
            let removed = connect_host(host, bin, Some(&cfg), true, false).unwrap();
            assert_eq!(removed.outcome, ConnectOutcome::Removed);
            let after: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
            assert!(after[key]["other"].is_object());
            assert!(after[key].get("matedive").is_none());

            // Idempotent disconnect
            let removed2 = connect_host(host, bin, Some(&cfg), true, false).unwrap();
            assert_eq!(removed2.outcome, ConnectOutcome::AlreadyDisconnected);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn connects_and_disconnects_codex_toml_preserving_comments_and_other_tables() {
        let dir = temp_dir("codex");
        let cfg = dir.join("config.toml");
        let seed =
            "# user comment\nmodel = \"o3\"\n\n[mcp_servers.other]\ncommand = \"other-cli\"\n";
        fs::write(&cfg, seed).unwrap();

        let bin = Path::new("/usr/local/bin/matedive-cli");
        let r1 = connect_host(AgentHost::Codex, bin, Some(&cfg), false, false).unwrap();
        assert_eq!(r1.outcome, ConnectOutcome::Added);
        let text = fs::read_to_string(&cfg).unwrap();
        assert!(text.contains("# user comment"));
        assert!(text.contains("[mcp_servers.other]"));
        assert!(text.contains("[mcp_servers.matedive]"));

        let r2 = connect_host(AgentHost::Codex, bin, Some(&cfg), false, false).unwrap();
        assert_eq!(r2.outcome, ConnectOutcome::AlreadyConnected);

        let r3 = connect_host(AgentHost::Codex, bin, Some(&cfg), true, false).unwrap();
        assert_eq!(r3.outcome, ConnectOutcome::Removed);
        let text_after = fs::read_to_string(&cfg).unwrap();
        assert!(text_after.contains("# user comment"));
        assert!(text_after.contains("[mcp_servers.other]"));
        assert!(!text_after.contains("matedive"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_and_parent_dir_traversal() {
        let dir = temp_dir("sym");
        let real = dir.join("real.json");
        let link = dir.join("link.json");
        fs::write(&real, "{}").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        assert!(
            connect_host(
                AgentHost::Cursor,
                Path::new("/bin/matedive-cli"),
                Some(&link),
                false,
                false
            )
            .is_err()
        );
        let traversal = dir.join("sub/../real.json");
        assert!(
            connect_host(
                AgentHost::Cursor,
                Path::new("/bin/matedive-cli"),
                Some(&traversal),
                false,
                false
            )
            .is_err()
        );
        let sym_dir = dir.join("symdir");
        std::os::unix::fs::symlink(&dir, &sym_dir).unwrap();
        let nested_under_sym = sym_dir.join("missing-sub").join("config.json");
        assert!(
            connect_host(
                AgentHost::OpenCode,
                Path::new("/bin/matedive-cli"),
                Some(&nested_under_sym),
                false,
                false
            )
            .is_err()
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
