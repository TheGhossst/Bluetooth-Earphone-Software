//! Find the earbuds and open one control link.

use crate::session::Session;
use crate::store;
use crate::transport::ble::{self, GattSnapshot, Observed};
use anyhow::{Context, Result};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportChoice {
    Auto,
    Rfcomm,
    Ble,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportKind {
    Rfcomm,
    Ble,
}

impl TransportKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rfcomm => "rfcomm",
            Self::Ble => "ble",
        }
    }
}

pub struct ConnectOptions {
    pub address: Option<String>,
    pub transport: TransportChoice,
}

pub struct Connected {
    pub session: Session,
    pub name: String,
    pub address: String,
    pub transport: TransportKind,
}

pub struct DumpReport {
    rfcomm: Vec<RfcommLine>,
    rfcomm_error: Option<String>,
    ble: Vec<BleLine>,
    ble_error: Option<String>,
    listed_all: bool,
}

struct RfcommLine {
    name: String,
    address: String,
    device_id: String,
}

struct BleLine {
    name: String,
    address: String,
    id: String,
    services: Vec<GattSnapshot>,
    error: Option<String>,
    inspected: bool,
}

/// Connect, then remember the device that answered.
pub async fn connect(options: ConnectOptions) -> Result<Connected> {
    let explicit = options.address.clone();
    let saved = if explicit.is_none() {
        store::load()
    } else {
        None
    };
    let address = explicit
        .clone()
        .or_else(|| saved.as_ref().map(|device| device.address.clone()));
    let connected = match try_connect(options.transport, address.as_deref()).await {
        Ok(connected) => connected,
        Err(err) if explicit.is_none() && address.is_some() => {
            log::warn!("saved device failed ({err}); discovering by name");
            try_connect(options.transport, None).await?
        }
        Err(err) => return Err(err),
    };
    if let Err(err) = store::save(
        &connected.address,
        &connected.name,
        connected.transport.as_str(),
    ) {
        log::warn!("could not remember this device: {err}");
    }
    log::info!(
        "Connected to {} via {}",
        ble::display_name(&connected.name),
        connected.transport.as_str()
    );
    Ok(connected)
}

/// List paired `079A` RFCOMM services and nearby BLE devices.
pub async fn dump(all: bool) -> Result<DumpReport> {
    let (rfcomm, rfcomm_error) = match list_rfcomm().await {
        Ok(lines) => (lines, None),
        Err(err) => (Vec::new(), Some(err.to_string())),
    };
    log::info!("Scanning BLE for 12s…");
    let ble_result = ble::nearby(all, Duration::from_secs(12)).await;
    let (ble, ble_error) = match ble_result {
        Ok(devices) => (inspect_all(devices).await, None),
        Err(err) => (Vec::new(), Some(err.to_string())),
    };
    Ok(DumpReport {
        rfcomm,
        rfcomm_error,
        ble,
        ble_error,
        listed_all: all,
    })
}

async fn try_connect(transport: TransportChoice, address: Option<&str>) -> Result<Connected> {
    match transport {
        TransportChoice::Rfcomm => open_rfcomm(address).await,
        TransportChoice::Ble => open_ble(address).await,
        TransportChoice::Auto => match open_rfcomm(address).await {
            Ok(connected) => Ok(connected),
            Err(err) => {
                log::warn!("RFCOMM unavailable ({err}); trying BLE");
                open_ble(address).await
            }
        },
    }
}

#[cfg(windows)]
async fn list_rfcomm() -> Result<Vec<RfcommLine>> {
    let services = crate::transport::rfcomm::list_services().await?;
    Ok(services
        .into_iter()
        .map(|service| RfcommLine {
            name: service.name,
            address: service.address,
            device_id: service.device_id,
        })
        .collect())
}

#[cfg(not(windows))]
async fn list_rfcomm() -> Result<Vec<RfcommLine>> {
    anyhow::bail!("RFCOMM discovery is implemented on Windows only");
}

#[cfg(windows)]
async fn open_rfcomm(address: Option<&str>) -> Result<Connected> {
    let opened = crate::transport::rfcomm::open(address)
        .await
        .context("RFCOMM")?;
    let session = Session::start(opened.link)
        .await
        .context("starting the OPOv1 session")?;
    Ok(Connected {
        session,
        name: opened.name,
        address: opened.address,
        transport: TransportKind::Rfcomm,
    })
}

