//! Windows-only USB HID device discovery & I/O transport via official `windows` crate
//! (`setupapi.dll` + `hid.dll` + `kernel32.dll` — 100% ring-3 user-mode, Microsoft inbox
//! `hidclass.sys`, zero custom kernel drivers, Riot Vanguard & VAC safe).
//!
//! Strictly validates `(VID, PID, UsagePage, Usage, OutputReportByteLength,
//! FeatureReportByteLength)` via read-only metadata handles (`dwDesiredAccess = 0`) BEFORE
//! ever opening a read/write handle to a verified AlienFX V4 or Darfon V5 RGB interface.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::sync::Mutex;

use gcommand_core::{CoreError, CoreResult};
use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetFeature, HidD_GetHidGuid,
    HidD_GetInputReport, HidD_GetPreparsedData, HidD_SetFeature, HidD_SetOutputReport,
    HidP_GetCaps, HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS, PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_SEQUENTIAL_SCAN, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

use crate::controller::{classify_hid_device, HidDeviceInfo, HidTransport};

/// RAII wrapper for Win32 `HDEVINFO` returned by `SetupDiGetClassDevsW`.
struct DevInfoSetGuard(HDEVINFO);

impl Drop for DevInfoSetGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was created by `SetupDiGetClassDevsW` and is destroyed once.
            unsafe {
                let _ = SetupDiDestroyDeviceInfoList(self.0);
            }
        }
    }
}

/// RAII wrapper for a Win32 `HANDLE` returned by `CreateFileW`.
#[derive(Debug)]
struct OwnedHandle(HANDLE);

