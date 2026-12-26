//! Native macOS on-device-first `SFSpeechRecognizer` streaming speech recognition bridge.
//!
//! Used as a zero-API-key fallback when no explicit or loopback STT server is configured.
//! Always enables `requiresOnDeviceRecognition` whenever supported by the device locale,
//! and fails closed under `keep_local` if on-device recognition is unavailable.

use dive_protocol::Locale;
use serde::{Deserialize, Serialize};
#[cfg(not(target_os = "macos"))]
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SpeechAuthStatus {
    NotDetermined,
    Denied,
    Restricted,
    Authorized,
}

impl SpeechAuthStatus {
    pub fn from_raw(raw: isize) -> Self {
        match raw {
            0 => Self::NotDetermined,
            1 => Self::Denied,
            2 => Self::Restricted,
            3 => Self::Authorized,
            _ => Self::NotDetermined,
        }
    }
}

/// Maps MateDive's 5 protocol locales to BCP-47 identifiers supported by `SFSpeechRecognizer`.
pub fn speech_locale_identifier(locale: Locale) -> &'static str {
    match locale {
        Locale::En => "en-US",
        Locale::ZhCn => "zh-CN",
        Locale::Ja => "ja-JP",
        Locale::Es => "es-ES",
        Locale::Ko => "ko-KR",
    }
}

/// Non-prompting check of macOS Speech Recognition TCC authorization status.
pub fn speech_auth_status() -> SpeechAuthStatus {
    #[cfg(target_os = "macos")]
    {
        imp::speech_auth_status()
    }
    #[cfg(not(target_os = "macos"))]
    {
        SpeechAuthStatus::Restricted
    }
}

/// Prompts the user for Speech Recognition permission (if undetermined) with a bounded wait.
pub fn request_speech_authorization(timeout: Duration) -> SpeechAuthStatus {
    #[cfg(target_os = "macos")]
    {
        imp::request_speech_authorization(timeout)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = timeout;
        SpeechAuthStatus::Restricted
    }
}

#[cfg(target_os = "macos")]
pub use imp::MacSpeechSession;

#[cfg(not(target_os = "macos"))]
pub struct MacSpeechSession;

#[cfg(not(target_os = "macos"))]
impl MacSpeechSession {
    pub fn start(
        _locale: Locale,
        _sample_rate: u32,
        _require_on_device: bool,
        _allowed_by_policy: bool,
        _check_egress: impl FnOnce(bool) -> Result<(), String>,
        _on_partial: Arc<dyn Fn(String) + Send + Sync>,
    ) -> Result<Self, String> {
        Err("macOS Speech Recognition is only available on macOS".to_string())
    }

    pub fn is_on_device(&self) -> bool {
        false
    }

    pub fn append_pcm16(&self, _pcm16_le: &[u8]) {}

    pub fn finish(&self, _timeout: Duration) -> Result<String, String> {
        Err("macOS Speech Recognition is only available on macOS".to_string())
    }

