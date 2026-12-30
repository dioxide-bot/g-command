//! Pure-Rust software RGB frame generator, animation math, frame deduplication,
//! and interactive "Identify Zones" flash sequence.
//!
//! Renders deterministic frames for `Static`, `Breathing`, `Pulse`, `Morph`, `Spectrum`,
//! `Wave`, `ColorCycle`, `TempReactive`, and `Off` with zero OS or HID dependencies.

use std::f32::consts::TAU;

use gcommand_core::{clamp_rgb_brightness, clamp_rgb_speed, RgbColor, RgbEffect};

/// Standard 4-zone keyboard zone count for Dell G-Series.
pub const DEFAULT_ZONE_COUNT: usize = 4;

/// Signature colors for the "Identify Zones" confirmation tool:
/// - Zone 1 (Left):         Pure Red   (`#FF0000`)
/// - Zone 2 (Center-Left):  Pure Green (`#00FF00`)
/// - Zone 3 (Center-Right): Pure Blue  (`#0000FF`)
/// - Zone 4 (Numpad):       Amber      (`#FFB000`)
pub const IDENTIFY_ZONE_COLORS: [RgbColor; 4] = [
    RgbColor::new(255, 0, 0),
    RgbColor::new(0, 255, 0),
    RgbColor::new(0, 0, 255),
    RgbColor::AMBER,
];

/// Default per-step dwell time (ms) for the sequential "Identify Zones" flash sequence.
pub const DEFAULT_IDENTIFY_STEP_MS: u64 = 650;

/// Default palette used by `ColorCycle` when the caller provides an empty palette.
pub const DEFAULT_COLOR_CYCLE_PALETTE: &[RgbColor] = &[
    RgbColor::CYAN,
    RgbColor::new(138, 43, 226), // Vivid Violet
    RgbColor::RED,
    RgbColor::AMBER,
    RgbColor::GREEN,
];

/// Default temperature anchor points (°C) for `RgbEffect::TempReactive`.
pub const TEMP_REACTIVE_LOW_C: f32 = 45.0;
pub const TEMP_REACTIVE_MID_C: f32 = 70.0;
pub const TEMP_REACTIVE_HIGH_C: f32 = 90.0;

