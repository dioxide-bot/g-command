//! Structured error types and serializable IPC error payloads for G-Command.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Convenience result alias used across all `gcommand-*` crates.
pub type CoreResult<T> = Result<T, CoreError>;

/// Alias matching architecture documentation naming (`GCommandError`).
pub type GCommandError = CoreError;

/// Unified domain, hardware, safety, and persistence error type for G-Command.
#[derive(Debug, Error)]
pub enum CoreError {
    /// Target hardware subsystem or device was not detected.
    #[error("hardware unavailable: {0}")]
    HardwareUnavailable(String),

    /// Requested capability is not supported by this Dell G-Series SKU or BIOS.
    #[error("unsupported feature: {0}")]
    UnsupportedFeature(String),

    /// Administrative elevation (UAC) or OS privilege is required.
    #[error("permission denied: {0}")]
    PermissionDenied(String),

    /// Dell AWCC ACPI-WMI (`root\\WMI:AWCCWmiMethodFunction`) failure.
    #[error("WMI error: {0}")]
    WmiError(String),

    /// USB HID RGB controller (`AlienFX V4` / `Darfon V5`) failure.
    #[error("HID error: {0}")]
    HidError(String),

    /// NVIDIA NVAPI (`nvapi64.dll`) error.
    #[error("NVAPI error: {0}")]
    NvapiError(String),

    /// Windows Power Plan or `PERFBOOSTMODE` error.
    #[error("power control error: {0}")]
    PowerError(String),

    /// Safety boundary violated (e.g., attempted voltage modification or invalid parameters).
    #[error("safety violation: {0}")]
    SafetyViolation(String),

    /// An overclock preview is already active or required before confirming.
    #[error("overclock confirmation required")]
    OcConfirmationRequired,

    /// No pending overclock preview exists to confirm.
    #[error("no pending overclock change to confirm")]
    OcNoPendingChange,

    /// Dirty-shutdown OC lockfile was discovered on startup.
    #[error("dirty shutdown detected: {0}")]
    DirtyShutdownDetected(String),

    /// Requested profile ID does not exist.
    #[error("profile not found: {0}")]
    ProfileNotFound(String),

    /// Invalid profile mutation (e.g., attempting to delete a built-in profile).
    #[error("profile conflict: {0}")]
    ProfileConflict(String),

    /// Configuration validation or persistence error.
    #[error("config error: {0}")]
    ConfigError(String),

    /// Invalid input argument (e.g., malformed hex color).
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// Underlying filesystem or OS I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// JSON serialization / deserialization error.
    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    /// Unexpected internal error (e.g., poisoned lock).
    #[error("internal error: {0}")]
    Internal(String),
}

impl CoreError {
    /// Stable machine-readable error code for IPC/CLI consumers.
    pub fn code(&self) -> &'static str {
        match self {
            Self::HardwareUnavailable(_) => "HARDWARE_UNAVAILABLE",
            Self::UnsupportedFeature(_) => "UNSUPPORTED_FEATURE",
            Self::PermissionDenied(_) => "PERMISSION_DENIED",
            Self::WmiError(_) => "WMI_ERROR",
            Self::HidError(_) => "HID_ERROR",
            Self::NvapiError(_) => "NVAPI_ERROR",
            Self::PowerError(_) => "POWER_ERROR",
            Self::SafetyViolation(_) => "SAFETY_VIOLATION",
            Self::OcConfirmationRequired => "OC_CONFIRMATION_REQUIRED",
            Self::OcNoPendingChange => "OC_NO_PENDING_CHANGE",
            Self::DirtyShutdownDetected(_) => "DIRTY_SHUTDOWN_DETECTED",
            Self::ProfileNotFound(_) => "PROFILE_NOT_FOUND",
            Self::ProfileConflict(_) => "PROFILE_CONFLICT",
            Self::ConfigError(_) => "CONFIG_ERROR",
            Self::InvalidInput(_) => "INVALID_INPUT",
            Self::Io(_) => "IO_ERROR",
            Self::Serialization(_) => "SERIALIZATION_ERROR",
            Self::Internal(_) => "INTERNAL_ERROR",
        }
    }

    /// Whether the application can continue operating normally after this error.
    pub fn is_recoverable(&self) -> bool {
        !matches!(self, Self::Internal(_))
    }
}

/// Serializable error payload returned over Tauri IPC or CLI JSON output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorPayload {
    pub code: String,
    pub message: String,
    pub recoverable: bool,
}

impl From<&CoreError> for ErrorPayload {
    fn from(err: &CoreError) -> Self {
        Self {
            code: err.code().to_string(),
            message: err.to_string(),
            recoverable: err.is_recoverable(),
        }
    }
}

impl From<CoreError> for ErrorPayload {
    fn from(err: CoreError) -> Self {
        Self::from(&err)
    }
}
