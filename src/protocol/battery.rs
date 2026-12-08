use super::{CodecError, Frame, CMD_BATTERY};

/// Published battery notification. Levels are 90 / 90 / 0.
#[cfg(test)]
pub(crate) const SAMPLE_BATTERY_PAYLOAD: &[u8] = &[0x00, 0x03, 0x01, 0x5A, 0x02, 0x5A, 0x03, 0x00];

#[cfg(test)]
pub(crate) const SAMPLE_BATTERY_REPLY: &[u8] = &[
    0xAA, 0x0F, 0x00, 0x00, 0x06, 0x81, 0x25, 0x08, 0x00, 0x00, 0x03, 0x01, 0x5A, 0x02, 0x5A, 0x03,
    0x00,
];

const LEFT: u8 = 1;
const RIGHT: u8 = 2;
const CASE: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryLevel {
    pub percent: u8,
    pub charging: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryStatus {
    pub left: Option<BatteryLevel>,
    pub right: Option<BatteryLevel>,
    pub case: Option<BatteryLevel>,
}

impl std::fmt::Display for BatteryStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "Left: {}  Right: {}  Case: {}",
            format_level(self.left),
            format_level(self.right),
            format_level(self.case)
        )
    }
}

fn format_level(level: Option<BatteryLevel>) -> String {
    match level {
        Some(level) if level.charging => format!("{}% (charging)", level.percent),
        Some(level) => format!("{}%", level.percent),
        None => "--".to_owned(),
    }
}

/// Component id, then level. Bit 7 of the level means the component is charging.
pub fn parse_battery(payload: &[u8]) -> Result<BatteryStatus, CodecError> {
    if payload.len() < 2 || !payload.len().is_multiple_of(2) {
        return Err(CodecError::BadBattery);
    }
    let mut status = BatteryStatus {
        left: None,
        right: None,
        case: None,
    };
    for pair in payload.as_chunks::<2>().0 {
        let level = BatteryLevel {
            percent: (pair[1] & 0x7F).min(100),
            charging: pair[1] & 0x80 != 0,
        };
        match pair[0] {
            LEFT => status.left = Some(level),
            RIGHT => status.right = Some(level),
            CASE => status.case = Some(level),
            _ => {}
        }
    }
    if status.left.is_none() && status.right.is_none() && status.case.is_none() {
        return Err(CodecError::BadBattery);
    }
    Ok(status)
}

pub fn battery_from_frame(frame: &Frame) -> Option<BatteryStatus> {
    if frame.cmd & 0x7FFF != CMD_BATTERY {
        return None;
    }
    parse_battery(&frame.payload).ok()
}

#[cfg(test)]
mod tests {
    use super::{parse_battery, SAMPLE_BATTERY_PAYLOAD, SAMPLE_BATTERY_REPLY};
    use crate::protocol::{decode_all, BatteryLevel, CMD_BATTERY};

    #[test]
    fn published_reply_is_90_90_0() {
        let frames = decode_all(SAMPLE_BATTERY_REPLY).expect("fixture");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].cmd, CMD_BATTERY | 0x8000);
        assert_eq!(frames[0].seq, 0x25);
        assert_eq!(frames[0].payload, SAMPLE_BATTERY_PAYLOAD);
        let status = parse_battery(&frames[0].payload).expect("battery");
        assert_eq!(
            status.left,
            Some(BatteryLevel {
                percent: 90,
                charging: false
            })
        );
        assert_eq!(
            status.right,
            Some(BatteryLevel {
                percent: 90,
                charging: false
            })
        );
        assert_eq!(
            status.case,
            Some(BatteryLevel {
                percent: 0,
                charging: false
            })
        );
    }

    #[test]
    fn charging_bit_is_masked_off_the_percent() {
        let status = parse_battery(&[0x01, 0x80 | 36, 0x02, 0xE4]).expect("levels");
        assert_eq!(
            status.left,
            Some(BatteryLevel {
                percent: 36,
                charging: true
            })
        );
        assert_eq!(
            status.right,
            Some(BatteryLevel {
                percent: 100,
                charging: true
            })
        );
    }
}
