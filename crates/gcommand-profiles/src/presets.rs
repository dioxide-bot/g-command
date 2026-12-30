//! Built-in curated game and system profiles for Dell G-Series laptops.
//!
//! Wraps [`gcommand_core::default_profiles`] with convenient typed lookup helpers for
//! Valorant Competitive, CS2 Max FPS, Balanced Daily, Quiet / Battery, and Max Cooling.

use gcommand_core::{default_profiles, GameProfile};

/// Built-in profile ID for Valorant Competitive (`VALORANT-Win64-Shipping.exe`).
pub const PROFILE_ID_VALORANT: &str = "valorant-competitive";
/// Built-in profile ID for Counter-Strike 2 Max FPS (`cs2.exe`).
pub const PROFILE_ID_CS2: &str = "cs2-max-fps";
/// Built-in profile ID for Balanced Daily.
pub const PROFILE_ID_BALANCED: &str = "balanced-daily";
/// Built-in profile ID for Quiet / Battery.
pub const PROFILE_ID_QUIET_BATTERY: &str = "quiet-battery";
/// Built-in profile ID for Max Cooling.
pub const PROFILE_ID_MAX_COOLING: &str = "max-cooling";

/// Return all curated built-in profiles shipping with G-Command.
pub fn builtin_profiles() -> Vec<GameProfile> {
    default_profiles()
}

/// Find a built-in profile by its stable ID.
pub fn find_builtin_profile(id: &str) -> Option<GameProfile> {
    default_profiles().into_iter().find(|p| p.id == id)
}

/// Return the curated Valorant Competitive preset (`VALORANT-Win64-Shipping.exe`).
pub fn valorant_profile() -> GameProfile {
    find_builtin_profile(PROFILE_ID_VALORANT)
        .expect("valorant-competitive is always included in default_profiles()")
}

/// Return the curated CS2 Max FPS preset (`cs2.exe`).
pub fn cs2_profile() -> GameProfile {
    find_builtin_profile(PROFILE_ID_CS2)
        .expect("cs2-max-fps is always included in default_profiles()")
}

/// Return the curated Balanced Daily preset.
pub fn balanced_profile() -> GameProfile {
    find_builtin_profile(PROFILE_ID_BALANCED)
        .expect("balanced-daily is always included in default_profiles()")
}

/// Return the curated Quiet / Battery preset.
pub fn quiet_battery_profile() -> GameProfile {
    find_builtin_profile(PROFILE_ID_QUIET_BATTERY)
        .expect("quiet-battery is always included in default_profiles()")
}

/// Return the curated Max Cooling preset.
pub fn max_cooling_profile() -> GameProfile {
    find_builtin_profile(PROFILE_ID_MAX_COOLING)
        .expect("max-cooling is always included in default_profiles()")
}
