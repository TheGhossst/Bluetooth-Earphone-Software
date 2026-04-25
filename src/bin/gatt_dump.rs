/// gatt-dump — run this FIRST to discover the real GATT UUIDs your
/// Nord Buds 3R expose. Copy the write/notify characteristic UUIDs into
/// src/protocol.rs → uuids::{WRITE_CHAR, NOTIFY_CHAR}.
///
/// Usage:  cargo run --bin gatt-dump

use anyhow::Result;
use btleplug::api::{Central, Manager as _, Peripheral as _, ScanFilter, CharPropFlags};
use btleplug::platform::Manager;
use std::time::Duration;
use tokio::time;

const SCAN_SECS: u64 = 12;

#[tokio::main]
async fn main() -> Result<()> {
    println!("Scanning for Bluetooth devices for {SCAN_SECS}s…");
    println!("Make sure your Nord Buds 3R are out of the case.");
    println!();

    let manager = Manager::new().await?;
    let adapter = manager.adapters().await?.into_iter().next()
        .ok_or_else(|| anyhow::anyhow!("No Bluetooth adapter found"))?;

    adapter.start_scan(ScanFilter::default()).await?;
    time::sleep(Duration::from_secs(SCAN_SECS)).await;
    adapter.stop_scan().await?;

    let peripherals = adapter.peripherals().await?;
    if peripherals.is_empty() {
        println!("No devices found. Ensure Bluetooth is on.");
        return Ok(());
    }

    for p in &peripherals {
        let props = p.properties().await?;
        let name = props
            .as_ref()
            .and_then(|pr| pr.local_name.clone())
            .unwrap_or_else(|| "(unnamed)".into());

        println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
        println!("Device: {name}");
        println!("Address: {:?}", p.id());

        // Only dump GATT for devices that look like OnePlus buds
        if !name.to_lowercase().contains("nord") && !name.to_lowercase().contains("oneplus") {
            continue;
        }

        println!("  → Connecting to {name}…");
        if let Err(e) = p.connect().await {
            println!("  Connect failed: {e}");
            continue;
        }
        p.discover_services().await?;

        for svc in p.services() {
            println!("\n  Service: {}", svc.uuid);
            for ch in &svc.characteristics {
                let props = ch.properties;
                let flags: Vec<&str> = [
                    (CharPropFlags::READ,               "READ"),
                    (CharPropFlags::WRITE,              "WRITE"),
                    (CharPropFlags::WRITE_WITHOUT_RESPONSE, "WRITE_WITHOUT_RESPONSE"),
                    (CharPropFlags::NOTIFY,             "NOTIFY"),
                    (CharPropFlags::INDICATE,           "INDICATE"),
                ]
                .iter()
                .filter_map(|(f, label)| if props.contains(*f) { Some(*label) } else { None })
                .collect();

                println!("    Characteristic: {}  [{}]", ch.uuid, flags.join(" | "));

                // Highlight the ones most likely to be the control channel
                if props.contains(CharPropFlags::WRITE_WITHOUT_RESPONSE)
                    || props.contains(CharPropFlags::WRITE)
                    || props.contains(CharPropFlags::NOTIFY)
                {
                    println!("      ^^^ CANDIDATE — update protocol.rs uuids with this");
                }
            }
        }

        let _ = p.disconnect().await;
    }

    println!("\n━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
    println!("Done. Copy the candidate UUIDs into src/protocol.rs.");
    Ok(())
}
