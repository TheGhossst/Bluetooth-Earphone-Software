use super::to_hex;

/// Sound Master names on the Nord Buds 3R.
///
/// Ids are the 3 Pro capture order: Balanced 1, Bass 2, Serenade 3.
/// A set is read back, so a wrong id shows up on the first hardware run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqPreset {
    Balanced,
    Serenade,
    Bass,
}

impl EqPreset {
    pub fn id(self) -> u8 {
        match self {
            Self::Balanced => 1,
            Self::Bass => 2,
            Self::Serenade => 3,
        }
    }

    pub fn from_id(id: u8) -> Option<Self> {
        match id {
            1 => Some(Self::Balanced),
            2 => Some(Self::Bass),
            3 => Some(Self::Serenade),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::Serenade => "serenade",
            Self::Bass => "bass",
        }
    }
}

impl std::fmt::Display for EqPreset {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Which query the buds answered. The set command has to match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqFamily {
    /// `0x010F` / `0x0406`, payload is the preset id. Used by most HeyMelody models.
    Standard,
    /// `0x0105` / `0x0405`, payload is `01 01 <id>`. Seen in Nord Buds 3 Pro captures.
    Legacy,
}

impl EqFamily {
    pub fn query_cmd(self) -> u16 {
        match self {
            Self::Standard => 0x010F,
            Self::Legacy => 0x0105,
        }
    }

    pub fn set_cmd(self) -> u16 {
        match self {
            Self::Standard => 0x0406,
            Self::Legacy => 0x0405,
        }
    }

    pub fn set_payload(self, preset_id: u8) -> Vec<u8> {
        match self {
            Self::Standard => vec![preset_id],
            Self::Legacy => vec![0x01, 0x01, preset_id],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EqStatus {
    pub preset_id: u8,
    pub preset: Option<EqPreset>,
    pub raw: Vec<u8>,
    pub family: EqFamily,
}

impl std::fmt::Display for EqStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.preset {
            Some(preset) => write!(formatter, "{preset} (id {})", self.preset_id),
            None => write!(formatter, "id {} raw {}", self.preset_id, to_hex(&self.raw)),
        }
    }
}

pub fn parse_preset_id(payload: &[u8]) -> Option<u8> {
    payload.last().copied()
}

#[cfg(test)]
mod tests {
    use super::{parse_preset_id, EqFamily, EqPreset};
    use crate::protocol::{encode, Frame};

    #[test]
    fn names_follow_the_3_pro_capture_order() {
        assert_eq!(EqPreset::Balanced.id(), 1);
        assert_eq!(EqPreset::Bass.id(), 2);
        assert_eq!(EqPreset::Serenade.id(), 3);
        assert_eq!(EqPreset::from_id(3), Some(EqPreset::Serenade));
    }

    #[test]
    fn legacy_balanced_frame_matches_the_published_capture() {
        let frame = Frame {
            cmd: EqFamily::Legacy.set_cmd(),
            seq: 0x2B,
            payload: EqFamily::Legacy.set_payload(EqPreset::Balanced.id()),
        };
        let bytes = encode(&frame).expect("encode");
        assert_eq!(
            bytes,
            [0xAA, 0x0A, 0x00, 0x00, 0x05, 0x04, 0x2B, 0x03, 0x00, 0x01, 0x01, 0x01]
        );
        assert_eq!(parse_preset_id(&frame.payload), Some(1));
        assert_eq!(EqFamily::Standard.set_payload(2), vec![2]);
    }
}
