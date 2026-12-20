//! What the OS offers the app lock: its own sign-in check (Touch ID, Windows Hello) and whether
//! the screen is locked. Linux has neither sign-in check, so the passphrase is the only way in.

/// What the check is for. Unlocking uses biometrics alone, so a passphrase stays the fallback.
/// Resetting a forgotten passphrase accepts the computer's own password too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    Unlock,
    Reset,
}

/// What the OS calls its sign-in check, or None where there is none.
pub fn auth_name() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        Some("Touch ID")
    } else if cfg!(windows) {
        Some("Windows Hello")
    } else {
        None
    }
}

/// Whether this computer can run the check now, for example has Touch ID set up.
pub async fn available(check: Check) -> bool {
    tokio::task::spawn_blocking(move || imp::available(check))
        .await
        .unwrap_or(false)
}

/// Asks the OS to check who is at the computer. `window` is the native window handle the
/// prompt belongs to, where the OS wants one.
pub async fn verify(check: Check, reason: String, window: Option<isize>) -> Result<bool, String> {
    tokio::task::spawn_blocking(move || imp::verify(check, &reason, window))
        .await
        .map_err(|e| e.to_string())?
}

/// Whether the OS screen is locked right now. False when the OS can't tell.
pub async fn screen_locked() -> bool {
    imp::screen_locked().await
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::c_void;
    use std::sync::mpsc;

    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_core_foundation::{CFBoolean, CFString};
    use objc2_core_graphics::CGSessionCopyCurrentDictionary;
    use objc2_foundation::{NSError, NSString};
    use objc2_local_authentication::{LAContext, LAPolicy};

    use super::Check;

    fn policy(check: Check) -> LAPolicy {
        match check {
            Check::Unlock => LAPolicy::DeviceOwnerAuthenticationWithBiometrics,
            Check::Reset => LAPolicy::DeviceOwnerAuthentication,
        }
    }

    pub fn available(check: Check) -> bool {
        let context = unsafe { LAContext::new() };
        unsafe { context.canEvaluatePolicy_error(policy(check)) }.is_ok()
    }

    pub fn verify(check: Check, reason: &str, _window: Option<isize>) -> Result<bool, String> {
        let context = unsafe { LAContext::new() };
        let (tx, rx) = mpsc::channel();
        let reply = RcBlock::new(move |ok: Bool, _error: *mut NSError| {
            let _ = tx.send(ok.as_bool());
        });
        unsafe {
            context.evaluatePolicy_localizedReason_reply(
                policy(check),
                &NSString::from_str(reason),
                &reply,
            )
        };
        rx.recv().map_err(|e| e.to_string())
    }

    pub async fn screen_locked() -> bool {
        let Some(session) = CGSessionCopyCurrentDictionary() else {
            return false;
        };
        let key = CFString::from_static_str("CGSSessionScreenIsLocked");
        let value = unsafe { session.value((&*key as *const CFString).cast::<c_void>()) };
        if value.is_null() {
            return false;
        }
        // The key only appears while locked, and then holds true.
        unsafe { &*value.cast::<CFBoolean>() }.as_bool()
    }
}

#[cfg(windows)]
mod imp {
    use windows::Security::Credentials::UI::{
        UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
    };
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_SWITCHDESKTOP, OpenInputDesktop, SwitchDesktop,
    };
    use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
    use windows::core::HSTRING;
    use windows_future::IAsyncOperation;

    use super::Check;

    pub fn available(_check: Check) -> bool {
        UserConsentVerifier::CheckAvailabilityAsync()
            .and_then(|op| op.join())
            .is_ok_and(|a| a == UserConsentVerifierAvailability::Available)
    }

    pub fn verify(_check: Check, reason: &str, window: Option<isize>) -> Result<bool, String> {
        let message = HSTRING::from(reason);
        let op: IAsyncOperation<UserConsentVerificationResult> = match window {
            // Ties the prompt to the window so it shows in front of it.
            Some(hwnd) => {
                let interop =
                    windows::core::factory::<UserConsentVerifier, IUserConsentVerifierInterop>()
                        .map_err(|e| e.to_string())?;
                unsafe { interop.RequestVerificationForWindowAsync(HWND(hwnd as _), &message) }
                    .map_err(|e| e.to_string())?
            }
            None => UserConsentVerifier::RequestVerificationAsync(&message)
                .map_err(|e| e.to_string())?,
        };
        let result = op.join().map_err(|e| e.to_string())?;
        Ok(result == UserConsentVerificationResult::Verified)
    }

    pub async fn screen_locked() -> bool {
        // The lock screen owns the input desktop, so the app can't open or switch to it.
        let Ok(desktop) =
            (unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_SWITCHDESKTOP) })
        else {
            return true;
        };
        let switched = unsafe { SwitchDesktop(desktop) }.is_ok();
        let _ = unsafe { CloseDesktop(desktop) };
        !switched
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    use tokio::sync::OnceCell;

    use super::Check;

    pub fn available(_check: Check) -> bool {
        false
    }

    pub fn verify(_check: Check, _reason: &str, _window: Option<isize>) -> Result<bool, String> {
        Err("This computer has no sign-in check QueryTap can use.".into())
    }

    static SESSION: OnceCell<Option<zbus::Proxy<'static>>> = OnceCell::const_new();

    /// Asks logind whether the session's screen is locked. The proxy keeps the value up to
    /// date from logind's change signals, so most calls don't touch the bus.
    pub async fn screen_locked() -> bool {
        let session = SESSION
            .get_or_init(|| async {
                let connection = zbus::Connection::system().await.ok()?;
                zbus::Proxy::new(
                    &connection,
                    "org.freedesktop.login1",
                    "/org/freedesktop/login1/session/auto",
                    "org.freedesktop.login1.Session",
                )
                .await
                .ok()
            })
            .await;
        match session {
            Some(proxy) => proxy
                .get_property::<bool>("LockedHint")
                .await
                .unwrap_or(false),
            None => false,
        }
    }
}
