//! Fork: the microphones the tray's microphone submenu offers.
//!
//! Listing devices goes through CoreAudio and can take a moment, and the tray
//! menu is recomputed after every recording, so on macOS the list is cached
//! and dropped only when CoreAudio reports that the device list or the default
//! input changed (AirPods connecting, a USB mic unplugged). That notification
//! also refreshes the tray, so the menu follows devices coming and going
//! without polling. Elsewhere there is no such listener, so the list is read
//! afresh each time the idle menu is computed.

use std::sync::Mutex;

/// Input devices by name, in system order, without duplicates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InputDevices {
    pub names: Vec<String>,
    /// The system default input, when the list says which it is.
    pub default_name: Option<String>,
}

static CACHE: Mutex<Option<InputDevices>> = Mutex::new(None);

pub fn list() -> InputDevices {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(devices) = cache.as_ref() {
        return devices.clone();
    }
    let devices = match handy_recorder::list_input_devices() {
        Ok(devices) => collect(
            devices
                .into_iter()
                // PulseAudio monitor sources record a speaker, not a mic.
                .filter(|d| !d.is_monitor)
                .map(|d| (d.name, d.is_default)),
        ),
        Err(err) => {
            log::warn!("Could not list microphones for the tray: {err}");
            // Not cached, so the next menu computation tries again.
            return InputDevices::default();
        }
    };
    if cfg!(target_os = "macos") {
        *cache = Some(devices.clone());
    }
    devices
}

fn collect(devices: impl Iterator<Item = (String, bool)>) -> InputDevices {
    let mut result = InputDevices::default();
    for (name, is_default) in devices {
        if is_default && result.default_name.is_none() {
            result.default_name = Some(name.clone());
        }
        if !result.names.contains(&name) {
            result.names.push(name);
        }
    }
    result
}

/// Drop the cached list and refresh the tray when CoreAudio reports a change
/// to the device list or the default input.
#[cfg(target_os = "macos")]
pub fn watch(app: &tauri::AppHandle) {
    use objc2_core_audio::{
        kAudioHardwarePropertyDefaultInputDevice, kAudioHardwarePropertyDevices,
        kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal,
        kAudioObjectSystemObject, AudioObjectAddPropertyListener, AudioObjectID,
        AudioObjectPropertyAddress,
    };
    use std::ffi::c_void;
    use std::ptr::NonNull;
    use std::sync::OnceLock;

    static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
    if APP.set(app.clone()).is_err() {
        return; // Already watching.
    }

    unsafe extern "C-unwind" fn changed(
        _object: AudioObjectID,
        _count: u32,
        _addresses: NonNull<AudioObjectPropertyAddress>,
        _data: *mut c_void,
    ) -> i32 {
        *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if let Some(app) = APP.get() {
            // Not on CoreAudio's notification thread: recomputing the menu
            // lists the devices again through CoreAudio.
            let app = app.clone();
            std::thread::spawn(move || crate::tray::update_tray_menu(&app));
        }
        0
    }

    for selector in [
        kAudioHardwarePropertyDevices,
        kAudioHardwarePropertyDefaultInputDevice,
    ] {
        let address = AudioObjectPropertyAddress {
            mSelector: selector,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        // SAFETY: CoreAudio copies the address; the listener is a plain
        // function that lives for the whole process and uses no client data.
        let status = unsafe {
            AudioObjectAddPropertyListener(
                kAudioObjectSystemObject as AudioObjectID,
                NonNull::from(&address),
                Some(changed),
                std::ptr::null_mut(),
            )
        };
        if status != 0 {
            log::warn!("Could not watch audio device changes (OSStatus {status})");
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn watch(_app: &tauri::AppHandle) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_keeps_order_drops_repeats_and_finds_the_default() {
        let devices = collect(
            [
                ("AirPods".to_string(), true),
                ("MacBook Pro Microphone".to_string(), false),
                ("AirPods".to_string(), false),
            ]
            .into_iter(),
        );
        assert_eq!(devices.names, ["AirPods", "MacBook Pro Microphone"]);
        assert_eq!(devices.default_name.as_deref(), Some("AirPods"));
        assert_eq!(collect(std::iter::empty()), InputDevices::default());
    }
}