/// Convert HSV (`hue_deg` in `0.0..360.0`, `sat` in `0.0..=1.0`, `val` in `0.0..=1.0`) to 24-bit RGB.
pub fn hsv_to_rgb(hue_deg: f32, sat: f32, val: f32) -> RgbColor {
    let h = hue_deg.rem_euclid(360.0);
    let s = sat.clamp(0.0, 1.0);
    let v = val.clamp(0.0, 1.0);

    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;

    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };

    RgbColor::new(
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

/// Scale an `RgbColor` by a factor in `0.0..=1.0`.
pub fn scale_color(color: RgbColor, factor: f32) -> RgbColor {
    let f = factor.clamp(0.0, 1.0);
    RgbColor::new(
        (f32::from(color.r) * f).round().clamp(0.0, 255.0) as u8,
        (f32::from(color.g) * f).round().clamp(0.0, 255.0) as u8,
        (f32::from(color.b) * f).round().clamp(0.0, 255.0) as u8,
    )
}

/// Convert logical animation speed (`1..=10`) into cycle period in milliseconds.
///
/// `speed = 1` -> `6000 ms` (slowest), `speed = 5` -> `3000 ms`, `speed = 10` -> `750 ms` (fastest).
pub fn speed_to_period_ms(speed: u8) -> f32 {
    let clamped = f32::from(clamp_rgb_speed(speed));
    // Smooth curve from 6000 ms at speed 1 down to 750 ms at speed 10.
    let t = (clamped - 1.0) / 9.0;
    6000.0 - t * 5250.0
}

/// Returns `true` when `effect` requires periodic software frame ticks (e.g. 20–30 Hz).
///
/// `Off` and `Static` return `false` so the daemon uses 0% CPU when no animation is running.
pub const fn effect_requires_software_tick(effect: &RgbEffect) -> bool {
    !matches!(effect, RgbEffect::Off | RgbEffect::Static { .. })
}

/// Render a smooth `ColorCycle` frame cycling through `palette` across all `zone_count` zones.
pub fn render_color_cycle_frame(
    palette: &[RgbColor],
    elapsed_ms: u64,
    speed: u8,
    zone_count: usize,
) -> Vec<RgbColor> {
    let count = zone_count.max(1);
    let colors = if palette.is_empty() {
        DEFAULT_COLOR_CYCLE_PALETTE
    } else {
        palette
    };
    if colors.len() == 1 {
        return vec![colors[0]; count];
    }

    let period_ms = speed_to_period_ms(speed) * (colors.len() as f32 / 2.0).max(1.0);
    let phase = ((elapsed_ms as f32) % period_ms) / period_ms; // 0.0..1.0
    let scaled = phase * colors.len() as f32;
    let idx = (scaled.floor() as usize) % colors.len();
    let next = (idx + 1) % colors.len();
    let frac = scaled - scaled.floor();

    let c = colors[idx].lerp(colors[next], frac);
    vec![c; count]
}

/// Render a single frame for any [`RgbEffect`] at `elapsed_ms` across `zone_count` zones.
///
/// - `temp_c` is used by `RgbEffect::TempReactive` (defaults to `55.0°C` if `None`).
pub fn render_effect_frame(
    effect: &RgbEffect,
    elapsed_ms: u64,
    temp_c: Option<f32>,
    zone_count: usize,
) -> Vec<RgbColor> {
    let count = zone_count.max(1);
    match effect {
        RgbEffect::Off => vec![RgbColor::OFF; count],
        RgbEffect::Static { zones } => match zones.len() {
            0 => vec![RgbColor::OFF; count],
            1 => vec![zones[0]; count],
            _ => (0..count)
                .map(|i| zones.get(i).copied().unwrap_or(zones[0]))
                .collect(),
        },
        RgbEffect::Breathing { color, speed } => {
            let period = speed_to_period_ms(*speed);
            let phase = ((elapsed_ms as f32) % period) / period;
            // Smooth cosine breath: 0.08..=1.0 so the keyboard gently breathes without flickering.
            let wave = 0.5 - 0.5 * (phase * TAU).cos();
            let intensity = 0.08 + 0.92 * wave;
            vec![scale_color(*color, intensity); count]
        }
        RgbEffect::Pulse { color, speed } => {
            let period = speed_to_period_ms(*speed) * 0.75;
            let phase = ((elapsed_ms as f32) % period) / period;
            // Sharp rise (first 15%), smooth quadratic decay over remaining 85%.
            let intensity = if phase < 0.15 {
                phase / 0.15
            } else {
                let decay = 1.0 - (phase - 0.15) / 0.85;
                decay * decay
            };
            vec![scale_color(*color, intensity); count]
        }
        RgbEffect::Morph { colors, speed } => {
            render_color_cycle_frame(colors, elapsed_ms, *speed, count)
        }
        RgbEffect::Spectrum { speed } => {
            let period = speed_to_period_ms(*speed) * 2.0;
            let phase = ((elapsed_ms as f32) % period) / period;
            let hue = phase * 360.0;
            vec![hsv_to_rgb(hue, 1.0, 1.0); count]
        }
        RgbEffect::Wave { colors, speed } => {
            let period = speed_to_period_ms(*speed);
            let base_phase = ((elapsed_ms as f32) % period) / period;
            let denom = count as f32;

            if colors.is_empty() {
                // Full-spectrum rolling rainbow wave across zones
                (0..count)
                    .map(|i| {
                        let zone_phase = (base_phase - (i as f32) / denom).rem_euclid(1.0);
                        hsv_to_rgb(zone_phase * 360.0, 1.0, 1.0)
                    })
                    .collect()
            } else if colors.len() == 1 {
                // Single-color brightness wave rolling left-to-right across zones
                let c = colors[0];
                (0..count)
                    .map(|i| {
                        let zone_phase = (base_phase - (i as f32) / denom).rem_euclid(1.0);
                        let intensity = 0.15 + 0.85 * (0.5 + 0.5 * (zone_phase * TAU).cos());
                        scale_color(c, intensity)
                    })
                    .collect()
            } else {
                // Multi-color rolling gradient wave across the provided palette
                let len = colors.len();
                (0..count)
                    .map(|i| {
                        let zone_phase = (base_phase - (i as f32) / denom).rem_euclid(1.0);
                        let scaled = zone_phase * len as f32;
                        let idx = (scaled.floor() as usize) % len;
                        let next = (idx + 1) % len;
                        let frac = scaled - scaled.floor();
                        colors[idx].lerp(colors[next], frac)
                    })
                    .collect()
            }
        }
        RgbEffect::TempReactive { low, mid, high } => {
            let temp = temp_c.unwrap_or(55.0);
            let color = if temp <= TEMP_REACTIVE_LOW_C {
                *low
            } else if temp < TEMP_REACTIVE_MID_C {
                let t = (temp - TEMP_REACTIVE_LOW_C) / (TEMP_REACTIVE_MID_C - TEMP_REACTIVE_LOW_C);
                low.lerp(*mid, t)
            } else if temp < TEMP_REACTIVE_HIGH_C {
                let t = (temp - TEMP_REACTIVE_MID_C) / (TEMP_REACTIVE_HIGH_C - TEMP_REACTIVE_MID_C);
                mid.lerp(*high, t)
            } else {
                *high
            };
            vec![color; count]
        }
    }
}

/// Extended software effect enum including explicit `ColorCycle` alongside [`RgbEffect`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SoftwareEffect {
    /// Any standard [`RgbEffect`] from `gcommand-core`.
    Core(RgbEffect),
    /// Explicit smooth color cycle across a custom or default palette.
    ColorCycle { colors: Vec<RgbColor>, speed: u8 },
}