#[cfg(not(windows))]
async fn open_rfcomm(_address: Option<&str>) -> Result<Connected> {
    anyhow::bail!("RFCOMM control is implemented on Windows only");
}

async fn open_ble(address: Option<&str>) -> Result<Connected> {
    let (link, device) = ble::connect(address).await.context("BLE")?;
    let session = Session::start(link)
        .await
        .context("starting the OPOv1 session")?;
    Ok(Connected {
        session,
        name: device.name,
        address: preferred_address(&device.address, &device.id),
        transport: TransportKind::Ble,
    })
}

fn preferred_address(address: &str, id: &str) -> String {
    let digits: String = address
        .chars()
        .filter(|ch| ch.is_ascii_hexdigit())
        .collect();
    if digits.len() >= 12 && digits.chars().any(|ch| ch != '0') {
        address.to_owned()
    } else {
        id.to_owned()
    }
}

async fn inspect_all(devices: Vec<Observed>) -> Vec<BleLine> {
    let mut lines = Vec::new();
    for device in devices {
        let inspected = device.opo || crate::identity::is_nord_buds_3r(&device.name);
        let mut line = BleLine {
            name: device.name,
            address: device.address,
            id: device.id,
            services: Vec::new(),
            error: None,
            inspected,
        };
        if inspected {
            match ble::read_gatt(&device.peripheral).await {
                Ok(services) => line.services = services,
                Err(err) => line.error = Some(err.to_string()),
            }
            ble::disconnect(&device.peripheral).await;
        }
        lines.push(line);
    }
    lines
}

impl std::fmt::Display for DumpReport {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(formatter, "RFCOMM service 079A")?;
        if let Some(err) = &self.rfcomm_error {
            writeln!(formatter, "  {err}")?;
        } else if self.rfcomm.is_empty() {
            writeln!(formatter, "  none")?;
        } else {
            for service in &self.rfcomm {
                let name = if service.name.is_empty() {
                    "(unnamed)"
                } else {
                    service.name.as_str()
                };
                writeln!(formatter, "  {name}")?;
                if !service.address.is_empty() {
                    writeln!(formatter, "    Address: {}", service.address)?;
                }
                writeln!(formatter, "    Id: {}", service.device_id)?;
            }
        }
        writeln!(formatter)?;
        writeln!(formatter, "BLE")?;
        if let Some(err) = &self.ble_error {
            writeln!(formatter, "  {err}")?;
        } else if self.ble.is_empty() {
            if self.listed_all {
                writeln!(formatter, "  none")?;
            } else {
                writeln!(
                    formatter,
                    "  no Nord Buds candidates. Re-run with --all to list every nearby device."
                )?;
            }
        } else {
            for device in &self.ble {
                write_ble(formatter, device)?;
            }
        }
        if !self.listed_all && self.ble_error.is_none() {
            writeln!(
                formatter,
                "\nCandidates are name matches and devices advertising service 079A."
            )?;
        }
        Ok(())
    }
}

fn write_ble(formatter: &mut std::fmt::Formatter<'_>, device: &BleLine) -> std::fmt::Result {
    writeln!(formatter, "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━")?;
    writeln!(formatter, "Device: {}", ble::display_name(&device.name))?;
    writeln!(formatter, "Address: {}", device.address)?;
    writeln!(formatter, "Id: {}", device.id)?;
    if !device.inspected {
        return Ok(());
    }
    if let Some(err) = &device.error {
        writeln!(formatter, "  GATT: {err}")?;
        return Ok(());
    }
    if device.services.is_empty() {
        writeln!(formatter, "  (no services)")?;
    }
    for service in &device.services {
        writeln!(formatter, "\n  Service: {}", service.uuid)?;
        for characteristic in &service.characteristics {
            writeln!(
                formatter,
                "    Characteristic: {}  [{}]",
                characteristic.uuid, characteristic.properties
            )?;
            if characteristic.interesting {
                writeln!(formatter, "      ^^^ candidate — possible control channel")?;
            }
        }
    }
    Ok(())
}
