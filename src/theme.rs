//! Catppuccin Mocha, the palette the Python original uses. Colours the tests
//! assert on live here so a test names the role, not a hex string.

use egui::Color32;

pub const BASE: Color32 = Color32::from_rgb(0x1e, 0x1e, 0x2e);
pub const TEXT: Color32 = Color32::from_rgb(0xcd, 0xd6, 0xf4);
pub const SURFACE: Color32 = Color32::from_rgb(0x31, 0x32, 0x44);
pub const OVERLAY: Color32 = Color32::from_rgb(0x45, 0x47, 0x5a);

/// Countdown while nothing is armed.
pub const IDLE: Color32 = Color32::from_rgb(0x89, 0xb4, 0xfa);
/// Countdown while the operating system holds the deadline.
pub const OS_ARMED: Color32 = Color32::from_rgb(0xf3, 0x8b, 0xa8);
/// Countdown while only the in-app fallback timer holds it.
pub const FALLBACK: Color32 = Color32::from_rgb(0xf9, 0xe2, 0xaf);
