use crate::ProviderError;

pub const MAX_SSE_BUFFER: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

/// Incremental, UTF-8-safe, linear-time Server-Sent Events parser with hard byte caps
/// on both line buffering and accumulated multi-line `data:` payloads.
#[derive(Debug, Default)]
pub struct SseParser {
    buf: Vec<u8>,
    event_name: Option<String>,
    data_lines: Vec<String>,
    data_bytes: usize,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds raw bytes from an HTTP chunk stream and yields all complete SSE events.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<SseEvent>, ProviderError> {
        if self.buf.len().saturating_add(bytes.len()) > MAX_SSE_BUFFER {
            return Err(ProviderError::Fatal("sse buffer limit exceeded".to_string()));
        }
        self.buf.extend_from_slice(bytes);

        let mut events = Vec::new();
        let mut cursor = 0usize;
        while let Some(rel) = self.buf[cursor..].iter().position(|&b| b == b'\n' || b == b'\r') {
            let nl_pos = cursor + rel;
            let delim = self.buf[nl_pos];
            // Wait for potential '\n' following trailing '\r' at chunk boundary.
            if delim == b'\r' && nl_pos + 1 == self.buf.len() {
                break;
            }
            let line = std::str::from_utf8(&self.buf[cursor..nl_pos])
                .map_err(|_| ProviderError::Fatal("invalid UTF-8 in SSE stream".to_string()))?;
            cursor = nl_pos + 1;
            if delim == b'\r' && self.buf.get(cursor) == Some(&b'\n') {
                cursor += 1;
            }
            if let Some(ev) = Self::handle_line(
                &mut self.event_name,
                &mut self.data_lines,
                &mut self.data_bytes,
                line,
            )? {
                events.push(ev);
            }
        }
        if cursor > 0 {
            self.buf.drain(..cursor);
        }
        Ok(events)
    }

    /// Flushes any trailing line/event at EOF.
    pub fn finish(&mut self) -> Result<Vec<SseEvent>, ProviderError> {
        let mut events = Vec::new();
        if !self.buf.is_empty() {
            let mut line_bytes = std::mem::take(&mut self.buf);
            if line_bytes.last() == Some(&b'\r') {
                line_bytes.pop();
            }
            let line = String::from_utf8(line_bytes)
                .map_err(|_| ProviderError::Fatal("invalid UTF-8 at SSE EOF".to_string()))?;
            if let Some(ev) = Self::handle_line(
                &mut self.event_name,
                &mut self.data_lines,
                &mut self.data_bytes,
                &line,
            )? {
                events.push(ev);
            }
        }
        if let Some(ev) =
            Self::flush_event(&mut self.event_name, &mut self.data_lines, &mut self.data_bytes)
        {
            events.push(ev);
        }
        Ok(events)
    }

    fn handle_line(
        event_name: &mut Option<String>,
        data_lines: &mut Vec<String>,
        data_bytes: &mut usize,
        line: &str,
    ) -> Result<Option<SseEvent>, ProviderError> {
        if line.is_empty() {
            return Ok(Self::flush_event(event_name, data_lines, data_bytes));
        }
        if line.starts_with(':') {
            return Ok(None);
        }
        if let Some((field, value)) = line.split_once(':') {
            let val = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "event" => {
                    if val.len() > 128 {
                        return Err(ProviderError::Fatal("sse event name too long".to_string()));
                    }
                    *event_name = Some(val.to_string());
                }
                "data" => {
                    *data_bytes = data_bytes.saturating_add(val.len() + 1);
                    if *data_bytes > MAX_SSE_BUFFER {
                        return Err(ProviderError::Fatal("sse data limit exceeded".to_string()));
                    }
                    data_lines.push(val.to_string());
                }
                _ => {}
            }
        } else if line == "data" {
            *data_bytes = data_bytes.saturating_add(1);
            if *data_bytes > MAX_SSE_BUFFER {
                return Err(ProviderError::Fatal("sse data limit exceeded".to_string()));
            }
            data_lines.push(String::new());
        }
        Ok(None)
    }

    fn flush_event(
        event_name: &mut Option<String>,
        data_lines: &mut Vec<String>,
        data_bytes: &mut usize,
    ) -> Option<SseEvent> {
        if data_lines.is_empty() && event_name.is_none() {
            return None;
        }
        let data = data_lines.join("\n");
        data_lines.clear();
        *data_bytes = 0;
        let event = event_name.take();
        if data.is_empty() {
            return None;
        }
        Some(SseEvent { event, data })
    }
}
