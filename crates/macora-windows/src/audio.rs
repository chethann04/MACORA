//! Core Audio endpoint volume & mute wrapper (`IAudioEndpointVolume`).

#[cfg(windows)]
mod imp {
    use crate::error::WinError;
    use macora_core::AudioSnapshot;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    };

    /// RAII STA COM initializer for the Win32 UI thread.
    pub struct ComGuard {
        should_uninit: bool,
    }

    impl ComGuard {
        pub fn init_sta() -> Self {
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            // S_OK (0) or S_FALSE (1) require balanced CoUninitialize.
            Self {
                should_uninit: hr.0 == 0 || hr.0 == 1,
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    /// Lightweight wrapper over the default render audio endpoint.
    pub struct AudioController {
        endpoint: IAudioEndpointVolume,
    }

    impl AudioController {
        pub fn open_default() -> Result<Self, WinError> {
            unsafe {
                let enumerator: IMMDeviceEnumerator = CoCreateInstance(
                    &MMDeviceEnumerator,
                    None::<&windows_core::IUnknown>,
                    CLSCTX_ALL,
                )?;
                let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
                let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
                Ok(Self { endpoint })
            }
        }

        pub fn snapshot(&self) -> AudioSnapshot {
            unsafe {
                let volume_scalar = self
                    .endpoint
                    .GetMasterVolumeLevelScalar()
                    .unwrap_or(0.0)
                    .clamp(0.0, 1.0);
                let muted = self.endpoint.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                AudioSnapshot {
                    volume_scalar,
                    muted,
                    available: true,
                }
            }
        }

        pub fn set_volume_scalar(&self, level: f32) -> Result<(), WinError> {
            let clamped = level.clamp(0.0, 1.0);
            unsafe {
                self.endpoint
                    .SetMasterVolumeLevelScalar(clamped, core::ptr::null())?;
            }
            Ok(())
        }

        pub fn set_mute(&self, muted: bool) -> Result<(), WinError> {
            unsafe {
                self.endpoint.SetMute(muted, core::ptr::null())?;
            }
            Ok(())
        }

        pub fn toggle_mute(&self) -> Result<bool, WinError> {
            let current = self.snapshot().muted;
            let next = !current;
            self.set_mute(next)?;
            Ok(next)
        }
    }
}

#[cfg(windows)]
pub use imp::{AudioController, ComGuard};
