//! BLE fallback. Subscribe to notifications before anything is written.

use super::{InHalf, Link, OutHalf};
use crate::identity::{is_nord_buds_3r, same_device};
use crate::protocol::{is_notify_char, is_opo_service, is_write_char};
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use btleplug::api::Characteristic;
use btleplug::api::{Central, CharPropFlags, Manager as _, Peripheral as _, ScanFilter, WriteType};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::StreamExt;
use std::collections::HashSet;
use std::time::Duration;
use tokio::sync::mpsc::{self, UnboundedReceiver};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout, Instant};
use uuid::Uuid;

const NOT_FOUND: &str = "Nord Buds 3R not found. Pair them in Windows Bluetooth settings, take them out of the case, and close HeyMelody (only one control connection can be open).";

pub(crate) struct Observed {
    pub peripheral: Peripheral,
    pub name: String,
    pub address: String,
    pub id: String,
    pub opo: bool,
}

pub(crate) struct GattChar {
    pub uuid: Uuid,
    pub properties: String,
    pub interesting: bool,
}

pub(crate) struct GattSnapshot {
    pub uuid: Uuid,
    pub characteristics: Vec<GattChar>,
}

enum Keep {
    Match(Option<String>),
    All,
}

pub(crate) struct BleLink {
    out: BleOut,
    inp: BleIn,
}

pub(crate) struct BleOut {
    peripheral: Peripheral,
    write: Characteristic,
    notify: Characteristic,
    reader: JoinHandle<()>,
}

pub(crate) struct BleIn {
    rx: UnboundedReceiver<Vec<u8>>,
}

impl Link for BleLink {
    type Out = BleOut;
    type In = BleIn;

    fn split(self) -> (Self::Out, Self::In) {
        (self.out, self.inp)
    }
}

#[async_trait]
impl OutHalf for BleOut {
    async fn send(&mut self, bytes: &[u8]) -> Result<()> {
        self.peripheral
            .write(&self.write, bytes, WriteType::WithoutResponse)
            .await
            .context("BLE write")
    }

    async fn close(&mut self) -> Result<()> {
        self.reader.abort();
        if let Err(err) = self.peripheral.unsubscribe(&self.notify).await {
            log::debug!("BLE unsubscribe: {err}");
        }
        if let Err(err) = self.peripheral.disconnect().await {
            log::debug!("BLE disconnect: {err}");
        }
        Ok(())
    }
}

impl Drop for BleOut {
    fn drop(&mut self) {
        self.reader.abort();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let peripheral = self.peripheral.clone();
            handle.spawn(async move {
                let _ = peripheral.disconnect().await;
            });
        }
    }
}

#[async_trait]
impl InHalf for BleIn {
    async fn recv(&mut self) -> Result<Vec<u8>> {
        self.rx
            .recv()
            .await
            .ok_or_else(|| anyhow!("BLE notification stream ended"))
    }
}

pub(crate) async fn connect(wanted: Option<&str>) -> Result<(BleLink, Observed)> {
    let manager = Manager::new()
        .await
        .context("opening the Bluetooth manager")?;
    let adapters = manager
        .adapters()
        .await
        .context("listing Bluetooth adapters")?;
    if adapters.is_empty() {
        anyhow::bail!("No Bluetooth adapter found");
    }
    if let Some(device) = known_match(&adapters, wanted).await? {
        match open(&device.peripheral).await {
            Ok(link) => return Ok((link, device)),
            Err(err) => log::warn!("cached BLE device did not connect ({err}); scanning"),
        }
    }
    let device = scan_first(adapters, wanted).await?;
    let link = open(&device.peripheral).await?;
    Ok((link, device))
}

pub(crate) async fn nearby(all: bool, limit: Duration) -> Result<Vec<Observed>> {
    let manager = Manager::new()
        .await
        .context("opening the Bluetooth manager")?;
    let adapters = manager
        .adapters()
        .await
        .context("listing Bluetooth adapters")?;
    if adapters.is_empty() {
        anyhow::bail!("No Bluetooth adapter found");
    }
    let mode = if all { Keep::All } else { Keep::Match(None) };
    let started = start_scans(adapters).await?;
    let found = collect(&started, &mode, limit, false).await;
    stop_scans(&started).await;
    found
}

