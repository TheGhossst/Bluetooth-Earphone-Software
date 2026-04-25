use anyhow::Result;
use crate::protocol::{self, Protocol};

pub struct BatteryStatus {
    pub left:  u8,
    pub right: u8,
    pub case:  u8,
}

/// Send a battery request command and wait for the notification response.
pub async fn read_battery(proto: &Protocol) -> Result<BatteryStatus> {
    proto.start_notifications().await?;
    proto.write(protocol::cmds::BATTERY_REQUEST).await?;

    // Wait for response notification
    let data = proto.read_notification().await?;

    let (left, right, case) = protocol::parse_battery_response(&data)
        .ok_or_else(|| anyhow::anyhow!(
            "Unexpected battery response: {:02X?}\n\
             Adjust parse_battery_response() offsets to match your captured data.",
            data
        ))?;

    Ok(BatteryStatus { left, right, case })
}
