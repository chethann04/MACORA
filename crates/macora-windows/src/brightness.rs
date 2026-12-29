//! Instant built-in display brightness control via cached WMI COM (`root\WMI`).
//!
//! Connects once to `IWbemServices` instead of spawning PowerShell on slider drags, giving
//! smooth sub-millisecond reads and writes on laptops supporting `WmiMonitorBrightness`.

use macora_core::BrightnessSnapshot;

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::error::WinError;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoSetProxyBlanket,
        EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
    };
    use windows::Win32::System::Variant::{VT_UI1, VariantClear, VARIANT};
    use windows::Win32::System::Wmi::{
        IWbemClassObject, IWbemContext, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY,
        WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE, WbemLocator,
    };
    use windows_core::{BSTR, IUnknown, PCWSTR, w};

    // Keep unused import suppression clean.
    const _CHECK: i32 = COINIT_MULTITHREADED.0;
    const RPC_C_AUTHN_WINNT: u32 = 10;
    const RPC_C_AUTHZ_NONE: u32 = 0;

    /// Cached WMI COM handle for fast built-in laptop panel brightness reads/writes.
    pub struct BrightnessController {
        services: Option<IWbemServices>,
        instance_path: Option<String>,
        method_class: Option<IWbemClassObject>,
        method_in_sig: Option<IWbemClassObject>,
    }

    impl Default for BrightnessController {
        fn default() -> Self {
            Self::new()
        }
    }

    impl BrightnessController {
        pub fn new() -> Self {
            let mut ctrl = Self {
                services: None,
                instance_path: None,
                method_class: None,
                method_in_sig: None,
            };
            ctrl.try_connect();
            ctrl
        }

        fn try_connect(&mut self) {
            unsafe {
                let Ok(locator): Result<IWbemLocator, _> = CoCreateInstance(
                    &WbemLocator,
                    None::<&IUnknown>,
                    CLSCTX_INPROC_SERVER,
                ) else {
                    return;
                };
                let ns = BSTR::from("ROOT\\WMI");
                let empty = BSTR::new();
                let Ok(services) = locator.ConnectServer(
                    &ns,
                    &empty,
                    &empty,
                    &empty,
                    0,
                    &empty,
                    None::<&IWbemContext>,
                ) else {
                    return;
                };
                // Apply standard WMI proxy blanket (ignore failure if already set).
                let _ = CoSetProxyBlanket(
                    &services,
                    RPC_C_AUTHN_WINNT,
                    RPC_C_AUTHZ_NONE,
                    PCWSTR::null(),
                    RPC_C_AUTHN_LEVEL_CALL,
                    RPC_C_IMP_LEVEL_IMPERSONATE,
                    None,
                    EOAC_NONE,
                );

                // Resolve active WmiMonitorBrightnessMethods instance path once.
                let wql = BSTR::from("WQL");
                let q = BSTR::from("SELECT InstanceName FROM WmiMonitorBrightnessMethods");
                if let Ok(en) = services.ExecQuery(
                    &wql,
                    &q,
                    WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                    None::<&IWbemContext>,
                ) {
                    let mut objs: [Option<IWbemClassObject>; 1] = [None];
                    let mut returned = 0u32;
                    if en.Next(WBEM_INFINITE, &mut objs, &mut returned).is_ok() && returned > 0 {
                        if let Some(obj) = objs[0].take() {
                            let mut val = VARIANT::default();
                            if obj.Get(w!("InstanceName"), 0, &mut val, None, None).is_ok() {
                                let name = variant_to_string(&val);
                                let _ = VariantClear(&mut val);
                                if let Some(inst) = name {
                                    let escaped = inst.replace('\\', "\\\\");
                                    self.instance_path = Some(format!(
                                        "WmiMonitorBrightnessMethods.InstanceName=\"{escaped}\""
                                    ));
                                }
                            }
                        }
                    }
                }

                // Cache WmiSetBrightness input parameter signature once.
                let cls_name = BSTR::from("WmiMonitorBrightnessMethods");
                let mut cls_opt: Option<IWbemClassObject> = None;
                if services
                    .GetObject(
                        &cls_name,
                        windows::Win32::System::Wmi::WBEM_GENERIC_FLAG_TYPE(0),
                        None::<&IWbemContext>,
                        Some(&mut cls_opt),
                        None,
                    )
                    .is_ok()
                {
                    if let Some(cls) = cls_opt {
                        let mut in_sig: Option<IWbemClassObject> = None;
                        if cls
                            .GetMethod(w!("WmiSetBrightness"), 0, &mut in_sig, core::ptr::null_mut())
                            .is_ok()
                        {
                            self.method_in_sig = in_sig;
                        }
                        self.method_class = Some(cls);
                    }
                }

                self.services = Some(services);
            }
        }

        pub fn snapshot(&self) -> BrightnessSnapshot {
            let Some(ref services) = self.services else {
                return BrightnessSnapshot::default();
            };
            unsafe {
                let wql = BSTR::from("WQL");
                let q = BSTR::from("SELECT CurrentBrightness FROM WmiMonitorBrightness");
                let Ok(en) = services.ExecQuery(
                    &wql,
                    &q,
                    WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                    None::<&IWbemContext>,
                ) else {
                    return BrightnessSnapshot::default();
                };
                let mut objs: [Option<IWbemClassObject>; 1] = [None];
                let mut returned = 0u32;
                if en.Next(WBEM_INFINITE, &mut objs, &mut returned).is_ok() && returned > 0 {
                    if let Some(obj) = objs[0].take() {
                        let mut val = VARIANT::default();
                        if obj
                            .Get(w!("CurrentBrightness"), 0, &mut val, None, None)
                            .is_ok()
                        {
                            let level = variant_to_u8(&val);
                            let _ = VariantClear(&mut val);
                            if let Some(pct) = level {
                                return BrightnessSnapshot {
                                    available: true,
                                    level_percent: pct.min(100),
                                };
                            }
                        }
                    }
                }
            }
            BrightnessSnapshot::default()
        }

        pub fn set_brightness(&self, percent: u8) -> Result<(), WinError> {
            let pct = percent.min(100);
            let (Some(services), Some(path), Some(in_sig)) = (
                self.services.as_ref(),
                self.instance_path.as_ref(),
                self.method_in_sig.as_ref(),
            ) else {
                return Err(WinError::api(
                    "WmiSetBrightness",
                    "display brightness WMI interface unavailable",
                ));
            };
            unsafe {
                let params = in_sig.SpawnInstance(0)?;
                let mut v_timeout = make_u32_variant(1);
                let mut v_brightness = make_u8_variant(pct);
                let r1 = params.Put(w!("Timeout"), 0, &v_timeout, 0);
                let r2 = params.Put(w!("Brightness"), 0, &v_brightness, 0);
                let _ = VariantClear(&mut v_timeout);
                let _ = VariantClear(&mut v_brightness);
                r1?;
                r2?;

                let obj_path = BSTR::from(path.as_str());
                let method = BSTR::from("WmiSetBrightness");
                services.ExecMethod(
                    &obj_path,
                    &method,
                    windows::Win32::System::Wmi::WBEM_GENERIC_FLAG_TYPE(0),
                    None::<&IWbemContext>,
                    &params,
                    None,
                    None,
                )?;
            }
            Ok(())
        }
    }

    fn make_u8_variant(val: u8) -> VARIANT {
        let mut v = VARIANT::default();
        unsafe {
            let inner = &mut v.Anonymous.Anonymous;
            inner.vt = VT_UI1;
            inner.Anonymous.bVal = val;
        }
        v
    }

    fn make_u32_variant(val: u32) -> VARIANT {
        use windows::Win32::System::Variant::VT_I4;
        let mut v = VARIANT::default();
        unsafe {
            let inner = &mut v.Anonymous.Anonymous;
            inner.vt = VT_I4;
            inner.Anonymous.lVal = val as i32;
        }
        v
    }

    fn variant_to_u8(v: &VARIANT) -> Option<u8> {
        use windows::Win32::System::Variant::{VT_I4, VT_UI4};
        unsafe {
            let inner = &v.Anonymous.Anonymous;
            match inner.vt {
                x if x == VT_UI1 => Some(inner.Anonymous.bVal),
                x if x == VT_I4 => Some(inner.Anonymous.lVal.clamp(0, 100) as u8),
                x if x == VT_UI4 => Some(inner.Anonymous.ulVal.min(100) as u8),
                _ => None,
            }
        }
    }

    fn variant_to_string(v: &VARIANT) -> Option<String> {
        use windows::Win32::System::Variant::VT_BSTR;
        unsafe {
            let inner = &v.Anonymous.Anonymous;
            if inner.vt == VT_BSTR {
                let s = String::from_utf16_lossy(&*inner.Anonymous.bstrVal);
                if !s.is_empty() {
                    return Some(s);
                }
            }
            None
        }
    }
}

#[cfg(windows)]
pub use imp::BrightnessController;