    pub fn cancel(&self) {}
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{SpeechAuthStatus, speech_locale_identifier};
    use block2::RcBlock;
    use dive_protocol::Locale;
    use objc2::msg_send;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::NSString;
    use parking_lot::{Condvar, Mutex};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, Instant};

    #[link(name = "Speech", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "AVFAudio", kind = "framework")]
    unsafe extern "C" {}

    const AV_AUDIO_PCM_FORMAT_INT16: usize = 3;

    pub fn speech_auth_status() -> SpeechAuthStatus {
        let Some(cls) = AnyClass::get(c"SFSpeechRecognizer") else {
            return SpeechAuthStatus::Restricted;
        };
        let raw: isize = unsafe { msg_send![cls, authorizationStatus] };
        SpeechAuthStatus::from_raw(raw)
    }

    pub fn request_speech_authorization(timeout: Duration) -> SpeechAuthStatus {
        let current = speech_auth_status();
        if current != SpeechAuthStatus::NotDetermined {
            return current;
        }
        let Some(cls) = AnyClass::get(c"SFSpeechRecognizer") else {
            return SpeechAuthStatus::Restricted;
        };
        let (tx, rx) = mpsc::channel::<SpeechAuthStatus>();
        let tx_cell = Mutex::new(Some(tx));
        let block = RcBlock::new(move |status: isize| {
            if let Some(sender) = tx_cell.lock().take() {
                let _ = sender.send(SpeechAuthStatus::from_raw(status));
            }
        });
        unsafe {
            let _: () = msg_send![cls, requestAuthorization: &*block];
        }
        rx.recv_timeout(timeout).unwrap_or_else(|_| speech_auth_status())
    }

    struct SpeechShared {
        latest_text: String,
        error: Option<(Option<String>, isize, String)>,
        done: bool,
    }

    struct SpeechHandles {
        _recognizer: Retained<AnyObject>,
        request: Retained<AnyObject>,
        format: Retained<AnyObject>,
        task: Retained<AnyObject>,
        _result_block: RcBlock<dyn Fn(*mut AnyObject, *mut AnyObject)>,
    }

    fn is_benign_speech_error(domain: Option<&str>, code: isize, msg: &str) -> bool {
        // Locale-independent NSError domain + code checks (works on zh-CN/ja/es/ko macOS).
        match (domain, code) {
            (Some("kAFAssistantErrorDomain"), 1110 | 216 | 203) => return true,
            (Some("kLSRErrorDomain"), 301) => return true,
            _ => {}
        }
        let lower = msg.to_ascii_lowercase();
        lower.contains("no speech detected")
            || lower.contains("canceled")
            || lower.contains("cancelled")
    }

    unsafe fn nsstring_to_rust(obj: *mut AnyObject) -> Option<String> {
        if obj.is_null() {
            return None;
        }
        let utf8: *const std::ffi::c_char = unsafe { msg_send![obj, UTF8String] };
        if utf8.is_null() {
            return None;
        }
        Some(unsafe { std::ffi::CStr::from_ptr(utf8) }.to_string_lossy().into_owned())
    }

    /// Active macOS `SFSpeechAudioBufferRecognitionRequest` session.
    ///
    /// Thread safety: all mutations/calls into `request` and `task` are serialized behind `handles`.
    pub struct MacSpeechSession {
        handles: Mutex<Option<SpeechHandles>>,
        shared: Arc<(Mutex<SpeechShared>, Condvar)>,
        sample_rate: u32,
        on_device: bool,
        ended: AtomicBool,
    }

    // All ObjC handles are guarded by `handles: Mutex<_>`; `SFSpeechAudioBufferRecognitionRequest`
    // and `SFSpeechRecognitionTask` are documented as safe to finish/cancel/append sequentially.
    unsafe impl Send for MacSpeechSession {}
    unsafe impl Sync for MacSpeechSession {}

    impl MacSpeechSession {
        pub fn start(
            locale: Locale,
            sample_rate: u32,
            require_on_device: bool,
            allowed_by_policy: bool,
            check_egress: impl FnOnce(bool) -> Result<(), String>,
            on_partial: Arc<dyn Fn(String) + Send + Sync>,
        ) -> Result<Self, String> {
            // Check governance policy before triggering any TCC prompt or starting Speech daemon.
            if !allowed_by_policy {
                return Err("STT provider disallowed by governance policy".to_string());
            }

            let rate = sample_rate.max(8_000);
            let shared = Arc::new((
                Mutex::new(SpeechShared { latest_text: String::new(), error: None, done: false }),
                Condvar::new(),
            ));

            autoreleasepool(|_| {
                let recognizer_cls = AnyClass::get(c"SFSpeechRecognizer")
                    .ok_or_else(|| "SFSpeechRecognizer unavailable on this OS".to_string())?;
                let locale_cls = AnyClass::get(c"NSLocale")
                    .ok_or_else(|| "NSLocale unavailable on this OS".to_string())?;
                let req_cls =
                    AnyClass::get(c"SFSpeechAudioBufferRecognitionRequest").ok_or_else(|| {
                        "SFSpeechAudioBufferRecognitionRequest unavailable".to_string()
                    })?;
                let fmt_cls = AnyClass::get(c"AVAudioFormat")
                    .ok_or_else(|| "AVAudioFormat unavailable on this OS".to_string())?;

                let loc_id = NSString::from_str(speech_locale_identifier(locale));
                let ns_locale: Option<Retained<AnyObject>> = unsafe {
                    let ptr: *mut AnyObject =
                        msg_send![locale_cls, localeWithLocaleIdentifier: &*loc_id];
                    Retained::retain(ptr)
                };
                let ns_locale = ns_locale.ok_or_else(|| {
                    "failed to resolve macOS locale for speech recognition".to_string()
                })?;
                let recognizer: Option<Retained<AnyObject>> = unsafe {
                    let alloc: *mut AnyObject = msg_send![recognizer_cls, alloc];
                    if alloc.is_null() {
                        None
                    } else {
                        let ptr: *mut AnyObject = msg_send![alloc, initWithLocale: &*ns_locale];
                        Retained::from_raw(ptr)
                    }
                };
                let recognizer = recognizer.ok_or_else(|| {
                    "failed to initialize macOS speech recognizer for selected locale".to_string()
                })?;

                let available: bool = unsafe { msg_send![&*recognizer, isAvailable] };
                if !available {
                    return Err("macOS speech recognizer is currently unavailable".to_string());
                }
                let supports_on_device: bool =
                    unsafe { msg_send![&*recognizer, supportsOnDeviceRecognition] };
                if require_on_device && !supports_on_device {
                    return Err(
                        "macOS on-device speech recognition is unavailable under keep_local — enable Dictation in System Settings or start a local whisper/SenseVoice server"
                            .to_string(),
                    );
                }
                // Check egress strictly BEFORE prompting TCC or starting any recognition task.
                check_egress(supports_on_device)?;

                let mut auth = speech_auth_status();
                if auth == SpeechAuthStatus::NotDetermined {
                    auth = request_speech_authorization(Duration::from_secs(15));
                }
                if auth != SpeechAuthStatus::Authorized {
                    return Err(
                        "speech recognition permission denied — enable MateDive in System Settings → Privacy & Security → Speech Recognition"
                            .to_string(),
                    );
                }

                let request: Option<Retained<AnyObject>> = unsafe {
                    let alloc: *mut AnyObject = msg_send![req_cls, alloc];
                    if alloc.is_null() {
                        None
                    } else {
                        let ptr: *mut AnyObject = msg_send![alloc, init];
                        Retained::from_raw(ptr)
                    }
                };
                let request = request
                    .ok_or_else(|| "failed to create speech recognition request".to_string())?;
                unsafe {
                    let _: () = msg_send![&*request, setShouldReportPartialResults: true];
                    let _: () =
                        msg_send![&*request, setRequiresOnDeviceRecognition: supports_on_device];
                }

                let format: Option<Retained<AnyObject>> = unsafe {
                    let alloc: *mut AnyObject = msg_send![fmt_cls, alloc];
                    if alloc.is_null() {
                        None
                    } else {
                        let ptr: *mut AnyObject = msg_send![
                            alloc,
                            initWithCommonFormat: AV_AUDIO_PCM_FORMAT_INT16,
                            sampleRate: rate as f64,
                            channels: 1u32,
                            interleaved: true
                        ];
                        Retained::from_raw(ptr)
                    }
                };
                let format =
                    format.ok_or_else(|| "failed to initialize AVAudioFormat".to_string())?;

                let shared_cb = shared.clone();
                let partial_cb = on_partial;
                let result_block =
                    RcBlock::new(move |result: *mut AnyObject, error: *mut AnyObject| {
                        autoreleasepool(|_| {
                            let (lock, cvar) = &*shared_cb;
                            let mut emit_partial: Option<String> = None;
                            {
                                let mut st = lock.lock();
                                if !result.is_null() {
                                    let best: *mut AnyObject =
                                        unsafe { msg_send![result, bestTranscription] };
                                    let formatted: *mut AnyObject = if best.is_null() {
                                        std::ptr::null_mut()
                                    } else {
                                        unsafe { msg_send![best, formattedString] }
                                    };
                                    if let Some(text) = unsafe { nsstring_to_rust(formatted) } {
                                        let trimmed = text.trim().to_string();
                                        if !trimmed.is_empty() && trimmed != st.latest_text {
                                            st.latest_text = trimmed.clone();
                                            emit_partial = Some(trimmed);
                                        }
                                    }
                                    let is_final: bool = unsafe { msg_send![result, isFinal] };
                                    if is_final {
                                        st.done = true;
                                        cvar.notify_all();
                                    }
                                }
                                if !error.is_null() {
                                    if st.latest_text.is_empty() {
                                        let domain_obj: *mut AnyObject =
                                            unsafe { msg_send![error, domain] };
                                        let domain = unsafe { nsstring_to_rust(domain_obj) };
                                        let code: isize = unsafe { msg_send![error, code] };
                                        let desc: *mut AnyObject =
                                            unsafe { msg_send![error, localizedDescription] };
                                        let msg = unsafe { nsstring_to_rust(desc) }
                                            .unwrap_or_else(|| "unknown speech error".to_string());
                                        st.error = Some((domain, code, msg));
                                    }
                                    st.done = true;
                                    cvar.notify_all();
                                }
                            }
                            if let Some(text) = emit_partial {
                                partial_cb(text);
                            }
                        });
                    });

                let task: Option<Retained<AnyObject>> = unsafe {
                    let ptr: *mut AnyObject = msg_send![
                        &*recognizer,
                        recognitionTaskWithRequest: &*request,
                        resultHandler: &*result_block
                    ];
                    Retained::retain(ptr)
                };
                let task = task
                    .ok_or_else(|| "failed to start macOS speech recognition task".to_string())?;

                Ok(Self {
                    handles: Mutex::new(Some(SpeechHandles {
                        _recognizer: recognizer,
                        request,
                        format,
                        task,
                        _result_block: result_block,
                    })),
                    shared,
                    sample_rate: rate,
                    on_device: supports_on_device,
                    ended: AtomicBool::new(false),
                })
            })
        }

        pub fn is_on_device(&self) -> bool {
            self.on_device
        }

        pub fn sample_rate(&self) -> u32 {
            self.sample_rate
        }

        /// Appends mono PCM16-LE samples to the active recognition request buffer.
        pub fn append_pcm16(&self, pcm16_le: &[u8]) {
            if self.ended.load(Ordering::Acquire) || pcm16_le.len() < 2 {
                return;
            }
            let Ok(frames) = u32::try_from(pcm16_le.len() / 2) else {
                return;
            };
            if frames == 0 {
                return;
            }
            let guard = self.handles.lock();
            if self.ended.load(Ordering::Acquire) {
                return;
            }
            let Some(ref h) = *guard else {
                return;
            };
            autoreleasepool(|_| {
                let Some(buf_cls) = AnyClass::get(c"AVAudioPCMBuffer") else {
                    return;
                };
                let buf: Option<Retained<AnyObject>> = unsafe {
                    let alloc: *mut AnyObject = msg_send![buf_cls, alloc];
                    if alloc.is_null() {
                        None
                    } else {
                        let ptr: *mut AnyObject =
                            msg_send![alloc, initWithPCMFormat: &*h.format, frameCapacity: frames];
                        Retained::from_raw(ptr)
                    }
                };
                let Some(buf) = buf else {
                    return;
                };
                unsafe {
                    let _: () = msg_send![&*buf, setFrameLength: frames];
                    let ch_data: *const *mut i16 = msg_send![&*buf, int16ChannelData];
                    if !ch_data.is_null() {
                        let dst = *ch_data;
                        if !dst.is_null() {
                            std::ptr::copy_nonoverlapping(
                                pcm16_le.as_ptr(),
                                dst.cast::<u8>(),
                                (frames as usize) * 2,
                            );
                            let _: () = msg_send![&*h.request, appendAudioPCMBuffer: &*buf];
                        }
                    }
                }
            });
        }

        /// Signals end of audio, waits up to `timeout` for the final transcription, and cleans up.
        pub fn finish(&self, timeout: Duration) -> Result<String, String> {
            self.ended.store(true, Ordering::Release);
            {
                let guard = self.handles.lock();
                if let Some(ref h) = *guard {
                    autoreleasepool(|_| unsafe {
                        let _: () = msg_send![&*h.request, endAudio];
                        let _: () = msg_send![&*h.task, finish];
                    });
                }
            }
            let deadline = Instant::now() + timeout;
            let (text, err_opt) = {
                let (lock, cvar) = &*self.shared;
                let mut st = lock.lock();
                while !st.done {
                    let now = Instant::now();
                    if now >= deadline {
                        break;
                    }
                    let res = cvar.wait_for(&mut st, deadline - now);
                    if res.timed_out() {
                        break;
                    }
                }
                (st.latest_text.clone(), st.error.clone())
            };
            self.cancel();
            if !text.is_empty() {
                return Ok(text);
            }
            if let Some((domain, code, err)) = err_opt {
                if is_benign_speech_error(domain.as_deref(), code, &err) {
                    return Ok(String::new());
                }
                return Err(format!("macOS speech recognition failed: {err}"));
            }
            Ok(String::new())
        }

        /// Cancels the active recognition task and releases Objective-C handles promptly.
        pub fn cancel(&self) {
            self.ended.store(true, Ordering::Release);
            let old = self.handles.lock().take();
            if let Some(h) = old {
                autoreleasepool(|_| unsafe {
                    let _: () = msg_send![&*h.request, endAudio];
                    let _: () = msg_send![&*h.task, cancel];
                });
            }
            let (lock, cvar) = &*self.shared;
            let mut st = lock.lock();
            st.done = true;
            cvar.notify_all();
        }
    }

    impl Drop for MacSpeechSession {
        fn drop(&mut self) {
            self.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::privacy_pane_url;

    #[test]
    fn maps_all_five_locales_and_auth_status_codes() {
        assert_eq!(speech_locale_identifier(Locale::En), "en-US");
        assert_eq!(speech_locale_identifier(Locale::ZhCn), "zh-CN");
        assert_eq!(speech_locale_identifier(Locale::Ja), "ja-JP");
        assert_eq!(speech_locale_identifier(Locale::Es), "es-ES");
        assert_eq!(speech_locale_identifier(Locale::Ko), "ko-KR");

        assert_eq!(SpeechAuthStatus::from_raw(0), SpeechAuthStatus::NotDetermined);
        assert_eq!(SpeechAuthStatus::from_raw(1), SpeechAuthStatus::Denied);
        assert_eq!(SpeechAuthStatus::from_raw(2), SpeechAuthStatus::Restricted);
        assert_eq!(SpeechAuthStatus::from_raw(3), SpeechAuthStatus::Authorized);
        assert_eq!(SpeechAuthStatus::from_raw(99), SpeechAuthStatus::NotDetermined);

        assert_eq!(
            privacy_pane_url("speech"),
            Some(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_SpeechRecognition"
            )
        );
        // Non-prompting status query must return cleanly without crashing.
        let _ = speech_auth_status();
    }
}
