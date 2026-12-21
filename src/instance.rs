//! Single-instance enforcement using a session-scoped Windows named mutex.
//!
//! Ensures launching SpottyPlaylist a second time never opens a second SQLite/WAL
//! connection, tray icon, or Discord/Spotify worker. Instead, the secondary process
//! brings the existing window to the foreground (even if hidden in the tray) and exits.

/// Default named mutex scoped to the current Windows user session.
pub const SINGLE_INSTANCE_MUTEX_NAME: &str = r"Local\SpottyPlaylist_SingleInstance";

/// Main `eframe` window title used when bringing an already-running instance forward.
pub const MAIN_WINDOW_TITLE: &str = "SpottyPlaylist";

/// RAII guard holding the single-instance OS mutex for the lifetime of the process.
pub struct SingleInstanceGuard {
    #[cfg(target_os = "windows")]
    handle: *mut core::ffi::c_void,
}

// SAFETY: A Windows mutex handle is only closed inside `Drop` once the owning thread exits.
#[cfg(target_os = "windows")]
unsafe impl Send for SingleInstanceGuard {}

impl SingleInstanceGuard {
    /// Acquire the default [`SINGLE_INSTANCE_MUTEX_NAME`] mutex.
    /// Returns `Ok(Some(guard))` if this process is the primary instance, or `Ok(None)`
    /// if another instance is already running.
    pub fn acquire_default() -> Result<Option<Self>, String> {
        Self::acquire_named(SINGLE_INSTANCE_MUTEX_NAME)
    }

    /// Acquire a named mutex (exposed for unit testing with unique mutex names).
    pub fn acquire_named(name: &str) -> Result<Option<Self>, String> {
        win_impl::acquire_named(name)
    }

    /// Empty fallback guard used only if the OS refuses mutex creation.
    pub fn empty() -> Self {
        Self {
            #[cfg(target_os = "windows")]
            handle: core::ptr::null_mut(),
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        win_impl::close_handle(&mut self.handle);
    }
}

/// Attempt to restore and focus an already-running SpottyPlaylist window
/// (including when it is hidden in the Windows system tray).
pub fn focus_existing_instance() {
    win_impl::focus_window_by_title(MAIN_WINDOW_TITLE);
}

#[cfg(target_os = "windows")]
mod win_impl {
    use core::ffi::c_void;
    use std::ptr;

    use super::SingleInstanceGuard;

    const ERROR_ALREADY_EXISTS: u32 = 183;
    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;

    type Handle = *mut c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(
            lp_mutex_attributes: *const c_void,
            b_initial_owner: i32,
            lp_name: *const u16,
        ) -> Handle;
        fn GetLastError() -> u32;
        fn CloseHandle(h_object: Handle) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn FindWindowW(lp_class_name: *const u16, lp_window_name: *const u16) -> Handle;
        fn IsIconic(hwnd: Handle) -> i32;
        fn ShowWindow(hwnd: Handle, n_cmd_show: i32) -> i32;
        fn SetForegroundWindow(hwnd: Handle) -> i32;
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(super) fn acquire_named(name: &str) -> Result<Option<SingleInstanceGuard>, String> {
        let wide = to_wide_null(name);
        // SAFETY: `wide` is NUL-terminated and valid for the duration of `CreateMutexW`.
        let handle = unsafe { CreateMutexW(ptr::null(), 0, wide.as_ptr()) };
        if handle.is_null() {
            let err = unsafe { GetLastError() };
            return Err(format!("CreateMutexW failed with Win32 error {err}"));
        }

        // SAFETY: Reads the thread-local Win32 last error set immediately by `CreateMutexW`.
        let last_err = unsafe { GetLastError() };
        if last_err == ERROR_ALREADY_EXISTS {
            unsafe {
                CloseHandle(handle);
            }
            return Ok(None);
        }

        Ok(Some(SingleInstanceGuard { handle }))
    }

    pub(super) fn close_handle(handle: &mut Handle) {
        if !handle.is_null() {
            // SAFETY: `handle` is uniquely owned by this `SingleInstanceGuard`.
            unsafe {
                CloseHandle(*handle);
            }
            *handle = ptr::null_mut();
        }
    }

    pub(super) fn focus_window_by_title(title: &str) {
        let wide = to_wide_null(title);
        // SAFETY: `wide` is NUL-terminated; `FindWindowW` returns null if no matching window exists.
        let hwnd = unsafe { FindWindowW(ptr::null(), wide.as_ptr()) };
        if hwnd.is_null() {
            return;
        }
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            } else {
                ShowWindow(hwnd, SW_SHOW);
            }
            SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod win_impl {
    use super::SingleInstanceGuard;

    pub(super) fn acquire_named(_name: &str) -> Result<Option<SingleInstanceGuard>, String> {
        Ok(Some(SingleInstanceGuard {}))
    }

    pub(super) fn focus_window_by_title(_title: &str) {}
}
