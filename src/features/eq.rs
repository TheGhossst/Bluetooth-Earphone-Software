use anyhow::Result;
use clap::ValueEnum;
use crate::protocol::{self, Protocol};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum EqPreset {
    Flat,
    Bass,
    Treble,
    Vocal,
}

/// Apply a named EQ preset.
/// The byte payloads in protocol::cmds are placeholders — capture real values
/// from the HeyMelody app via nRF Connect or a BLE sniffer.
pub async fn apply_preset(proto: &Protocol, preset: EqPreset) -> Result<()> {
    let cmd = match preset {
        EqPreset::Flat   => protocol::cmds::EQ_FLAT,
        EqPreset::Bass   => protocol::cmds::EQ_BASS,
        EqPreset::Treble => protocol::cmds::EQ_TREBLE,
        EqPreset::Vocal  => protocol::cmds::EQ_VOCAL,
    };
    proto.write(cmd).await
}

/// Build a custom EQ payload from raw band gains.
/// `gains` should be 10 values in the range -6..+6 (dB).
/// Encoding: offset by 6 so 0 → 0x00, +6 → 0x0C, −6 → 0xFF-0x05.
/// Verify this encoding against a real capture before shipping.
pub fn build_custom_eq(gains: &[i8; 10]) -> Vec<u8> {
    let mut cmd = vec![0xAB, 0x00, 0x0C, 0x00, 0x03, 0x01];
    for &g in gains.iter() {
        cmd.push((g + 6) as u8);
    }
    cmd
}