// SAFETY: Win32 file/HID handles are process-wide kernel object references safe to send across
// threads; all concurrent I/O on `WinHidTransport` is serialized by an internal `Mutex`.
unsafe impl Send for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` is an owned handle opened via `CreateFileW` and closed once.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// RAII wrapper for `PHIDP_PREPARSED_DATA` allocated by `HidD_GetPreparsedData`.
struct PreparsedDataGuard(PHIDP_PREPARSED_DATA);

impl Drop for PreparsedDataGuard {
    fn drop(&mut self) {
        if self.0 .0 != 0 {
            // SAFETY: `self.0` was allocated by `HidD_GetPreparsedData` and freed once.
            unsafe {
                let _ = HidD_FreePreparsedData(self.0);
            }
        }
    }
}

/// Open a Win32 HID device path with the specified `desired_access`.
fn open_hid_handle(device_path_wide: &[u16], desired_access: u32) -> CoreResult<OwnedHandle> {
    // SAFETY: `device_path_wide` is NUL-terminated UTF-16 from SetupAPI; standard Win32 flags.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(device_path_wide.as_ptr()),
            desired_access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_SEQUENTIAL_SCAN,
            None,
        )
    }
    .map_err(|e| CoreError::HidError(format!("CreateFileW failed for HID device: {e}")))?;

    Ok(OwnedHandle(handle))
}

/// Query `HidD_GetAttributes` and `HidD_GetPreparsedData`/`HidP_GetCaps` on an opened HID handle.
fn query_hid_info(handle: HANDLE, device_path: String) -> Option<HidDeviceInfo> {
    let mut attrs: HIDD_ATTRIBUTES = unsafe { zeroed() };
    attrs.Size = size_of::<HIDD_ATTRIBUTES>() as u32;

    // SAFETY: `attrs.Size` is properly initialized; `handle` is a valid HID handle.
    let ok = unsafe { HidD_GetAttributes(handle, &mut attrs) };
    if ok == 0 {
        return None;
    }

    let mut preparsed = PHIDP_PREPARSED_DATA(0);
    // SAFETY: `handle` is valid; `preparsed` receives an owned pointer freed by `PreparsedDataGuard`.
    let got_preparsed = unsafe { HidD_GetPreparsedData(handle, &mut preparsed) };
    if got_preparsed == 0 {
        return None;
    }
    let _preparsed_guard = PreparsedDataGuard(preparsed);

    let mut caps: HIDP_CAPS = unsafe { zeroed() };
    // SAFETY: `preparsed` is valid until `_preparsed_guard` drops.
    let status = unsafe { HidP_GetCaps(preparsed, &mut caps) };
    if status != HIDP_STATUS_SUCCESS {
        return None;
    }

    Some(HidDeviceInfo {
        vid: attrs.VendorID,
        pid: attrs.ProductID,
        usage_page: caps.UsagePage,
        usage: caps.Usage,
        input_report_byte_length: caps.InputReportByteLength,
        output_report_byte_length: caps.OutputReportByteLength,
        feature_report_byte_length: caps.FeatureReportByteLength,
        device_path,
    })
}

/// Enumerate all present Windows HID device interfaces and inspect their `(VID, PID,
/// UsagePage, Usage, ReportByteLengths)` metadata without requesting write access.
pub fn enumerate_hid_devices() -> CoreResult<Vec<(HidDeviceInfo, Vec<u16>)>> {
    // SAFETY: `HidD_GetHidGuid` has no preconditions and returns the system HID interface GUID.
    let hid_guid = unsafe { HidD_GetHidGuid() };

    // SAFETY: Standard SetupAPI enumeration of present HID interfaces.
    let dev_info_set = unsafe {
        SetupDiGetClassDevsW(
            Some(&hid_guid),
            PCWSTR::null(),
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    }
    .map_err(|e| CoreError::HidError(format!("SetupDiGetClassDevsW failed: {e}")))?;
    let dev_info = DevInfoSetGuard(dev_info_set);

    let mut results = Vec::new();
    let mut member_index: u32 = 0;

    loop {
        let mut iface_data: SP_DEVICE_INTERFACE_DATA = unsafe { zeroed() };
        iface_data.cbSize = size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;

        // SAFETY: `dev_info.0` is valid and `iface_data.cbSize` is initialized.
        let enum_res = unsafe {
            SetupDiEnumDeviceInterfaces(dev_info.0, None, &hid_guid, member_index, &mut iface_data)
        };
        if enum_res.is_err() {
            break;
        }
        member_index += 1;

        // First call: query required buffer size in bytes.
        let mut required_bytes: u32 = 0;
        // SAFETY: Passing `None` for output buffer queries `required_bytes`.
        let _ = unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                dev_info.0,
                &iface_data,
                None,
                0,
                Some(&mut required_bytes),
                None,
            )
        };
        if required_bytes < size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32 {
            continue;
        }

        // Allocate 4-byte aligned backing storage (`Vec<u32>`) for `SP_DEVICE_INTERFACE_DETAIL_DATA_W`.
        let u32_len = (required_bytes as usize).div_ceil(size_of::<u32>());
        let mut raw_buf = vec![0u32; u32_len];
        let detail_ptr = raw_buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
        // SAFETY: Buffer is 4-byte aligned and at least `size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>()` bytes.
        unsafe {
            (*detail_ptr).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
        }

        // SAFETY: `detail_ptr` points to a properly sized & aligned buffer with `cbSize` set.
        let detail_res = unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                dev_info.0,
                &iface_data,
                Some(detail_ptr),
                required_bytes,
                None,
                None,
            )
        };
        if detail_res.is_err() {
            continue;
        }

        // Extract the NUL-terminated UTF-16 `DevicePath` starting right after `cbSize: u32`.
        let path_byte_offset = size_of::<u32>();
        let max_u16_len = (required_bytes as usize).saturating_sub(path_byte_offset) / 2;
        // SAFETY: `DevicePath` lies inside `raw_buf` starting at `path_byte_offset`.
        let wide_slice = unsafe {
            let start = (raw_buf.as_ptr() as *const u8).add(path_byte_offset) as *const u16;
            std::slice::from_raw_parts(start, max_u16_len)
        };
        let nul_pos = wide_slice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(wide_slice.len());
        let mut path_wide = Vec::with_capacity(nul_pos + 1);
        path_wide.extend_from_slice(&wide_slice[..nul_pos]);
        path_wide.push(0);
        let path_string = String::from_utf16_lossy(&wide_slice[..nul_pos]);

        // Open with `dwDesiredAccess = 0` (metadata-only) to inspect attributes & caps safely.
        if let Ok(meta_handle) = open_hid_handle(&path_wide, 0) {
            if let Some(info) = query_hid_info(meta_handle.0, path_string) {
                results.push((info, path_wide));
            }
        }
    }

    Ok(results)
}

/// Enumerate all present HID descriptors (metadata only — ideal for sanitized diagnostics).
pub fn discover_hid_devices() -> CoreResult<Vec<HidDeviceInfo>> {
    Ok(enumerate_hid_devices()?
        .into_iter()
        .map(|(info, _)| info)
        .collect())
}

