//! Single-instance guard for the overlay process.
//!
//! KeyCast installs a global `WH_KEYBOARD_LL` hook and paints an always-on-top
//! overlay. Running two overlay instances at once stacks two hooks (every key is
//! handled twice) and draws two overlays — easy to trigger by accident once
//! start-with-Windows is enabled *and* the app is also launched manually. A named
//! mutex lets the second instance notice the first and bow out cleanly.
//!
//! The mutex lives in the `Local\` (per-session) namespace, so each interactive
//! login session gets its own instance — fast-user-switching or a second desktop
//! user is never blocked. The `--settings` subprocess does NOT acquire the guard
//! (see `main.rs`, which checks `--settings` first), so opening settings never
//! trips it.

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    /// Production mutex name. `Local\` scopes it to the current login session; the
    /// suffix keeps it from clashing with unrelated apps' mutex names.
    const MUTEX_NAME: &str = "Local\\KeyCast.Overlay.SingleInstance.v1";

    /// Holds the named-mutex handle for the lifetime of the process. Dropping it
    /// (on process exit) closes the handle, which frees the name once the last
    /// holder is gone.
    pub struct SingleInstance {
        handle: HANDLE,
    }

    impl Drop for SingleInstance {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                // SAFETY: `handle` is a mutex handle we created and have not closed.
                unsafe { CloseHandle(self.handle) };
            }
        }
    }

    /// Try to become the single overlay instance under the production name.
    /// `None` means another instance already holds it — the caller should exit.
    pub fn try_acquire() -> Option<SingleInstance> {
        try_acquire_named(MUTEX_NAME)
    }

    /// Core logic, parameterised by name so tests can use a private name without
    /// colliding with a real running instance.
    pub fn try_acquire_named(name: &str) -> Option<SingleInstance> {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: null security attributes, `wide` is a valid NUL-terminated UTF-16
        // string that outlives the call.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
        // Capture the error immediately after the call (no intervening syscall).
        let last_error = unsafe { GetLastError() };
        log::debug!(
            "single-instance: name={name:?} handle_null={} last_error={last_error}",
            handle.is_null()
        );

        if handle.is_null() {
            // Fail open: if the mutex can't be created at all, don't brick the app
            // over a single-instance check — better to risk a duplicate than refuse
            // to start. Hold a null handle (Drop skips it).
            log::warn!(
                "single-instance: CreateMutexW failed (err {last_error}); continuing without a guard"
            );
            return Some(SingleInstance { handle });
        }

        // CreateMutexW succeeds whether or not the named object already existed; the
        // distinguishing signal is ERROR_ALREADY_EXISTS on the *new* handle.
        if last_error == ERROR_ALREADY_EXISTS {
            // SAFETY: valid handle we just created; release it and bow out.
            unsafe { CloseHandle(handle) };
            None
        } else {
            Some(SingleInstance { handle })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn second_acquire_blocked_until_first_dropped() {
            // Private name so a real running KeyCast (or parallel tests) can't skew it.
            let name = "Local\\KeyCast.Test.SingleInstance.7f3a91";

            let first = try_acquire_named(name).expect("first acquire should succeed");
            assert!(
                try_acquire_named(name).is_none(),
                "a second acquire must be blocked while the first is held"
            );

            drop(first); // closes the only handle -> frees the name
            let again =
                try_acquire_named(name).expect("acquire should succeed after the first is dropped");
            drop(again);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    /// No-op guard on non-Windows targets (KeyCast is Windows-only; this keeps
    /// `cargo check` working on other platforms).
    pub struct SingleInstance;

    pub fn try_acquire() -> Option<SingleInstance> {
        Some(SingleInstance)
    }

    #[allow(dead_code)]
    pub fn try_acquire_named(_name: &str) -> Option<SingleInstance> {
        Some(SingleInstance)
    }
}

pub use imp::*;
