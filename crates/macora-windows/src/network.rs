//! Live Wi-Fi status via documented Windows Native Wi-Fi API (`wlanapi.dll`).

use macora_core::NetworkSnapshot;

#[cfg(windows)]
pub fn query_wifi_status() -> NetworkSnapshot {
    use core::ffi::c_void;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::NetworkManagement::WiFi::{
        WLAN_CONNECTION_ATTRIBUTES, WLAN_INTERFACE_INFO_LIST, WlanCloseHandle,
        WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanQueryInterface,
        wlan_interface_state_connected, wlan_intf_opcode_current_connection,
    };

    struct WlanHandle(HANDLE);
    impl Drop for WlanHandle {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = WlanCloseHandle(self.0, None);
                }
            }
        }
    }

    struct WlanMem(*mut c_void);
    impl Drop for WlanMem {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WlanFreeMemory(self.0);
                }
            }
        }
    }

    let mut negotiated: u32 = 0;
    let mut handle = HANDLE::default();
    let open_rc = unsafe { WlanOpenHandle(2, None, &mut negotiated, &mut handle) };
    if open_rc != 0 || handle.0.is_null() {
        return NetworkSnapshot::default();
    }
    let _guard = WlanHandle(handle);

    let mut list_ptr: *mut WLAN_INTERFACE_INFO_LIST = core::ptr::null_mut();
    let enum_rc = unsafe { WlanEnumInterfaces(handle, None, &mut list_ptr) };
    if enum_rc != 0 || list_ptr.is_null() {
        return NetworkSnapshot::default();
    }
    let _list_guard = WlanMem(list_ptr.cast());

    let count = unsafe { (*list_ptr).dwNumberOfItems as usize };
    if count == 0 {
        return NetworkSnapshot::default();
    }

    let info_base = unsafe { (*list_ptr).InterfaceInfo.as_ptr() };
    for idx in 0..count {
        let info = unsafe { &*info_base.add(idx) };
        if info.isState == wlan_interface_state_connected {
            let mut data_size: u32 = 0;
            let mut data_ptr: *mut c_void = core::ptr::null_mut();
            let q_rc = unsafe {
                WlanQueryInterface(
                    handle,
                    &info.InterfaceGuid,
                    wlan_intf_opcode_current_connection,
                    None,
                    &mut data_size,
                    &mut data_ptr,
                    None,
                )
            };
            if q_rc == 0 && !data_ptr.is_null() {
                let _data_guard = WlanMem(data_ptr);
                let conn = unsafe { &*(data_ptr as *const WLAN_CONNECTION_ATTRIBUTES) };
                let ssid_len = (conn.wlanAssociationAttributes.dot11Ssid.uSSIDLength as usize)
                    .min(conn.wlanAssociationAttributes.dot11Ssid.ucSSID.len());
                let raw_ssid = &conn.wlanAssociationAttributes.dot11Ssid.ucSSID[..ssid_len];
                let ssid = String::from_utf8_lossy(raw_ssid).trim().to_string();
                let sig = conn.wlanAssociationAttributes.wlanSignalQuality.min(100) as u8;
                return NetworkSnapshot {
                    adapter_present: true,
                    connected: true,
                    ssid: if ssid.is_empty() { None } else { Some(ssid) },
                    signal_percent: Some(sig),
                };
            }
            return NetworkSnapshot {
                adapter_present: true,
                connected: true,
                ssid: None,
                signal_percent: None,
            };
        }
    }

    NetworkSnapshot {
        adapter_present: true,
        connected: false,
        ssid: None,
        signal_percent: None,
    }
}

#[cfg(not(windows))]
pub fn query_wifi_status() -> NetworkSnapshot {
    NetworkSnapshot::default()
}
