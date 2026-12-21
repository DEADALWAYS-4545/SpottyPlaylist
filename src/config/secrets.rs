use std::sync::atomic::{AtomicBool, Ordering};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;

use crate::error::DbError;

/// Prefix marking a SQLite `settings.value` encrypted with Windows DPAPI (CurrentUser scope).
pub const DPAPI_PREFIX: &str = "dpapi:v1:";

/// Abstraction for protecting `is_secret = 1` values stored in SQLite.
///
/// Phase 4 enables Windows DPAPI encryption by default on Windows while keeping the rest of
/// `playlist_history.db` standard and inspectable. Users can toggle back to plaintext in Settings
/// to migrate their database across machines or Windows accounts.
pub trait SecretProtector: Send + Sync {
    /// Transform plaintext into the representation persisted in `settings.value`.
    fn protect(&self, plaintext: &str) -> Result<String, DbError>;

    /// Recover plaintext from the value stored in `settings.value`.
    /// Implementations should transparently decode legacy plaintext values when encountered.
    fn unprotect(&self, stored: &str) -> Result<String, DbError>;

    /// Short identifier for logging/diagnostics (never reveals secret material).
    fn scheme_name(&self) -> &'static str;

    /// Whether new writes are encrypted using DPAPI.
    fn is_dpapi_enabled(&self) -> bool {
        false
    }

    /// Update DPAPI encryption preference dynamically (used when the user flips the Settings toggle).
    fn set_dpapi_enabled(&self, _enabled: bool) {}
}

/// Plaintext protector (used for tests or when DPAPI is explicitly disabled).
#[derive(Debug, Default, Clone, Copy)]
pub struct PlaintextProtector;

impl SecretProtector for PlaintextProtector {
    fn protect(&self, plaintext: &str) -> Result<String, DbError> {
        Ok(plaintext.to_string())
    }

    fn unprotect(&self, stored: &str) -> Result<String, DbError> {
        strip_dpapi_unprotect_or_plain(stored)
    }

    fn scheme_name(&self) -> &'static str {
        "os-scoped-plaintext"
    }
}

/// Default Phase 4 protector on Windows: wraps `CryptProtectData` / `CryptUnprotectData`
/// (`CRYPTPROTECT_UI_FORBIDDEN`, CurrentUser scope) with a runtime enable/disable toggle.
///
/// On non-Windows targets, gracefully degrades to plaintext storage.
#[derive(Debug)]
pub struct DpapiProtector {
    enabled: AtomicBool,
}

impl DpapiProtector {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled: AtomicBool::new(enabled && cfg!(target_os = "windows")),
        }
    }
}

impl Default for DpapiProtector {
    fn default() -> Self {
        Self::new(true)
    }
}

impl SecretProtector for DpapiProtector {
    fn protect(&self, plaintext: &str) -> Result<String, DbError> {
        if plaintext.is_empty() {
            return Ok(String::new());
        }
        if !self.enabled.load(Ordering::Relaxed) {
            return Ok(plaintext.to_string());
        }
        dpapi_encrypt_string(plaintext)
    }

    fn unprotect(&self, stored: &str) -> Result<String, DbError> {
        strip_dpapi_unprotect_or_plain(stored)
    }

    fn scheme_name(&self) -> &'static str {
        if self.enabled.load(Ordering::Relaxed) {
            "windows-dpapi-v1"
        } else {
            "os-scoped-plaintext"
        }
    }

    fn is_dpapi_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    fn set_dpapi_enabled(&self, enabled: bool) {
        self.enabled
            .store(enabled && cfg!(target_os = "windows"), Ordering::Relaxed);
    }
}

/// Decode a `dpapi:v1:<base64>` string via DPAPI, or pass through plaintext unchanged.
fn strip_dpapi_unprotect_or_plain(stored: &str) -> Result<String, DbError> {
    if let Some(b64) = stored.strip_prefix(DPAPI_PREFIX) {
        let encrypted = BASE64
            .decode(b64.trim())
            .map_err(|_| DbError::Secret("corrupt DPAPI base64 payload".to_string()))?;
        let plain_bytes = dpapi_decrypt_bytes(&encrypted)?;
        String::from_utf8(plain_bytes)
            .map_err(|_| DbError::Secret("decrypted DPAPI secret is not valid UTF-8".to_string()))
    } else {
        Ok(stored.to_string())
    }
}