/// Live Windows USB HID transport backed by `hid.dll` (`HidD_SetOutputReport`,
/// `HidD_GetInputReport`, `HidD_SetFeature`, `HidD_GetFeature`).
#[derive(Debug)]
pub struct WinHidTransport {
    info: HidDeviceInfo,
    handle: Mutex<OwnedHandle>,
}

impl WinHidTransport {
    /// Discover and open the first strictly matching AlienFX V4 or Darfon V5 RGB HID interface.
    ///
    /// Returns `Ok(None)` gracefully when no supported RGB HID interface exists (e.g., on
    /// base single-color EC keyboards or non-Dell machines).
    pub fn open_first_rgb_device() -> CoreResult<Option<Self>> {
        let devices = enumerate_hid_devices()?;

        for (info, path_wide) in devices {
            if classify_hid_device(&info).is_none() {
                continue;
            }
            // Open verified RGB HID device with read/write access for report transfer.
            let access = GENERIC_READ.0 | GENERIC_WRITE.0;
            let handle = open_hid_handle(&path_wide, access)?;
            return Ok(Some(Self {
                info,
                handle: Mutex::new(handle),
            }));
        }

        Ok(None)
    }

    fn lock_handle(&self) -> CoreResult<std::sync::MutexGuard<'_, OwnedHandle>> {
        self.handle
            .lock()
            .map_err(|_| CoreError::Internal("WinHidTransport handle lock poisoned".to_string()))
    }
}

impl HidTransport for WinHidTransport {
    fn device_info(&self) -> Option<&HidDeviceInfo> {
        Some(&self.info)
    }

    fn set_output_report(&self, report: &[u8]) -> CoreResult<()> {
        let guard = self.lock_handle()?;
        let len = u32::try_from(report.len())
            .map_err(|_| CoreError::HidError("output report length exceeds u32".to_string()))?;
        // SAFETY: `guard.0` is an open HID handle; `report` is valid for `len` bytes.
        let ok = unsafe { HidD_SetOutputReport(guard.0, report.as_ptr() as *const c_void, len) };
        if ok == 0 {
            return Err(CoreError::HidError(format!(
                "HidD_SetOutputReport failed (len={len}, err={})",
                std::io::Error::last_os_error()
            )));
        }
        Ok(())
    }

    fn get_input_report(&self, buf: &mut [u8]) -> CoreResult<()> {
        let guard = self.lock_handle()?;
        let len = u32::try_from(buf.len())
            .map_err(|_| CoreError::HidError("input report length exceeds u32".to_string()))?;
        // SAFETY: `guard.0` is an open HID handle; `buf` is writable for `len` bytes.
        let ok = unsafe { HidD_GetInputReport(guard.0, buf.as_mut_ptr() as *mut c_void, len) };
        if ok == 0 {
            return Err(CoreError::HidError(format!(
                "HidD_GetInputReport failed (len={len}, err={})",
                std::io::Error::last_os_error()
            )));
        }
        Ok(())
    }

    fn set_feature_report(&self, report: &[u8]) -> CoreResult<()> {
        let guard = self.lock_handle()?;
        let len = u32::try_from(report.len())
            .map_err(|_| CoreError::HidError("feature report length exceeds u32".to_string()))?;
        // SAFETY: `guard.0` is an open HID handle; `report` is valid for `len` bytes.
        let ok = unsafe { HidD_SetFeature(guard.0, report.as_ptr() as *const c_void, len) };
        if ok == 0 {
            return Err(CoreError::HidError(format!(
                "HidD_SetFeature failed (len={len}, err={})",
                std::io::Error::last_os_error()
            )));
        }
        Ok(())
    }

    fn get_feature_report(&self, buf: &mut [u8]) -> CoreResult<()> {
        let guard = self.lock_handle()?;
        let len = u32::try_from(buf.len())
            .map_err(|_| CoreError::HidError("feature report length exceeds u32".to_string()))?;
        // SAFETY: `guard.0` is an open HID handle; `buf` is writable for `len` bytes.
        let ok = unsafe { HidD_GetFeature(guard.0, buf.as_mut_ptr() as *mut c_void, len) };
        if ok == 0 {
            return Err(CoreError::HidError(format!(
                "HidD_GetFeature failed (len={len}, err={})",
                std::io::Error::last_os_error()
            )));
        }
        Ok(())
    }
}
