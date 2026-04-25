/// HeyMelody protocol wrapper.
///
/// ─────────────────────────────────────────────────────────────────────────
/// HOW TO FILL IN THE UUIDs
/// ─────────────────────────────────────────────────────────────────────────
/// 1. Run  `cargo run --bin gatt-dump`  while the buds are in range.
///    It will print every service UUID and every characteristic + properties.
///
/// 2. Look for characteristics with the WRITE and NOTIFY properties — those
///    are the control channel. Replace the placeholders below with the real
///    UUIDs your dump reports.
///
/// 3. To decode the command bytes, install the HeyMelody app on an Android
///    phone, pair the buds, then capture traffic with nRF Connect or a
///    Wireshark BLE sniffer while you change ANC / EQ / etc. in the app.
///    The bytes you see are the commands to replicate here.
/// ─────────────────────────────────────────────────────────────────────────

use anyhow::Result;
use btleplug::api::{Peripheral as _, WriteType};
use btleplug::platform::Peripheral;
use uuid::Uuid;

/// ⚠  Replace with values from your `gatt-dump` run.
pub mod uuids {
    use uuid::{uuid, Uuid};

    /// Main proprietary control service
    pub const CONTROL_SERVICE: Uuid = uuid!("0000ffd0-0000-1000-8000-00805f9b34fb");

    /// Write commands to the buds (WRITE | WRITE_WITHOUT_RESPONSE)
    pub const WRITE_CHAR: Uuid = uuid!("0000ffd1-0000-1000-8000-00805f9b34fb");

    /// Receive notifications (battery updates, status changes)
    pub const NOTIFY_CHAR: Uuid = uuid!("0000ffd2-0000-1000-8000-00805f9b34fb");
}

/// Known command byte sequences — fill in from your Wireshark/nRF capture.
pub mod cmds {
    /// Request battery status from the buds
    pub const BATTERY_REQUEST: &[u8] = &[0xAB, 0x00, 0x04, 0x00, 0x01, 0xFF, 0x00, 0x00];

    // ANC modes — 3 bytes differ between modes; sniff to confirm
    pub const ANC_OFF:          &[u8] = &[0xAB, 0x00, 0x05, 0x00, 0x04, 0x02, 0x00, 0x00, 0x00];
    pub const ANC_ON:           &[u8] = &[0xAB, 0x00, 0x05, 0x00, 0x04, 0x02, 0x01, 0x00, 0x00];
    pub const ANC_TRANSPARENCY: &[u8] = &[0xAB, 0x00, 0x05, 0x00, 0x04, 0x02, 0x02, 0x00, 0x00];

    // EQ: typically a longer payload with 10 band gains encoded as bytes
    // Values are placeholder — capture real values from HeyMelody app
    pub const EQ_FLAT:   &[u8] = &[0xAB, 0x00, 0x0C, 0x00, 0x03, 0x01, 0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00];
    pub const EQ_BASS:   &[u8] = &[0xAB, 0x00, 0x0C, 0x00, 0x03, 0x01, 0x06,0x05,0x03,0x00,0x00,0x00,0x00,0x00,0x00,0x00];
    pub const EQ_TREBLE: &[u8] = &[0xAB, 0x00, 0x0C, 0x00, 0x03, 0x01, 0x00,0x00,0x00,0x02,0x04,0x05,0x06,0x06,0x05,0x04];
    pub const EQ_VOCAL:  &[u8] = &[0xAB, 0x00, 0x0C, 0x00, 0x03, 0x01, 0x00,0x00,0x02,0x04,0x04,0x04,0x02,0x00,0x00,0x00];
}

pub struct Protocol {
    device: Peripheral,
}

impl Protocol {
    pub fn new(device: Peripheral) -> Self {
        Self { device }
    }

    /// Write a raw command to the control characteristic.
    pub async fn write(&self, data: &[u8]) -> Result<()> {
        let chars = self.device.characteristics();
        let ch = chars
            .iter()
            .find(|c| c.uuid == uuids::WRITE_CHAR)
            .ok_or_else(|| anyhow::anyhow!(
                "Write characteristic {} not found — run gatt-dump and update uuids::WRITE_CHAR",
                uuids::WRITE_CHAR
            ))?;
        self.device.write(ch, data, WriteType::WithoutResponse).await?;
        Ok(())
    }

    /// Subscribe to notifications from the buds.
    pub async fn start_notifications(&self) -> Result<()> {
        let chars = self.device.characteristics();
        let ch = chars
            .iter()
            .find(|c| c.uuid == uuids::NOTIFY_CHAR)
            .ok_or_else(|| anyhow::anyhow!(
                "Notify characteristic {} not found — run gatt-dump and update uuids::NOTIFY_CHAR",
                uuids::NOTIFY_CHAR
            ))?;
        self.device.subscribe(ch).await?;
        Ok(())
    }

    /// Read a response notification (blocks until one arrives).
    /// Call `start_notifications` first.
    pub async fn read_notification(&self) -> Result<Vec<u8>> {
        use btleplug::api::Peripheral as _;
        use futures::StreamExt;
        let mut stream = self.device.notifications().await?;
        if let Some(notif) = stream.next().await {
            return Ok(notif.value);
        }
        anyhow::bail!("Notification stream ended unexpectedly")
    }
}

/// Parse a battery response notification.
/// Packet layout is a guess based on similar OPPO/Realme earbuds.
/// Adjust offsets once you've captured real data.
pub fn parse_battery_response(data: &[u8]) -> Option<(u8, u8, u8)> {
    // Example assumed layout: [header...][left%][right%][case%]
    if data.len() >= 10 && data[0] == 0xAB {
        let left  = data[7].min(100);
        let right = data[8].min(100);
        let case  = data[9].min(100);
        Some((left, right, case))
    } else {
        None
    }
}