impl SoftwareEffect {
    /// Render a frame at `elapsed_ms` across `zone_count` zones.
    pub fn render(&self, elapsed_ms: u64, temp_c: Option<f32>, zone_count: usize) -> Vec<RgbColor> {
        match self {
            Self::Core(effect) => render_effect_frame(effect, elapsed_ms, temp_c, zone_count),
            Self::ColorCycle { colors, speed } => {
                render_color_cycle_frame(colors, elapsed_ms, *speed, zone_count)
            }
        }
    }
}

/// Output frame from [`IdentifyZonesSequence`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdentifyZonesFrame {
    /// Zero-based step index (`0..=3` solo zones, `4` all-4 hold, `5` complete).
    pub step: usize,
    /// Human-readable description of what the user should see on their keyboard.
    pub label: &'static str,
    /// 4-zone RGB colors to display on `[Zone 1, Zone 2, Zone 3, Zone 4]`.
    pub colors: [RgbColor; 4],
    /// `true` once the entire flash sequence has finished.
    pub complete: bool,
}

/// Interactive "Identify Zones" flash sequence.
///
/// Lights Zone 1 **Red**, Zone 2 **Green**, Zone 3 **Blue**, and Zone 4 **Amber** one by one,
/// then illuminates all 4 simultaneously so Dell G-Series owners can visually confirm whether
/// their keyboard uses `[8, 9, 10, 11]` (G15) or `[0, 1, 2, 3]` (G5/G7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdentifyZonesSequence {
    /// Dwell duration for each step in milliseconds.
    pub step_duration_ms: u64,
}

impl Default for IdentifyZonesSequence {
    fn default() -> Self {
        Self {
            step_duration_ms: DEFAULT_IDENTIFY_STEP_MS,
        }
    }
}

