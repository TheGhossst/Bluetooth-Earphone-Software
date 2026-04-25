/// BLE scanning and connection via btleplug (WinRT backend on Windows).
///
/// OnePlus Nord Buds 3R advertise over BLE and may also offer a Classic
/// Bluetooth RFCOMM channel for certain commands. This module handles BLE.
use anyhow::{anyhow, Result};
use btleplug::api::{Central, Manager as _, Peripheral as _, ScanFilter};
use btleplug::platform::{Adapter, Manager, Peripheral};
use log::{debug, info};
use std::time::Duration;
use tokio::time;

/// Advertisement names the Nord Buds 3R can appear under.
/// Run `gatt-dump` first to confirm what your unit advertises.
const KNOWN_NAMES: &[&str] = &[
    "Nord Buds 3R",
    "OnePlus Nord Buds 3R",
];

/// Scan for up to `timeout` seconds and return the first matching peripheral.
pub async fn find_earbuds() -> Result<Peripheral> {
    let manager = Manager::new().await?;
    let adapters = manager.adapters().await?;
    let adapter: Adapter = adapters
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("No Bluetooth adapter found"))?;

    info!("Using adapter: {:?}", adapter.adapter_info().await?);
    adapter.start_scan(ScanFilter::default()).await?;

    // Poll for up to 15 seconds
    for i in 0..30 {
        time::sleep(Duration::from_millis(500)).await;
        let peripherals = adapter.peripherals().await?;
        for p in peripherals {
            if let Some(props) = p.properties().await? {
                if let Some(name) = &props.local_name {
                    debug!("Found peripheral: {name}");
                    if KNOWN_NAMES.iter().any(|n| name.contains(n)) {
                        adapter.stop_scan().await?;
                        info!("Matched '{name}' after {}ms", (i + 1) * 500);
                        return Ok(p);
                    }
                }
            }
        }
    }

    adapter.stop_scan().await?;
    Err(anyhow!(
        "Nord Buds 3R not found. Make sure they are out of the case and in range."
    ))
}
