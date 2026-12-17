use hidapi::{DeviceInfo, HidApi, HidDevice, HidError};
use log::Level;

pub const PIX_VID: u16 = 0x093A;
pub const P274_REPORT_ID: u8 = 0x43;
pub const P239_REPORT_ID: u8 = 0x42;

// Standard HID Precision Touchpad (PTP) interface — every PTP-compliant touchpad
// reports on this usage. Only haptic touchpads expose the feature reports below.
const TOUCHPAD_USAGE_PAGE: u16 = 0x000D; // Digitizers
const TOUCHPAD_USAGE: u16 = 0x0005; // Touch Pad

// Haptic feedback intensity (HID Haptic page 0x0E, Usage 0x23 Intensity).
// Descriptor says logical range 0..100, but the Boreas haptic firmware
// only implements five steps: 0%, 25%, 50%, 75%, 100%.
const HAPTIC_INTENSITY_REPORT_ID: u8 = 0x09;
pub const HAPTIC_INTENSITY_LEVELS: [u8; 5] = [0, 25, 50, 75, 100];

// Button press threshold / click force (HID Digitizer page 0x0D, Usage 0xB0).
// Added in HUTRR11, included in HUT 1.4
// 2-bit field, firmware accepts 1=Low, 2=Medium, 3=High.
const CLICK_FORCE_REPORT_ID: u8 = 0x08;

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(u8)]
pub enum ClickForce {
    Low = 1,
    Medium = 2,
    High = 3,
}

/// Open the PTP HID interface of the touchpad. Note: every modern touchpad
/// exposes this interface; only haptic touchpads respond to the feature
/// reports used by `set_haptic_intensity` / `set_click_force`.
fn open_haptic_touchpad() -> Option<HidDevice> {
    let api = HidApi::new().ok()?;
    for dev_info in api.device_list() {
        if dev_info.usage_page() != TOUCHPAD_USAGE_PAGE || dev_info.usage() != TOUCHPAD_USAGE {
            continue;
        }
        debug!(
            "  Touchpad candidate {:04X}:{:04X} (Usage Page {:04X}, Usage {:04X})",
            dev_info.vendor_id(),
            dev_info.product_id(),
            dev_info.usage_page(),
            dev_info.usage()
        );
        if let Ok(device) = dev_info.open_device(&api) {
            return Some(device);
        }
    }
    None
}

// The firmware accepts SET_FEATURE for these reports but doesn't reply
// to GET_FEATURE, so both controls are write-only.

fn hid_err(message: impl Into<String>) -> HidError {
    HidError::HidApiError {
        message: message.into(),
    }
}

pub fn set_haptic_intensity(value: u8) -> Result<(), HidError> {
    if !HAPTIC_INTENSITY_LEVELS.contains(&value) {
        return Err(hid_err(format!(
            "Haptic intensity must be one of: {:?}",
            HAPTIC_INTENSITY_LEVELS
        )));
    }
    let device =
        open_haptic_touchpad().ok_or_else(|| hid_err("Could not find a haptic touchpad"))?;
    let buf = [HAPTIC_INTENSITY_REPORT_ID, value];
    debug!("  send_feature_report (haptic intensity) {:X?}", buf);
    device.send_feature_report(&buf)
}

pub fn set_click_force(force: ClickForce) -> Result<(), HidError> {
    let device =
        open_haptic_touchpad().ok_or_else(|| hid_err("Could not find a haptic touchpad"))?;
    // Field is 2 bits at the bottom of the report payload
    let buf = [CLICK_FORCE_REPORT_ID, force as u8];
    debug!("  send_feature_report (click force) {:X?}", buf);
    device.send_feature_report(&buf)
}

fn read_byte(device: &HidDevice, report_id: u8, addr: u8) -> Result<u8, HidError> {
    device.send_feature_report(&[report_id, addr, 0x10, 0])?;

    let mut buf = [0u8; 4];
    buf[0] = report_id;

    device.get_feature_report(&mut buf)?;
    Ok(buf[3])
}

fn read_239_ver(device: &HidDevice) -> Result<u16, HidError> {
    Ok(u16::from_le_bytes([
        read_byte(device, P239_REPORT_ID, 0x16)?,
        read_byte(device, P239_REPORT_ID, 0x18)?,
    ]))
}

fn read_274_ver(device: &HidDevice) -> Result<u16, HidError> {
    Ok(u16::from_le_bytes([
        read_byte(device, P274_REPORT_ID, 0xb2)?,
        read_byte(device, P274_REPORT_ID, 0xb3)?,
    ]))
}

