//! Power and battery status wrapper over `GetSystemPowerStatus`.

use macora_core::PowerSnapshot;

#[cfg(windows)]
pub fn query_power_status() -> PowerSnapshot {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

    let mut status = SYSTEM_POWER_STATUS::default();
    let ok = unsafe { GetSystemPowerStatus(&mut status).is_ok() };
    if !ok {
        return PowerSnapshot::default();
    }

    let on_ac = status.ACLineStatus == 1;
    let battery_percent = if status.BatteryLifePercent <= 100 {
        Some(status.BatteryLifePercent)
    } else {
        None
    };
    let charging = (status.BatteryFlag & 8) != 0;
    let battery_saver = (status.SystemStatusFlag & 1) != 0;

    PowerSnapshot {
        on_ac,
        battery_percent,
        charging,
        battery_saver,
    }
}

#[cfg(not(windows))]
pub fn query_power_status() -> PowerSnapshot {
    PowerSnapshot::default()
}
