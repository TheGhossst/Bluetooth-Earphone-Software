//! Windows companion for the OnePlus Nord Buds 3R.
//!
//! The buds speak HeyMelody OPOv1 on Bluetooth service `079A`. Frames start
//! with `0xAA`. Audio stays on the normal A2DP link; this crate only opens
//! the control channel.

mod identity;
pub mod protocol;
pub mod session;
mod store;
mod transport;

pub mod discover;

#[cfg(feature = "gui")]
pub mod gui;

pub use discover::{connect, dump, ConnectOptions, Connected, DumpReport, TransportChoice};
pub use protocol::{
    battery_from_frame, format_product_id, parse_hex, to_hex, BatteryStatus, EqPreset, EqStatus,
    Frame,
};
pub use session::Session;
