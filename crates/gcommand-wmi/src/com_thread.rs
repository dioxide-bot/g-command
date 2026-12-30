//! Dedicated single-threaded COM MTA (`COINIT_MULTITHREADED`) worker for Dell WMI.
//!
//! Why a dedicated OS thread?
//! - Desktop UI frameworks (Tauri/WebView2) initialize the main thread as COM STA.
//!   Invoking `IWbemServices` from arbitrary Tokio worker threads risks `RPC_E_CHANGED_MODE`
//!   or deadlocks.
//! - Serializing all `AWCCWmiMethodFunction` calls through one bounded channel naturally
//!   enforces the 250 ms Embedded Controller write cooldown (`WMI_WRITE_COOLDOWN_MS`),
//!   bounded request timeouts, bounded transient retries, and clean shutdown on `Drop`.

use std::collections::HashMap;
use std::sync::mpsc::{self, SyncSender};
use std::sync::Mutex;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gcommand_core::error::{CoreError, CoreResult};
use gcommand_core::safety::WMI_WRITE_COOLDOWN_MS;
use windows::core::{w, BSTR, HRESULT, PCWSTR, VARIANT};
use windows::Win32::Foundation::{RPC_E_TOO_LATE, S_FALSE, S_OK};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoInitializeSecurity, CoSetProxyBlanket, CoUninitialize,
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Ole::{SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound};
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::{VT_ARRAY, VT_BSTR, VT_I2, VT_I4, VT_UI1, VT_UI2, VT_UI4};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_E_ACCESS_DENIED,
    WBEM_E_NOT_FOUND, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY,
    WBEM_FLAG_RETURN_WBEM_COMPLETE, WBEM_GENERIC_FLAG_TYPE, WBEM_INFINITE,
};

use crate::controller::{DcimOcProbe, SystemDmiInfo, WmiTransport};
use crate::protocol::{AwccMethod, WmiCommand};

/// Bounded channel capacity for serialized WMI requests.
const REQUEST_CHANNEL_CAPACITY: usize = 32;
/// Default per-request wait timeout on the caller side.
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// Maximum number of retry attempts for transient WMI/COM failures.
const MAX_TRANSIENT_RETRIES: u8 = 2;
/// Delay between transient retry attempts.
const TRANSIENT_RETRY_BACKOFF: Duration = Duration::from_millis(50);

enum ComRequest {
    ExecAwcc {
        cmd: WmiCommand,
        reply: SyncSender<CoreResult<u32>>,
    },
    HasMethod {
        method: AwccMethod,
        reply: SyncSender<CoreResult<bool>>,
    },
    ReadDmiInfo {
        reply: SyncSender<CoreResult<SystemDmiInfo>>,
    },
    ProbeDcimOc {
        reply: SyncSender<DcimOcProbe>,
    },
    Shutdown,
}

/// Thread-safe handle to the dedicated Windows COM MTA WMI worker thread.
pub struct ComWmiTransport {
    tx: Mutex<Option<SyncSender<ComRequest>>>,
    join_handle: Mutex<Option<JoinHandle<()>>>,
    timeout: Duration,
}

impl ComWmiTransport {
    /// Spawn the dedicated COM MTA worker thread and connect to `root\WMI` (`AWCCWmiMethodFunction`).
    pub fn connect() -> CoreResult<Self> {
        Self::connect_with_timeout(DEFAULT_REQUEST_TIMEOUT)
    }

    /// Spawn the dedicated COM MTA worker thread with a custom per-request timeout.
    pub fn connect_with_timeout(timeout: Duration) -> CoreResult<Self> {
        let (req_tx, req_rx) = mpsc::sync_channel::<ComRequest>(REQUEST_CHANNEL_CAPACITY);
        let (init_tx, init_rx) = mpsc::sync_channel::<CoreResult<()>>(1);

        let handle = thread::Builder::new()
            .name("gcommand-wmi-com".to_string())
            .spawn(move || {
                worker_thread_main(req_rx, init_tx);
            })
            .map_err(|e| CoreError::Internal(format!("failed to spawn WMI COM thread: {e}")))?;

        match init_rx.recv_timeout(timeout) {
            Ok(Ok(())) => Ok(Self {
                tx: Mutex::new(Some(req_tx)),
                join_handle: Mutex::new(Some(handle)),
                timeout,
            }),
            Ok(Err(err)) => {
                let _ = handle.join();
                Err(err)
            }
            Err(_) => Err(CoreError::WmiError(
                "timed out initializing Dell AWCC COM WMI worker thread".to_string(),
            )),
        }
    }