fn read_360_ver(device: &HidDevice) -> Result<u16, HidError> {
    Ok(u16::from_le_bytes([
        read_byte(device, P274_REPORT_ID, 0x7e)?,
        read_byte(device, P274_REPORT_ID, 0x7f)?,
    ]))
}

/// PixArt touchpads whose firmware version can be read
const FW_VER_PIDS: [u16; 5] = [0x0274, 0x0239, 0x0360, 0x0343, 0x1343];
/// Vendor-defined interface that answers the register reads
const VENDOR_USAGE_PAGE: u16 = 0xFF00;

/// Firmware version of the touchpad
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TouchpadFwVersion {
    /// HID product ID, which identifies the touchpad IC
    pub pid: u16,
    /// Firmware version, shown as four hex digits (`v{:04X}`)
    pub version: u16,
}

/// Find the vendor-defined interface of a supported touchpad
fn find_touchpad(api: &HidApi) -> Option<&DeviceInfo> {
    api.device_list().find(|dev_info| {
        let vid = dev_info.vendor_id();
        let pid = dev_info.product_id();
        let usage_page = dev_info.usage_page();

        debug!(
            "  Found {:04X}:{:04X} (Usage Page {:04X})",
            vid, pid, usage_page
        );
        if vid != PIX_VID || !FW_VER_PIDS.contains(&pid) {
            debug!(
                "  Skipping VID:PID. Expected {:04X}:{:04X?}",
                PIX_VID, FW_VER_PIDS
            );
            return false;
        }
        if usage_page != VENDOR_USAGE_PAGE {
            debug!("  Skipping usage page. Expected {:04X}", VENDOR_USAGE_PAGE);
            return false;
        }
        true
    })
}

fn read_fw_ver(device: &HidDevice, pid: u16) -> Result<u16, HidError> {
    match pid {
        0x0239 => read_239_ver(device),
        0x0274 | 0x0343 | 0x1343 => read_274_ver(device),
        0x0360 => read_360_ver(device),
        _ => Err(hid_err(format!("Unsupported touchpad {:04X}", pid))),
    }
}

/// Read the touchpad's firmware version.
///
/// Returns `Ok(None)` if there's no supported touchpad.
pub fn get_touchpad_fw_ver() -> Result<Option<TouchpadFwVersion>, HidError> {
    debug!("Looking for touchpad HID device");
    let api = HidApi::new()?;
    let Some(dev_info) = find_touchpad(&api) else {
        return Ok(None);
    };
    let pid = dev_info.product_id();
    let device = dev_info.open_device(&api)?;
    Ok(Some(TouchpadFwVersion {
        pid,
        version: read_fw_ver(&device, pid)?,
    }))
}

pub fn print_touchpad_fw_ver() -> Result<(), HidError> {
    debug!("Looking for touchpad HID device");
    let api = HidApi::new().inspect_err(|e| eprintln!("Failed to open hidapi. Error: {e}"))?;
    let Some(dev_info) = find_touchpad(&api) else {
        return Ok(());
    };
    let pid = dev_info.product_id();
    let hid_ver = dev_info.release_number();

    debug!("  Found matching touchpad HID device");
    let device = dev_info.open_device(&api)?;

    println!("Touchpad");
    info!("  IC Type:           {:04X}", pid);

    let ver = format!("{:04X}", read_fw_ver(&device, pid)?);
    println!("  Firmware Version: v{}", ver);

    if log_enabled!(Level::Debug) {
        println!("  Config space 1");
        print!("   ");
        for x in 0..16 {
            print!("0{:X} ", x);
        }
        println!();
        for y in 0..16 {
            print!("{:X}0 ", y);
            for x in 0..16 {
                print!("{:02X} ", read_byte(&device, 0x42, x + 16 * y)?);
            }
            println!();
        }
        println!("  Config space 2");
        print!("   ");
        for x in 0..16 {
            print!("0{:X} ", x);
        }
        println!();
        for y in 0..16 {
            print!("{:X}0 ", y);
            for x in 0..16 {
                print!("{:02X} ", read_byte(&device, 0x43, x + 16 * y)?);
            }
            println!();
        }
    }

    // Linux does not expose a useful version number for I2C HID devices
    #[cfg(target_os = "linux")]
    debug!("  HID Version        {:04X}", hid_ver);
    #[cfg(not(target_os = "linux"))]
    if ver != format!("{:04X}", hid_ver) || log_enabled!(Level::Debug) {
        println!("  HID Version       v{:04X}", hid_ver);
    }

    Ok(())
}
