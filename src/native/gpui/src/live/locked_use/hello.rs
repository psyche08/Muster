use super::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::{
    Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier},
    Win32::{Foundation::HWND, System::WinRT::IUserConsentVerifierInterop},
    core::{HSTRING, factory},
};
use windows_future::{AsyncStatus, IAsyncOperation};

pub(super) struct Prompt(IAsyncOperation<UserConsentVerificationResult>);

impl Prompt {
    pub(super) fn new(window: &Window, reason: &str) -> Option<Self> {
        let RawWindowHandle::Win32(h) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        let verifier = factory::<UserConsentVerifier, IUserConsentVerifierInterop>().ok()?;
        let message = HSTRING::from(reason);
        // SAFETY: on the UI thread, tied to the live requesting window. The
        // interop API returns an owned WinRT operation for this one prompt.
        unsafe {
            verifier.RequestVerificationForWindowAsync(HWND(h.hwnd.get() as *mut _), &message)
        }
        .ok()
        .map(Self)
    }

    pub(super) fn poll(&self) -> Option<bool> {
        match self.0.Status() {
            Ok(AsyncStatus::Started) => None,
            Ok(AsyncStatus::Completed) => Some(matches!(
                self.0.GetResults(),
                Ok(UserConsentVerificationResult::Verified)
            )),
            _ => Some(false),
        }
    }
}

impl Drop for Prompt {
    fn drop(&mut self) {
        if matches!(self.0.Status(), Ok(AsyncStatus::Started)) {
            let _ = self.0.Cancel();
        }
    }
}