pub(crate) async fn read_gatt(peripheral: &Peripheral) -> Result<Vec<GattSnapshot>> {
    if !peripheral.is_connected().await.unwrap_or(false) {
        timeout(Duration::from_secs(10), peripheral.connect())
            .await
            .context("timed out connecting for the GATT dump")?
            .context("connecting for the GATT dump")?;
    }
    peripheral
        .discover_services()
        .await
        .context("discovering GATT services")?;
    let mut services = Vec::new();
    for service in peripheral.services() {
        let mut characteristics = Vec::new();
        for characteristic in &service.characteristics {
            let interesting = characteristic.properties.contains(CharPropFlags::WRITE)
                || characteristic
                    .properties
                    .contains(CharPropFlags::WRITE_WITHOUT_RESPONSE)
                || characteristic.properties.contains(CharPropFlags::NOTIFY)
                || characteristic.properties.contains(CharPropFlags::INDICATE);
            characteristics.push(GattChar {
                uuid: characteristic.uuid,
                properties: prop_labels(characteristic.properties),
                interesting,
            });
        }
        services.push(GattSnapshot {
            uuid: service.uuid,
            characteristics,
        });
    }
    Ok(services)
}

pub(crate) async fn disconnect(peripheral: &Peripheral) {
    if let Err(err) = peripheral.disconnect().await {
        log::debug!("BLE disconnect: {err}");
    }
}

async fn open(peripheral: &Peripheral) -> Result<BleLink> {
    if let Err(err) = connect_peripheral(peripheral).await {
        disconnect(peripheral).await;
        return Err(err);
    }
    if let Err(err) = peripheral.discover_services().await {
        disconnect(peripheral).await;
        return Err(err).context("discovering GATT services");
    }
    let (write, notify) = match find_chars(peripheral) {
        Ok(chars) => chars,
        Err(err) => {
            disconnect(peripheral).await;
            return Err(err);
        }
    };
    if let Err(err) = peripheral.subscribe(&notify).await {
        disconnect(peripheral).await;
        return Err(err).context("subscribing to notifications");
    }
    let stream = match peripheral.notifications().await {
        Ok(stream) => stream,
        Err(err) => {
            disconnect(peripheral).await;
            return Err(err).context("opening the notification stream");
        }
    };
    let notify_uuid = notify.uuid;
    let (tx, rx) = mpsc::unbounded_channel();
    let reader = tokio::spawn(async move {
        futures::pin_mut!(stream);
        while let Some(notification) = stream.next().await {
            if notification.uuid == notify_uuid && tx.send(notification.value).is_err() {
                break;
            }
        }
    });
    Ok(BleLink {
        out: BleOut {
            peripheral: peripheral.clone(),
            write,
            notify,
            reader,
        },
        inp: BleIn { rx },
    })
}

async fn connect_peripheral(peripheral: &Peripheral) -> Result<()> {
    if peripheral.is_connected().await.unwrap_or(false) {
        return Ok(());
    }
    timeout(Duration::from_secs(20), peripheral.connect())
        .await
        .context("timed out connecting over BLE")?
        .context("BLE connect")
}

fn find_chars(peripheral: &Peripheral) -> Result<(Characteristic, Characteristic)> {
    let chars: Vec<_> = peripheral.characteristics().into_iter().collect();
    let seen = list_chars(&chars);
    let write = chars
        .iter()
        .find(|characteristic| is_write_char(&characteristic.uuid))
        .cloned()
        .ok_or_else(|| anyhow!("write characteristic 0100079A was not found. saw: {seen}"))?;
    let notify = chars
        .iter()
        .find(|characteristic| is_notify_char(&characteristic.uuid))
        .cloned()
        .with_context(|| format!("notify characteristic 0200079A was not found. saw: {seen}"))?;
    Ok((write, notify))
}

