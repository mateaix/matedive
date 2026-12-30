//! Windows Credential Manager (`CredReadW` / `CredWriteW` / `CredDeleteW`) wrapper
//! for secure OS-managed API key storage.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Security::Credentials::{
    CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW,
    CredDeleteW, CredFree, CredReadW, CredWriteW,
};

const TARGET_PREFIX: &str = "dev.matedive.desktop/";

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn target_name(key: &str) -> Vec<u16> {
    to_wide_null(&format!("{TARGET_PREFIX}{key}"))
}

fn wipe_bytes(buf: &mut [u8]) {
    for b in buf {
        unsafe {
            std::ptr::write_volatile(b, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

struct CredFreeGuard(*mut CREDENTIALW);

impl Drop for CredFreeGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CredFree(self.0.cast());
            }
        }
    }
}

/// Reads a UTF-8 secret from Windows Credential Manager. Returns `None` if missing or empty.
pub fn cred_get(key: &str) -> Option<String> {
    if key.is_empty() {
        return None;
    }
    let target = target_name(key);
    let mut ptr: *mut CREDENTIALW = null_mut();
    let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) };
    if ok == 0 || ptr.is_null() {
        return None;
    }
    let _guard = CredFreeGuard(ptr);
    let cred = unsafe { &*ptr };
    if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
        return None;
    }
    let len = cred.CredentialBlobSize as usize;
    let slice = unsafe { std::slice::from_raw_parts(cred.CredentialBlob, len) };
    let mut copy = slice.to_vec();
    let parsed = String::from_utf8(copy.clone()).ok();
    wipe_bytes(&mut copy);
    let value = parsed?;
    if value.trim().is_empty() { None } else { Some(value) }
}

/// Writes a non-empty UTF-8 secret to Windows Credential Manager (local machine persistence).
pub fn cred_set(key: &str, value: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err("credential key must not be empty".to_string());
    }
    if value.trim().is_empty() {
        return Err("credential value must not be empty".to_string());
    }
    let bytes = value.as_bytes();
    if bytes.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
        return Err(format!(
            "credential value exceeds Windows Credential Manager limit ({CRED_MAX_CREDENTIAL_BLOB_SIZE} bytes)"
        ));
    }
    let mut target = target_name(key);
    let mut user = to_wide_null("MateDive");
    let mut blob = bytes.to_vec();
    let cred = CREDENTIALW {
        Flags: 0,
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        Comment: null_mut(),
        LastWritten: Default::default(),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: null_mut(),
        TargetAlias: null_mut(),
        UserName: user.as_mut_ptr(),
    };
    let ok = unsafe { CredWriteW(&cred, 0) };
    let err = if ok == 0 { unsafe { GetLastError() } } else { 0 };
    wipe_bytes(&mut blob);
    if ok == 0 {
        return Err(format!("CredWriteW failed (error={err})"));
    }
    Ok(())
}

/// Deletes a secret from Windows Credential Manager, ignoring missing entries.
pub fn cred_delete(key: &str) {
    if key.is_empty() {
        return;
    }
    let target = target_name(key);
    unsafe {
        let _ = CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0);
    }
}
