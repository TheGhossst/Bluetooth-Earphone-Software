//! OPOv1 frame codec and the commands this CLI sends.
//!
//! A frame is `AA`, a base-128 length, `00 00`, a little-endian command,
//! a sequence byte, a little-endian payload length, and the payload.
//! Replies set the high bit of the command (`0x0106` becomes `0x8106`).

mod battery;
mod eq;
mod frame;
mod game;

#[cfg(test)]
pub(crate) use battery::SAMPLE_BATTERY_PAYLOAD;
pub use battery::{battery_from_frame, parse_battery, BatteryLevel, BatteryStatus};
pub use eq::{parse_preset_id, EqFamily, EqPreset, EqStatus};
pub use frame::{decode_all, encode, CodecError, Decoder, Frame};
pub use game::{game_query_payload, game_set_payload, parse_game_mode};

use uuid::Uuid;

/// 128-bit OPO service used in SDP and in GATT.
pub const OPO_SERVICE: Uuid = uuid::uuid!("0000079a-d102-11e1-9b23-00025b00a5a5");

/// 16-bit Bluetooth base form of service `079A`.
pub const OPO_SERVICE_BASE: Uuid = uuid::uuid!("0000079a-0000-1000-8000-00805f9b34fb");

pub const WRITE_CHAR: Uuid = uuid::uuid!("0100079a-d102-11e1-9b23-00025b00a5a5");
pub const NOTIFY_CHAR: Uuid = uuid::uuid!("0200079a-d102-11e1-9b23-00025b00a5a5");

pub const CMD_HELLO: u16 = 0x0100;
pub const CMD_PRODUCT: u16 = 0x0103;
pub const CMD_BATTERY: u16 = 0x0106;
pub const CMD_FEATURE_QUERY: u16 = 0x010D;
pub const CMD_FEATURE_SET: u16 = 0x0403;

/// Low-latency mode is feature id 6 on the on/off feature command.
pub const GAME_FEATURE_ID: u8 = 6;

/// Captured on Nord Buds 3 Pro. Sent only after an EQ or game-mode write times out.
pub const REGISTER_FRAME: &[u8] = &[
    0xAA, 0x0C, 0x00, 0x00, 0x00, 0x85, 0x41, 0x05, 0x00, 0x00, 0xB5, 0x50, 0xA0, 0x69,
];

pub fn is_opo_service(uuid: &Uuid) -> bool {
    *uuid == OPO_SERVICE || *uuid == OPO_SERVICE_BASE || uuid.as_fields().0 == 0x0000_079A
}

pub fn is_write_char(uuid: &Uuid) -> bool {
    *uuid == WRITE_CHAR || uuid.as_fields().0 == 0x0100_079A
}

pub fn is_notify_char(uuid: &Uuid) -> bool {
    *uuid == NOTIFY_CHAR || uuid.as_fields().0 == 0x0200_079A
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse_hex(input: &str) -> Result<Vec<u8>, String> {
    let cleaned: String = input.chars().filter(|ch| ch.is_ascii_hexdigit()).collect();
    if cleaned.is_empty() {
        return Err("no hex digits".to_owned());
    }
    if !cleaned.len().is_multiple_of(2) {
        return Err("odd number of hex digits".to_owned());
    }
    (0..cleaned.len())
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(&cleaned[index..index + 2], 16).map_err(|err| err.to_string())
        })
        .collect()
}

/// Show an ASCII product id when the payload is text, otherwise hex.
pub fn format_product_id(raw: &[u8]) -> String {
    let end = raw.iter().position(|byte| *byte == 0).unwrap_or(raw.len());
    let raw = &raw[..end];
    if !raw.is_empty() && raw.iter().all(|byte| byte.is_ascii_digit()) {
        String::from_utf8_lossy(raw).into_owned()
    } else if raw.is_empty() {
        "unknown".to_owned()
    } else if raw.iter().all(|byte| byte.is_ascii_graphic()) {
        format!("{} ({})", String::from_utf8_lossy(raw), to_hex(raw))
    } else {
        to_hex(raw)
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_hex, to_hex, REGISTER_FRAME};
    use crate::protocol::decode_all;

    #[test]
    fn register_frame_matches_the_captured_layout() {
        let frames = decode_all(REGISTER_FRAME).expect("register frame");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].cmd, 0x8500);
        assert_eq!(frames[0].seq, 0x41);
        assert_eq!(frames[0].payload, [0x00, 0xB5, 0x50, 0xA0, 0x69]);
    }

    #[test]
    fn hex_round_trip_ignores_separators() {
        let bytes = parse_hex("aa 07-00").expect("hex");
        assert_eq!(bytes, [0xAA, 0x07, 0x00]);
        assert_eq!(to_hex(&bytes), "AA 07 00");
        assert!(parse_hex("abc").is_err());
    }
}