fn list_chars(chars: &[Characteristic]) -> String {
    if chars.is_empty() {
        "(none)".to_owned()
    } else {
        chars
            .iter()
            .map(|characteristic| characteristic.uuid.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

async fn known_match(adapters: &[Adapter], wanted: Option<&str>) -> Result<Option<Observed>> {
    let mode = Keep::Match(wanted.map(str::to_owned));
    for adapter in adapters {
        let peripherals = match adapter.peripherals().await {
            Ok(list) => list,
            Err(err) => {
                log::warn!("listing known BLE devices: {err}");
                continue;
            }
        };
        for peripheral in peripherals {
            if let Some(device) = observe(peripheral).await {
                if keep(&device, &mode) {
                    log::info!(
                        "using known BLE device {} ({})",
                        display_name(&device.name),
                        device.address
                    );
                    return Ok(Some(device));
                }
            }
        }
    }
    Ok(None)
}

async fn scan_first(adapters: Vec<Adapter>, wanted: Option<&str>) -> Result<Observed> {
    let started = start_scans(adapters).await?;
    let mode = Keep::Match(wanted.map(str::to_owned));
    let found = collect(&started, &mode, Duration::from_secs(15), true).await;
    stop_scans(&started).await;
    found?.into_iter().next().ok_or_else(|| anyhow!(NOT_FOUND))
}

async fn start_scans(adapters: Vec<Adapter>) -> Result<Vec<Adapter>> {
    let mut started = Vec::new();
    for adapter in adapters {
        if let Ok(info) = adapter.adapter_info().await {
            log::info!("Using adapter: {info}");
        }
        match adapter.start_scan(ScanFilter::default()).await {
            Ok(()) => started.push(adapter),
            Err(err) => log::warn!("BLE scan did not start: {err}"),
        }
    }
    if started.is_empty() {
        anyhow::bail!("No Bluetooth adapter could scan");
    }
    Ok(started)
}

async fn stop_scans(adapters: &[Adapter]) {
    for adapter in adapters {
        if let Err(err) = adapter.stop_scan().await {
            log::warn!("stopping BLE scan: {err}");
        }
    }
}

async fn collect(
    adapters: &[Adapter],
    mode: &Keep,
    limit: Duration,
    stop_on_first: bool,
) -> Result<Vec<Observed>> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    let deadline = Instant::now() + limit;
    loop {
        for adapter in adapters {
            let peripherals = match adapter.peripherals().await {
                Ok(list) => list,
                Err(err) => {
                    log::warn!("listing BLE devices: {err}");
                    continue;
                }
            };
            for peripheral in peripherals {
                push_unique(&mut found, &mut seen, peripheral, mode).await;
            }
        }
        if stop_on_first && !found.is_empty() {
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        sleep(Duration::from_millis(500)).await;
    }
    Ok(found)
}

async fn push_unique(
    found: &mut Vec<Observed>,
    seen: &mut HashSet<String>,
    peripheral: Peripheral,
    mode: &Keep,
) {
    let id = peripheral.id().to_string();
    if seen.contains(&id) {
        return;
    }
    if let Some(device) = observe(peripheral).await {
        if keep(&device, mode) {
            seen.insert(device.id.clone());
            found.push(device);
        }
    }
}

async fn observe(peripheral: Peripheral) -> Option<Observed> {
    let props = match peripheral.properties().await {
        Ok(Some(props)) => props,
        _ => return None,
    };
    let name = props.local_name.unwrap_or_default();
    let address = props.address.to_string();
    let id = peripheral.id().to_string();
    let opo =
        props.services.iter().any(is_opo_service) || props.service_data.keys().any(is_opo_service);
    Some(Observed {
        peripheral,
        name,
        address,
        id,
        opo,
    })
}

fn keep(device: &Observed, mode: &Keep) -> bool {
    match mode {
        Keep::All => true,
        Keep::Match(wanted) => {
            if let Some(wanted) = wanted {
                same_device(&device.address, wanted) || same_device(&device.id, wanted)
            } else {
                is_nord_buds_3r(&device.name) || device.opo
            }
        }
    }
}

pub(crate) fn display_name(name: &str) -> &str {
    if name.is_empty() {
        "(unnamed)"
    } else {
        name
    }
}

fn prop_labels(props: CharPropFlags) -> String {
    let mut labels = Vec::new();
    for (flag, label) in [
        (CharPropFlags::READ, "READ"),
        (CharPropFlags::WRITE, "WRITE"),
        (
            CharPropFlags::WRITE_WITHOUT_RESPONSE,
            "WRITE_WITHOUT_RESPONSE",
        ),
        (CharPropFlags::NOTIFY, "NOTIFY"),
        (CharPropFlags::INDICATE, "INDICATE"),
    ] {
        if props.contains(flag) {
            labels.push(label);
        }
    }
    if labels.is_empty() {
        "-".to_owned()
    } else {
        labels.join(" | ")
    }
}