/// Returns `true` if the stored SQLite value uses the `dpapi:v1:` envelope.
pub fn is_dpapi_encoded(stored: &str) -> bool {
    stored.starts_with(DPAPI_PREFIX)
}

#[cfg(target_os = "windows")]
fn dpapi_encrypt_string(plaintext: &str) -> Result<String, DbError> {
    let bytes = dpapi_crypt_protect(plaintext.as_bytes())?;
    Ok(format!("{DPAPI_PREFIX}{}", BASE64.encode(bytes)))
}

#[cfg(not(target_os = "windows"))]
fn dpapi_encrypt_string(plaintext: &str) -> Result<String, DbError> {
    Ok(plaintext.to_string())
}

#[cfg(target_os = "windows")]
fn dpapi_decrypt_bytes(encrypted: &[u8]) -> Result<Vec<u8>, DbError> {
    dpapi_crypt_unprotect(encrypted)
}

#[cfg(not(target_os = "windows"))]
fn dpapi_decrypt_bytes(_encrypted: &[u8]) -> Result<Vec<u8>, DbError> {
    Err(DbError::Secret(
        "cannot decrypt Windows DPAPI secret on a non-Windows platform".to_string(),
    ))
}

#[cfg(target_os = "windows")]
mod win_dpapi {
    use core::ffi::c_void;
    use std::ptr;

    use crate::error::DbError;

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *const c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *const c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(hmem: *mut c_void) -> *mut c_void;
    }

    pub(super) fn crypt_protect(input: &[u8]) -> Result<Vec<u8>, DbError> {
        let len = u32::try_from(input.len())
            .map_err(|_| DbError::Secret("secret payload too large for DPAPI".to_string()))?;
        let in_blob = DataBlob {
            cb_data: len,
            pb_data: input.as_ptr() as *mut u8,
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };

        // SAFETY: `in_blob` points to valid `input` bytes for the duration of the call.
        // `out_blob` is allocated by Windows and freed via `LocalFree` before returning.
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };

        if ok == 0 || out_blob.pb_data.is_null() {
            return Err(DbError::Secret("Windows DPAPI CryptProtectData failed".to_string()));
        }

        let result = unsafe {
            let slice = std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize);
            let vec = slice.to_vec();
            LocalFree(out_blob.pb_data as *mut c_void);
            vec
        };
        Ok(result)
    }

    pub(super) fn crypt_unprotect(input: &[u8]) -> Result<Vec<u8>, DbError> {
        let len = u32::try_from(input.len())
            .map_err(|_| DbError::Secret("encrypted payload too large for DPAPI".to_string()))?;
        let in_blob = DataBlob {
            cb_data: len,
            pb_data: input.as_ptr() as *mut u8,
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };

        // SAFETY: `in_blob` points to valid `input` bytes for the duration of the call.
        // `out_blob` is allocated by Windows and freed via `LocalFree` before returning.
        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                ptr::null_mut(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };

        if ok == 0 || out_blob.pb_data.is_null() {
            return Err(DbError::Secret(
                "Windows DPAPI CryptUnprotectData failed (wrong Windows account or corrupted secret)"
                    .to_string(),
            ));
        }

        let result = unsafe {
            let slice = std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize);
            let vec = slice.to_vec();
            LocalFree(out_blob.pb_data as *mut c_void);
            vec
        };
        Ok(result)
    }
}

#[cfg(target_os = "windows")]
fn dpapi_crypt_protect(input: &[u8]) -> Result<Vec<u8>, DbError> {
    win_dpapi::crypt_protect(input)
}

#[cfg(target_os = "windows")]
fn dpapi_crypt_unprotect(input: &[u8]) -> Result<Vec<u8>, DbError> {
    win_dpapi::crypt_unprotect(input)
}