impl IdentifyZonesSequence {
    pub const fn new(step_duration_ms: u64) -> Self {
        Self {
            step_duration_ms: if step_duration_ms == 0 {
                DEFAULT_IDENTIFY_STEP_MS
            } else {
                step_duration_ms
            },
        }
    }

    /// Immediate simultaneous 4-zone identification palette (`[Red, Green, Blue, Amber]`).
    pub const fn all_four_colors() -> [RgbColor; 4] {
        IDENTIFY_ZONE_COLORS
    }

    /// Total sequence duration in milliseconds (4 solo steps + 2 hold steps for all 4 zones).
    pub const fn total_duration_ms(&self) -> u64 {
        self.step_duration_ms * 6
    }

    /// Evaluate the flash sequence at `elapsed_ms`.
    pub const fn frame_at(&self, elapsed_ms: u64) -> IdentifyZonesFrame {
        let step = (elapsed_ms / self.step_duration_ms) as usize;
        match step {
            0 => IdentifyZonesFrame {
                step: 0,
                label: "Zone 1 (Left) — Red",
                colors: [
                    IDENTIFY_ZONE_COLORS[0],
                    RgbColor::OFF,
                    RgbColor::OFF,
                    RgbColor::OFF,
                ],
                complete: false,
            },
            1 => IdentifyZonesFrame {
                step: 1,
                label: "Zone 2 (Center-Left) — Green",
                colors: [
                    RgbColor::OFF,
                    IDENTIFY_ZONE_COLORS[1],
                    RgbColor::OFF,
                    RgbColor::OFF,
                ],
                complete: false,
            },
            2 => IdentifyZonesFrame {
                step: 2,
                label: "Zone 3 (Center-Right) — Blue",
                colors: [
                    RgbColor::OFF,
                    RgbColor::OFF,
                    IDENTIFY_ZONE_COLORS[2],
                    RgbColor::OFF,
                ],
                complete: false,
            },
            3 => IdentifyZonesFrame {
                step: 3,
                label: "Zone 4 (Numpad) — Amber",
                colors: [
                    RgbColor::OFF,
                    RgbColor::OFF,
                    RgbColor::OFF,
                    IDENTIFY_ZONE_COLORS[3],
                ],
                complete: false,
            },
            4 | 5 => IdentifyZonesFrame {
                step: 4,
                label: "All Zones — Red / Green / Blue / Amber",
                colors: IDENTIFY_ZONE_COLORS,
                complete: false,
            },
            _ => IdentifyZonesFrame {
                step: 5,
                label: "Zone Identification Complete",
                colors: IDENTIFY_ZONE_COLORS,
                complete: true,
            },
        }
    }
}

/// Deduplicates consecutive identical RGB frames to eliminate redundant USB HID transfers.
#[derive(Debug, Default, Clone)]
pub struct FrameDeduplicator {
    last_colors: Option<Vec<RgbColor>>,
    last_brightness: Option<u8>,
    last_zone_ids: Option<[u8; 4]>,
}

impl FrameDeduplicator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a candidate frame and return `true` if it differs from the last sent frame.
    pub fn should_send(&mut self, colors: &[RgbColor], brightness: u8, zone_ids: [u8; 4]) -> bool {
        let clamped_b = clamp_rgb_brightness(brightness);
        let unchanged = self.last_brightness == Some(clamped_b)
            && self.last_zone_ids == Some(zone_ids)
            && self
                .last_colors
                .as_deref()
                .is_some_and(|prev| prev == colors);

        if unchanged {
            return false;
        }

        self.last_colors = Some(colors.to_vec());
        self.last_brightness = Some(clamped_b);
        self.last_zone_ids = Some(zone_ids);
        true
    }

    /// Clear cached frame state so the next transfer is guaranteed to be transmitted.
    pub fn invalidate(&mut self) {
        self.last_colors = None;
        self.last_brightness = None;
        self.last_zone_ids = None;
    }
}
