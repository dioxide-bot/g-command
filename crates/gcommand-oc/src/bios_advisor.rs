//! Dell BIOS Overclocking Feature, WMI TCC Activation Offset, and Memory OC advisor.
//!
//! Combines safe user-mode WMI capabilities (`TccControl 0x1E`, `MemoryOCControl 0x17`,
//! optional read-only `root\dcim\sysman` Dell Command | Monitor presence) with accurate,
//! model-specific `F2` BIOS unlock guidance — with zero kernel drivers or MSR writes.

use gcommand_core::safety::clamp_tcc_offset;
use gcommand_core::types::{
    default_bios_unlock_instructions, BiosOcReport, BiosOcStatus, MemoryOcStatus, TccConfig,
};

/// Dell G-Series BIOS menu family inferred from DMI model name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DellModelFamily {
    /// Dell G15 5530 / G16 7630 (BIOS v1.2.1+ added `Performance -> Overclocking Feature` for HX CPUs).
    G15_5530OrG16_7630,
    /// Other modern Dell G15/G16 systems (`G15 5510/5511/5515/5520/5525/5535`, `G16 7620`).
    ModernG15OrG16,
    /// Legacy Dell G3 / G5 / G7 systems (`Advanced -> Performance Options` BIOS menu).
    LegacyGSeries,
    /// Unrecognized or non-Dell machine.
    Other,
}

/// Inputs collected from WMI / DMI / optional `root\dcim\sysman` for building a [`BiosOcReport`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BiosProbeInput {
    pub device_model: String,
    pub bios_version: String,
    pub tcc: TccConfig,
    pub memory_oc: MemoryOcStatus,
    pub supports_g_mode: bool,
    /// Whether optional enterprise `root\dcim\sysman` WMI namespace is installed.
    pub dcim_sysman_available: bool,
    /// If `dcim_sysman_available`, the parsed state of BIOS `Overclocking Feature` (`Some(true/false)`).
    pub dcim_overclock_enabled: Option<bool>,
}

/// Classify a Dell G-Series model string into its BIOS UI & OC capability family.
pub fn classify_dell_model(device_model: &str) -> DellModelFamily {
    let lower = device_model.to_ascii_lowercase();
    if lower.contains("5530") || lower.contains("7630") {
        DellModelFamily::G15_5530OrG16_7630
    } else if lower.contains("g15") || lower.contains("g16") {
        DellModelFamily::ModernG15OrG16
    } else if lower.contains("g3 ")
        || lower.contains("g5 ")
        || lower.contains("g7 ")
        || lower.contains("3590")
        || lower.contains("3500")
        || lower.contains("5590")
        || lower.contains("5500")
        || lower.contains("5505")
        || lower.contains("7590")
        || lower.contains("7790")
        || lower.contains("7500")
        || lower.contains("7700")
    {
        DellModelFamily::LegacyGSeries
    } else {
        DellModelFamily::Other
    }
}

/// Compare a BIOS version string (e.g. `"1.14.0"`, `"1.2.1"`, `"v1.2.1"`) against `(major, minor, patch)`.
///
/// Returns `None` if the BIOS version cannot be parsed into numeric components.
pub fn bios_version_at_least(
    bios_version: &str,
    min_major: u32,
    min_minor: u32,
    min_patch: u32,
) -> Option<bool> {
    let cleaned = bios_version.trim().trim_start_matches(['v', 'V']);
    let mut parts = cleaned
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty());

    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);

    Some((major, minor, patch) >= (min_major, min_minor, min_patch))
}

/// Stateless builder converting [`BiosProbeInput`] into a clear, actionable [`BiosOcReport`].
#[derive(Debug, Default)]
pub struct BiosOcAdvisor;

impl BiosOcAdvisor {
    /// Build a complete [`BiosOcReport`] with sanitized TCC bounds, Memory OC status,
    /// resolved `BiosOcStatus`, and exact model-specific `F2` BIOS unlock steps.
    pub fn build_report(input: &BiosProbeInput) -> BiosOcReport {
        let family = classify_dell_model(&input.device_model);

        // Enforce 0..=15°C safety clamp on reported TCC offset fields.
        let sanitized_max_offset = input
            .tcc
            .max_offset_c
            .min(gcommand_core::safety::TCC_OFFSET_MAX_C);
        let tcc = TccConfig {
            supported: input.tcc.supported,
            max_tcc_c: input.tcc.max_tcc_c,
            max_offset_c: sanitized_max_offset,
            current_offset_c: clamp_tcc_offset(
                input.tcc.current_offset_c,
                Some(sanitized_max_offset),
            ),
        };

        let status = Self::resolve_status(family, input, &tcc);
        let unlock_instructions = Self::build_instructions(family, input, &tcc, status);

        BiosOcReport {
            status,
            tcc,
            memory_oc: input.memory_oc,
            dcim_sysman_available: input.dcim_sysman_available,
            unlock_instructions,
        }
    }