    fn send_request<T>(
        &self,
        build: impl FnOnce(SyncSender<T>) -> ComRequest,
        op_name: &str,
    ) -> CoreResult<T> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        {
            let guard = self
                .tx
                .lock()
                .map_err(|_| CoreError::Internal("WMI COM channel lock poisoned".to_string()))?;
            let Some(sender) = guard.as_ref() else {
                return Err(CoreError::WmiError(
                    "WMI COM worker thread has already shut down".to_string(),
                ));
            };
            sender.send(build(reply_tx)).map_err(|_| {
                CoreError::WmiError(format!(
                    "WMI COM worker thread disconnected before handling {op_name}"
                ))
            })?;
        }

        reply_rx
            .recv_timeout(self.timeout)
            .map_err(|e| CoreError::WmiError(format!("WMI COM request '{op_name}' timed out: {e}")))
    }
}

impl Drop for ComWmiTransport {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.tx.lock() {
            if let Some(sender) = guard.take() {
                let _ = sender.send(ComRequest::Shutdown);
            }
        }
        if let Ok(mut guard) = self.join_handle.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
    }
}

impl WmiTransport for ComWmiTransport {
    fn exec_awcc(&self, cmd: WmiCommand) -> CoreResult<u32> {
        let op_name = format!("{}(0x{:08X})", cmd.method.wmi_name(), cmd.arg2);
        self.send_request(|reply| ComRequest::ExecAwcc { cmd, reply }, &op_name)?
    }

    fn has_method(&self, method: AwccMethod) -> CoreResult<bool> {
        self.send_request(
            |reply| ComRequest::HasMethod { method, reply },
            method.wmi_name(),
        )?
    }

    fn read_dmi_info(&self) -> CoreResult<SystemDmiInfo> {
        self.send_request(|reply| ComRequest::ReadDmiInfo { reply }, "read_dmi_info")?
    }

    fn probe_dcim_oc(&self) -> DcimOcProbe {
        self.send_request(|reply| ComRequest::ProbeDcimOc { reply }, "probe_dcim_oc")
            .unwrap_or_default()
    }
}

// --- COM Thread Internals ---

struct ComInitGuard {
    initialized: bool,
}

impl ComInitGuard {
    fn init_mta() -> CoreResult<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == S_OK || hr == S_FALSE {
            // Configure COM security; RPC_E_TOO_LATE is expected if process already initialized it.
            let sec = unsafe {
                CoInitializeSecurity(
                    None,
                    -1,
                    None,
                    None,
                    RPC_C_AUTHN_LEVEL_DEFAULT,
                    RPC_C_IMP_LEVEL_IMPERSONATE,
                    None,
                    EOAC_NONE,
                    None,
                )
            };
            if let Err(err) = sec {
                if err.code() != RPC_E_TOO_LATE {
                    return Err(map_windows_err("CoInitializeSecurity", &err));
                }
            }
            Ok(Self { initialized: true })
        } else {
            Err(CoreError::WmiError(format!(
                "CoInitializeEx(COINIT_MULTITHREADED) failed with HRESULT 0x{:08X}",
                hr.0 as u32
            )))
        }
    }
}

impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.initialized {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct ComWmiSession {
    locator: IWbemLocator,
    wmi_services: IWbemServices,
    awcc_class: IWbemClassObject,
    awcc_instance_path: BSTR,
    cimv2_services: Option<IWbemServices>,
    method_in_sigs: HashMap<AwccMethod, Option<IWbemClassObject>>,
    last_write_at: Option<Instant>,
    write_cooldown: Duration,
}

impl ComWmiSession {
    fn open() -> CoreResult<Self> {
        let locator: IWbemLocator =
            unsafe { CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| map_windows_err("CoCreateInstance(WbemLocator)", &e))?;

        let wmi_services = connect_namespace(&locator, "root\\WMI")?;

        let mut awcc_class: Option<IWbemClassObject> = None;
        unsafe {
            wmi_services.GetObject(
                &BSTR::from("AWCCWmiMethodFunction"),
                WBEM_FLAG_RETURN_WBEM_COMPLETE,
                None,
                Some(&mut awcc_class),
                None,
            )
        }
        .map_err(|e| {
            if e.code() == HRESULT(WBEM_E_NOT_FOUND.0) {
                CoreError::HardwareUnavailable(
                    "Dell AWCCWmiMethodFunction WMI class not found in root\\WMI (not a supported Dell G-Series/Alienware system)".to_string(),
                )
            } else {
                map_windows_err("GetObject(AWCCWmiMethodFunction)", &e)
            }
        })?;

        let awcc_class = awcc_class.ok_or_else(|| {
            CoreError::HardwareUnavailable(
                "AWCCWmiMethodFunction class object was null".to_string(),
            )
        })?;

        let awcc_instance_path = find_awcc_instance_path(&wmi_services)?;
        let cimv2_services = connect_namespace(&locator, "root\\CIMV2").ok();

        Ok(Self {
            locator,
            wmi_services,
            awcc_class,
            awcc_instance_path,
            cimv2_services,
            method_in_sigs: HashMap::new(),
            last_write_at: None,
            write_cooldown: Duration::from_millis(WMI_WRITE_COOLDOWN_MS),
        })
    }

    fn get_method_in_signature(
        &mut self,
        method: AwccMethod,
    ) -> CoreResult<Option<IWbemClassObject>> {
        if let Some(cached) = self.method_in_sigs.get(&method) {
            return Ok(cached.clone());
        }

        let wide = to_wide_null(method.wmi_name());
        let mut in_sig: Option<IWbemClassObject> = None;
        let mut out_sig: Option<IWbemClassObject> = None;

        let res = unsafe {
            self.awcc_class.GetMethod(
                PCWSTR::from_raw(wide.as_ptr()),
                0,
                &mut in_sig,
                &mut out_sig,
            )
        };

        match res {
            Ok(()) => {
                self.method_in_sigs.insert(method, in_sig.clone());
                Ok(in_sig)
            }
            Err(e) if e.code() == HRESULT(WBEM_E_NOT_FOUND.0) => {
                self.method_in_sigs.insert(method, None);
                Ok(None)
            }
            Err(e) => Err(map_windows_err("GetMethod", &e)),
        }
    }

    fn has_method(&mut self, method: AwccMethod) -> CoreResult<bool> {
        Ok(self.get_method_in_signature(method)?.is_some())
    }

    fn exec_awcc(&mut self, cmd: WmiCommand) -> CoreResult<u32> {
        // Serialize and pace EC write operations so Dell EC firmware is never flooded.
        if cmd.is_write() {
            if let Some(last) = self.last_write_at {
                let elapsed = last.elapsed();
                if elapsed < self.write_cooldown {
                    thread::sleep(self.write_cooldown - elapsed);
                }
            }
        }

        let mut last_err: Option<CoreError> = None;
        for attempt in 0..=MAX_TRANSIENT_RETRIES {
            match self.exec_awcc_once(cmd) {
                Ok(argr) => {
                    if cmd.is_write() {
                        self.last_write_at = Some(Instant::now());
                    }
                    return Ok(argr);
                }
                Err(err) => {
                    let non_retryable = matches!(
                        err,
                        CoreError::PermissionDenied(_)
                            | CoreError::UnsupportedFeature(_)
                            | CoreError::HardwareUnavailable(_)
                    );
                    last_err = Some(err);
                    if non_retryable || attempt == MAX_TRANSIENT_RETRIES {
                        break;
                    }
                    thread::sleep(TRANSIENT_RETRY_BACKOFF);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| {
            CoreError::WmiError(format!("WMI invocation {} failed", cmd.method.wmi_name()))
        }))
    }

    fn exec_awcc_once(&mut self, cmd: WmiCommand) -> CoreResult<u32> {
        let Some(in_sig) = self.get_method_in_signature(cmd.method)? else {
            return Err(CoreError::UnsupportedFeature(format!(
                "WMI method '{}' is not exposed by this BIOS",
                cmd.method.wmi_name()
            )));
        };

        let in_instance =
            unsafe { in_sig.SpawnInstance(0) }.map_err(|e| map_windows_err("SpawnInstance", &e))?;

        // Dell AWCC MOF defines `[in] uint32 arg2` which maps to VT_I4 in COM Automation.
        let arg_var = VARIANT::from(cmd.arg2 as i32);
        unsafe { in_instance.Put(w!("arg2"), 0, &arg_var, 0) }
            .map_err(|e| map_windows_err("Put(arg2)", &e))?;

        let mut out_params: Option<IWbemClassObject> = None;
        unsafe {
            self.wmi_services.ExecMethod(
                &self.awcc_instance_path,
                &BSTR::from(cmd.method.wmi_name()),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                &in_instance,
                Some(&mut out_params),
                None,
            )
        }
        .map_err(|e| map_windows_err(cmd.method.wmi_name(), &e))?;

        let out_obj = out_params.ok_or_else(|| {
            CoreError::WmiError(format!(
                "{}(0x{:08X}) returned null outParams",
                cmd.method.wmi_name(),
                cmd.arg2
            ))
        })?;

        let mut ret_var = VARIANT::default();
        unsafe { out_obj.Get(w!("argr"), 0, &mut ret_var, None, None) }
            .map_err(|e| map_windows_err("Get(argr)", &e))?;

        variant_to_u32(&ret_var).ok_or_else(|| {
            CoreError::WmiError(format!(
                "{}(0x{:08X}) returned non-integer argr variant",
                cmd.method.wmi_name(),
                cmd.arg2
            ))
        })
    }

    fn read_dmi_info(&mut self) -> CoreResult<SystemDmiInfo> {
        if self.cimv2_services.is_none() {
            self.cimv2_services = Some(connect_namespace(&self.locator, "root\\CIMV2")?);
        }
        let Some(cimv2) = self.cimv2_services.as_ref() else {
            return Err(CoreError::WmiError("root\\CIMV2 unavailable".to_string()));
        };

        let mut info = SystemDmiInfo::default();

        // Read-only Win32_ComputerSystemProduct (intentionally skips IdentifyingNumber / Service Tag).
        if let Ok(Some(obj)) = exec_single_wql(
            cimv2,
            "SELECT Name, Vendor FROM Win32_ComputerSystemProduct",
        ) {
            if let Some(name) = get_string_prop(&obj, w!("Name")) {
                info.model = name.trim().to_string();
            }
            if let Some(vendor) = get_string_prop(&obj, w!("Vendor")) {
                info.vendor = vendor.trim().to_string();
            }
        }

        // Fallback to Win32_ComputerSystem if Name was empty.
        if info.model.is_empty() {
            if let Ok(Some(obj)) = exec_single_wql(
                cimv2,
                "SELECT Model, Manufacturer FROM Win32_ComputerSystem",
            ) {
                if let Some(model) = get_string_prop(&obj, w!("Model")) {
                    info.model = model.trim().to_string();
                }
                if info.vendor.is_empty() {
                    if let Some(mfr) = get_string_prop(&obj, w!("Manufacturer")) {
                        info.vendor = mfr.trim().to_string();
                    }
                }
            }
        }

        // Read-only BIOS version (intentionally skips SerialNumber).
        if let Ok(Some(obj)) = exec_single_wql(cimv2, "SELECT SMBIOSBIOSVersion FROM Win32_BIOS") {
            if let Some(ver) = get_string_prop(&obj, w!("SMBIOSBIOSVersion")) {
                info.bios_version = ver.trim().to_string();
            }
        }

        Ok(info)
    }

    fn probe_dcim_oc(&self) -> DcimOcProbe {
        let Ok(dcim) = connect_namespace(&self.locator, "root\\dcim\\sysman") else {
            return DcimOcProbe::default();
        };

        let mut report = DcimOcProbe {
            namespace_available: true,
            ..DcimOcProbe::default()
        };

        let Ok(enumerator) = (unsafe {
            dcim.ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from(
                    "SELECT AttributeName, CurrentValue, PossibleValues, PossibleValuesDescription FROM DCIM_BIOSEnumeration",
                ),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )
        }) else {
            return report;
        };

        loop {
            let mut objects = [None; 1];
            let mut returned = 0u32;
            let hr = unsafe { enumerator.Next(WBEM_INFINITE, &mut objects, &mut returned) };
            if hr.is_err() || returned == 0 {
                break;
            }
            let Some(obj) = objects[0].take() else {
                break;
            };

            let Some(attr_name) = get_string_prop(&obj, w!("AttributeName")) else {
                continue;
            };

            if !attr_name.to_ascii_lowercase().contains("overclock") {
                continue;
            }

            let cur_vals = get_string_list_prop(&obj, w!("CurrentValue"));
            let possible_vals = get_string_list_prop(&obj, w!("PossibleValues"));
            let possible_descs = get_string_list_prop(&obj, w!("PossibleValuesDescription"));

            let resolved_value = cur_vals.first().map(|raw| {
                possible_vals
                    .iter()
                    .position(|v| v.eq_ignore_ascii_case(raw))
                    .and_then(|idx| possible_descs.get(idx))
                    .cloned()
                    .unwrap_or_else(|| raw.clone())
            });

            let enabled = resolved_value.as_deref().and_then(parse_dcim_enabled_flag);

            report.attribute_name = Some(attr_name);
            report.current_value = resolved_value;
            report.overclocking_enabled = enabled;
            break;
        }

        report
    }
}

fn worker_thread_main(rx: mpsc::Receiver<ComRequest>, init_tx: SyncSender<CoreResult<()>>) {
    let _com_guard = match ComInitGuard::init_mta() {
        Ok(g) => g,
        Err(err) => {
            let _ = init_tx.send(Err(err));
            return;
        }
    };

    let mut session = match ComWmiSession::open() {
        Ok(s) => {
            let _ = init_tx.send(Ok(()));
            s
        }
        Err(err) => {
            let _ = init_tx.send(Err(err));
            return;
        }
    };

    while let Ok(req) = rx.recv() {
        match req {
            ComRequest::ExecAwcc { cmd, reply } => {
                let _ = reply.send(session.exec_awcc(cmd));
            }
            ComRequest::HasMethod { method, reply } => {
                let _ = reply.send(session.has_method(method));
            }
            ComRequest::ReadDmiInfo { reply } => {
                let _ = reply.send(session.read_dmi_info());
            }
            ComRequest::ProbeDcimOc { reply } => {
                let _ = reply.send(session.probe_dcim_oc());
            }
            ComRequest::Shutdown => break,
        }
    }
}

fn connect_namespace(locator: &IWbemLocator, namespace: &str) -> CoreResult<IWbemServices> {
    let services = unsafe {
        locator.ConnectServer(
            &BSTR::from(namespace),
            &BSTR::new(),
            &BSTR::new(),
            &BSTR::new(),
            0,
            &BSTR::new(),
            None,
        )
    }
    .map_err(|e| map_windows_err(&format!("ConnectServer({namespace})"), &e))?;

    unsafe {
        CoSetProxyBlanket(
            &services,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
    }
    .map_err(|e| map_windows_err(&format!("CoSetProxyBlanket({namespace})"), &e))?;

    Ok(services)
}

fn find_awcc_instance_path(services: &IWbemServices) -> CoreResult<BSTR> {
    let enumerator = unsafe {
        services.CreateInstanceEnum(
            &BSTR::from("AWCCWmiMethodFunction"),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )
    }
    .map_err(|e| map_windows_err("CreateInstanceEnum(AWCCWmiMethodFunction)", &e))?;

    let mut objects = [None; 1];
    let mut returned = 0u32;
    let hr = unsafe { enumerator.Next(WBEM_INFINITE, &mut objects, &mut returned) };
    if hr.is_err() || returned == 0 {
        return Err(CoreError::HardwareUnavailable(
            "no AWCCWmiMethodFunction instance found in root\\WMI".to_string(),
        ));
    }

    let instance = objects[0].take().ok_or_else(|| {
        CoreError::HardwareUnavailable("AWCCWmiMethodFunction instance was null".to_string())
    })?;

    let path = get_string_prop(&instance, w!("__Path")).ok_or_else(|| {
        CoreError::WmiError("failed to read __Path from AWCCWmiMethodFunction instance".to_string())
    })?;

    Ok(BSTR::from(path))
}

fn exec_single_wql(services: &IWbemServices, query: &str) -> CoreResult<Option<IWbemClassObject>> {
    let enumerator = unsafe {
        services.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from(query),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )
    }
    .map_err(|e| map_windows_err("ExecQuery", &e))?;

    let mut objects = [None; 1];
    let mut returned = 0u32;
    let hr = unsafe { enumerator.Next(WBEM_INFINITE, &mut objects, &mut returned) };
    if hr.is_err() || returned == 0 {
        return Ok(None);
    }
    Ok(objects[0].take())
}

fn get_string_prop(obj: &IWbemClassObject, name: PCWSTR) -> Option<String> {
    let mut var = VARIANT::default();
    if unsafe { obj.Get(name, 0, &mut var, None, None) }.is_err() {
        return None;
    }
    variant_to_string(&var)
}

fn get_string_list_prop(obj: &IWbemClassObject, name: PCWSTR) -> Vec<String> {
    let mut var = VARIANT::default();
    if unsafe { obj.Get(name, 0, &mut var, None, None) }.is_err() {
        return Vec::new();
    }
    variant_to_string_list(&var)
}

fn variant_to_u32(var: &VARIANT) -> Option<u32> {
    let raw = var.as_raw();
    let vt = unsafe { raw.Anonymous.Anonymous.vt };
    let val = unsafe { &raw.Anonymous.Anonymous.Anonymous };
    match windows::Win32::System::Variant::VARENUM(vt) {
        VT_I4 => Some(unsafe { val.lVal } as u32),
        VT_UI4 => Some(unsafe { val.ulVal }),
        VT_I2 => Some(unsafe { val.iVal } as u32),
        VT_UI2 => Some(u32::from(unsafe { val.uiVal })),
        VT_UI1 => Some(u32::from(unsafe { val.bVal })),
        VT_BSTR => variant_to_string(var).and_then(|s| s.trim().parse::<u32>().ok()),
        _ => None,
    }
}

fn variant_to_string(var: &VARIANT) -> Option<String> {
    if let Ok(bstr) = BSTR::try_from(var) {
        return Some(bstr.to_string());
    }
    variant_to_u32(var).map(|n| n.to_string())
}

fn variant_to_string_list(var: &VARIANT) -> Vec<String> {
    if let Some(single) = variant_to_string(var) {
        return vec![single];
    }

    let raw = var.as_raw();
    let vt = unsafe { raw.Anonymous.Anonymous.vt };
    if (vt & VT_ARRAY.0) == 0 {
        return Vec::new();
    }

    let elem_vt = vt & !VT_ARRAY.0;
    let psa_raw = unsafe { raw.Anonymous.Anonymous.Anonymous.parray };
    if psa_raw.is_null() {
        return Vec::new();
    }
    // SAFETY: `windows_core::imp::SAFEARRAY` and `Win32::System::Com::SAFEARRAY` are ABI-identical Win32 SAFEARRAY structs.
    let psa: *const windows::Win32::System::Com::SAFEARRAY = psa_raw.cast();

    let Ok(lbound) = (unsafe { SafeArrayGetLBound(psa, 1) }) else {
        return Vec::new();
    };
    let Ok(ubound) = (unsafe { SafeArrayGetUBound(psa, 1) }) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for idx in lbound..=ubound {
        if elem_vt == VT_BSTR.0 {
            let mut bstr = BSTR::new();
            let ptr: *mut BSTR = &mut bstr;
            if unsafe { SafeArrayGetElement(psa, &idx, ptr.cast()) }.is_ok() {
                out.push(bstr.to_string());
            }
        } else if elem_vt == VT_I4.0 {
            let mut v: i32 = 0;
            let ptr: *mut i32 = &mut v;
            if unsafe { SafeArrayGetElement(psa, &idx, ptr.cast()) }.is_ok() {
                out.push(v.to_string());
            }
        } else if elem_vt == VT_UI4.0 {
            let mut v: u32 = 0;
            let ptr: *mut u32 = &mut v;
            if unsafe { SafeArrayGetElement(psa, &idx, ptr.cast()) }.is_ok() {
                out.push(v.to_string());
            }
        }
    }
    out
}

fn parse_dcim_enabled_flag(value: &str) -> Option<bool> {
    let lower = value.trim().to_ascii_lowercase();
    if lower.contains("enable") || lower == "true" || lower == "on" {
        Some(true)
    } else if lower.contains("disable") || lower == "false" || lower == "off" {
        Some(false)
    } else {
        None
    }
}

fn map_windows_err(context: &str, err: &windows::core::Error) -> CoreError {
    if err.code() == HRESULT(WBEM_E_ACCESS_DENIED.0) {
        CoreError::PermissionDenied(format!(
            "{context}: administrator elevation (UAC) is required for root\\WMI access ({err})"
        ))
    } else {
        CoreError::WmiError(format!("{context} failed: {err}"))
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
