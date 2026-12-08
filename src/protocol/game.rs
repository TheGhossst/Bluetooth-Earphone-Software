use super::GAME_FEATURE_ID;

/// `0x010D` payload: one id, feature 6.
pub fn game_query_payload() -> [u8; 2] {
    [0x01, GAME_FEATURE_ID]
}

/// `0x0403` payload: feature 6, then on or off.
pub fn game_set_payload(on: bool) -> [u8; 2] {
    [GAME_FEATURE_ID, u8::from(on)]
}

/// Accept either `(id, on)` pairs or `count, id, on`.
pub fn parse_game_mode(payload: &[u8]) -> Option<bool> {
    if payload.len() >= 3 && payload[0] > 0 {
        let count = usize::from(payload[0]);
        let rest = &payload[1..];
        if rest.len() == count * 2 {
            return pair_value(rest);
        }
    }
    if payload.len() >= 2 && payload.len().is_multiple_of(2) {
        return pair_value(payload);
    }
    None
}

fn pair_value(bytes: &[u8]) -> Option<bool> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .find(|pair| pair[0] == GAME_FEATURE_ID)
        .map(|pair| pair[1] != 0)
}

#[cfg(test)]
mod tests {
    use super::{game_query_payload, game_set_payload, parse_game_mode};

    #[test]
    fn feature_6_payloads_and_replies() {
        assert_eq!(game_query_payload(), [0x01, 0x06]);
        assert_eq!(game_set_payload(true), [0x06, 0x01]);
        assert_eq!(game_set_payload(false), [0x06, 0x00]);
        assert_eq!(parse_game_mode(&[0x06, 0x01]), Some(true));
        assert_eq!(parse_game_mode(&[0x06, 0x00]), Some(false));
        assert_eq!(parse_game_mode(&[0x01, 0x06, 0x01]), Some(true));
        assert_eq!(parse_game_mode(&[0x01, 0x06, 0x00]), Some(false));
        assert_eq!(parse_game_mode(&[]), None);
        assert_eq!(parse_game_mode(&[0x01, 0x06]), None);
    }
}