    fn resolve_status(
        family: DellModelFamily,
        input: &BiosProbeInput,
        tcc: &TccConfig,
    ) -> BiosOcStatus {
        if let Some(enabled) = input.dcim_overclock_enabled {
            return if enabled {
                BiosOcStatus::Enabled
            } else {
                BiosOcStatus::LockedInBios
            };
        }

        match family {
            DellModelFamily::G15_5530OrG16_7630 => {
                // Dell G15 5530 & G16 7630 expose Performance -> Overclocking Feature in BIOS 1.2.1+.
                // Without optional enterprise `root\dcim\sysman`, guide the user to verify/enable it in F2 BIOS.
                BiosOcStatus::LockedInBios
            }
            DellModelFamily::ModernG15OrG16 => {
                if tcc.supported || input.memory_oc.supported {
                    BiosOcStatus::Unknown
                } else {
                    BiosOcStatus::Unsupported
                }
            }
            DellModelFamily::LegacyGSeries => {
                if tcc.supported || input.memory_oc.supported {
                    BiosOcStatus::LockedInBios
                } else {
                    BiosOcStatus::Unsupported
                }
            }
            DellModelFamily::Other => BiosOcStatus::Unknown,
        }
    }

    fn build_instructions(
        family: DellModelFamily,
        input: &BiosProbeInput,
        tcc: &TccConfig,
        status: BiosOcStatus,
    ) -> Vec<String> {
        let mut steps = Vec::new();

        match family {
            DellModelFamily::G15_5530OrG16_7630 => {
                let needs_bios_update =
                    bios_version_at_least(&input.bios_version, 1, 2, 1) == Some(false);
                if needs_bios_update {
                    steps.push(format!(
                        "Update your {} BIOS from {} to v1.2.1 or newer via Dell Support first (BIOS 1.2.1 added CPU Overclocking Feature support).",
                        input.device_model, input.bios_version
                    ));
                }
                if status == BiosOcStatus::Enabled {
                    steps.push(
                        "BIOS 'Overclocking Feature' is currently Enabled. You can adjust live TCC Offset and NVIDIA NVAPI GPU offsets directly in G-Command."
                            .to_string(),
                    );
                } else {
                    steps.push(
                        "Restart your Dell G15 5530 / G16 7630 and press F2 repeatedly at the Dell logo to enter BIOS Setup."
                            .to_string(),
                    );
                    steps.push(
                        "Navigate to Performance -> Overclocking Feature and set it to Enabled (requires BIOS v1.2.1+ on supported HX CPUs)."
                            .to_string(),
                    );
                }
                steps.push(Self::tcc_step(tcc));
                steps.push(
                    "Keep 'Intel SpeedStep' and 'Intel Speed Shift Technology' Enabled for fast 1ms boost ramp in Valorant and CS2."
                        .to_string(),
                );
                if status != BiosOcStatus::Enabled {
                    steps.push("Press F10 to Save & Exit.".to_string());
                }
            }
            DellModelFamily::ModernG15OrG16 => {
                steps.push(
                    "Restart your laptop and press F2 repeatedly at the Dell logo to enter BIOS Setup."
                        .to_string(),
                );
                steps.push(
                    "Open the Performance menu: most Intel H-series / AMD Ryzen H/HS CPUs have multiplier OC fused off, so use G-Mode + NVIDIA NVAPI GPU offsets for safe competitive gains."
                        .to_string(),
                );
                steps.push(Self::tcc_step(tcc));
                steps.push(
                    "Keep 'Intel SpeedStep' and 'Intel Speed Shift Technology' Enabled (if present), then press F10 to Save & Exit."
                        .to_string(),
                );
            }
            DellModelFamily::LegacyGSeries => {
                steps.push(
                    "Restart your Dell G3/G5/G7 and press F2 repeatedly at the Dell logo to enter BIOS Setup."
                        .to_string(),
                );
                steps.push(
                    "Navigate to Advanced -> Performance Options to verify Intel SpeedStep and Turbo Boost are Enabled (CPU multiplier OC is typically locked on H-series silicon)."
                        .to_string(),
                );
                steps.push(Self::tcc_step(tcc));
                steps.push("Press F10 to Save & Exit.".to_string());
            }
            DellModelFamily::Other => {
                return default_bios_unlock_instructions();
            }
        }

        if input.memory_oc.supported {
            steps.push(format!(
                "BIOS Memory OC (XMP) detected (active profile index: {}). Changing XMP requires a reboot and is only supported on Dell-validated XMP modules.",
                input.memory_oc.current_xmp_profile
            ));
        }

        if input.supports_g_mode {
            steps.push(
                "Tip: Enabling G-Mode in G-Command dynamically increases CPU PL1/PL2 sustained wattage and NVIDIA Dynamic Boost GPU TGP safely via Dell's ACPI EC."
                    .to_string(),
            );
        }

        steps
    }

    fn tcc_step(tcc: &TccConfig) -> String {
        if tcc.supported {
            format!(
                "Live WMI TCC Activation Offset is supported (0..={}°C; current offset {}°C -> effective CPU cap {}°C) and can be adjusted in G-Command without rebooting.",
                tcc.max_offset_c,
                tcc.current_offset_c,
                tcc.effective_limit_c()
            )
        } else {
            "Optional in BIOS: Configure 'TCC Activation Offset' (0-15°C; e.g. 10°C = 90°C cooler gaming cap, 0°C = 100°C max performance)."
                .to_string()
        }
    }
}
