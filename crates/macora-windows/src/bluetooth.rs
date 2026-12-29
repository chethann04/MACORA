//! Live Bluetooth radio & connected device count via documented `bluetoothapis.dll`.

use macora_core::BluetoothSnapshot;

#[cfg(windows)]
pub fn query_bluetooth_status() -> BluetoothSnapshot {
    use windows::Win32::Devices::Bluetooth::{
        BLUETOOTH_DEVICE_INFO, BLUETOOTH_DEVICE_SEARCH_PARAMS, BLUETOOTH_FIND_RADIO_PARAMS,
        BluetoothFindDeviceClose, BluetoothFindFirstDevice, BluetoothFindFirstRadio,
        BluetoothFindNextDevice, BluetoothFindRadioClose,
    };
    use windows::Win32::Foundation::{CloseHandle, HANDLE};

    let radio_params = BLUETOOTH_FIND_RADIO_PARAMS {
        dwSize: core::mem::size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32,
    };
    let mut radio = HANDLE::default();
    let Ok(find_radio) = (unsafe { BluetoothFindFirstRadio(&radio_params, &mut radio) }) else {
        return BluetoothSnapshot::default();
    };
    unsafe {
        let _ = BluetoothFindRadioClose(find_radio);
    }

    if radio.0.is_null() {
        return BluetoothSnapshot::default();
    }

    let search = BLUETOOTH_DEVICE_SEARCH_PARAMS {
        dwSize: core::mem::size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
        fReturnAuthenticated: true.into(),
        fReturnRemembered: true.into(),
        fReturnUnknown: false.into(),
        fReturnConnected: true.into(),
        fIssueInquiry: false.into(),
        cTimeoutMultiplier: 0,
        hRadio: radio,
    };

    let mut connected_devices: u32 = 0;
    let mut info = BLUETOOTH_DEVICE_INFO {
        dwSize: core::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32,
        ..Default::default()
    };

    if let Ok(find_dev) = unsafe { BluetoothFindFirstDevice(&search, &mut info) } {
        loop {
            if info.fConnected.as_bool() {
                connected_devices += 1;
            }
            if unsafe { BluetoothFindNextDevice(find_dev, &mut info).is_err() } {
                break;
            }
        }
        unsafe {
            let _ = BluetoothFindDeviceClose(find_dev);
        }
    }

    unsafe {
        let _ = CloseHandle(radio);
    }

    BluetoothSnapshot {
        radio_present: true,
        enabled: true,
        connected_devices,
    }
}

#[cfg(not(windows))]
pub fn query_bluetooth_status() -> BluetoothSnapshot {
    BluetoothSnapshot::default()
}
