//! Classic Bluetooth RFCOMM. Windows resolves the channel from the 079A SDP record.

use super::{InHalf, Link, OutHalf};
use crate::identity::{is_nord_buds_3r, same_device};
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use tokio::sync::mpsc::{self, UnboundedReceiver};
use tokio::task::JoinHandle;
use windows::core::{GUID, HSTRING};
use windows::Devices::Bluetooth::Rfcomm::{RfcommDeviceService, RfcommServiceId};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Networking::Sockets::StreamSocket;
use windows::Storage::Streams::{DataReader, DataWriter, InputStreamOptions};

const OPO_GUID: GUID = GUID::from_u128(0x0000_079a_d102_11e1_9b23_0002_5b00_a5a5);

pub(crate) struct RfcommServiceInfo {
    pub name: String,
    pub address: String,
    pub device_id: String,
}

pub(crate) struct Opened {
    pub link: RfcommLink,
    pub name: String,
    pub address: String,
}

pub(crate) struct RfcommLink {
    out: RfcommOut,
    inp: RfcommIn,
}

pub(crate) struct RfcommOut {
    writer: DataWriter,
    socket: StreamSocket,
    service: RfcommDeviceService,
    reader: JoinHandle<()>,
}

pub(crate) struct RfcommIn {
    rx: UnboundedReceiver<Vec<u8>>,
}

impl Link for RfcommLink {
    type Out = RfcommOut;
    type In = RfcommIn;

    fn split(self) -> (Self::Out, Self::In) {
        (self.out, self.inp)
    }
}

#[async_trait]
impl OutHalf for RfcommOut {
    async fn send(&mut self, bytes: &[u8]) -> Result<()> {
        self.writer.WriteBytes(bytes).context("RFCOMM write")?;
        let stored = self.writer.StoreAsync()?.await.context("RFCOMM store")?;
        if stored == 0 {
            anyhow::bail!("RFCOMM write stored 0 bytes");
        }
        let _ = self.writer.FlushAsync()?.await.context("RFCOMM flush")?;
        Ok(())
    }

    async fn close(&mut self) -> Result<()> {
        let _ = self.socket.Close();
        self.reader.abort();
        let _ = self.writer.Close();
        let _ = self.service.Close();
        Ok(())
    }
}

impl Drop for RfcommOut {
    fn drop(&mut self) {
        self.reader.abort();
        let _ = self.socket.Close();
        let _ = self.service.Close();
    }
}

#[async_trait]
impl InHalf for RfcommIn {
    async fn recv(&mut self) -> Result<Vec<u8>> {
        self.rx
            .recv()
            .await
            .ok_or_else(|| anyhow!("RFCOMM stream ended"))
    }
}

pub(crate) async fn list_services() -> Result<Vec<RfcommServiceInfo>> {
    let selector = RfcommDeviceService::GetDeviceSelector(&RfcommServiceId::FromUuid(OPO_GUID)?)?;
    let devices = DeviceInformation::FindAllAsyncAqsFilter(&selector)?
        .await
        .context("enumerating RFCOMM service 079A")?;
    let mut services = Vec::new();
    let count = devices.Size()?;
    for index in 0..count {
        let info = devices.GetAt(index)?;
        let device_id = info.Id()?.to_string();
        let listed_name = info.Name()?.to_string();
        let id = HSTRING::from(&device_id);
        match RfcommDeviceService::FromIdAsync(&id)?.await {
            Ok(service) => {
                let (name, address) = device_label(&service, &listed_name);
                services.push(RfcommServiceInfo {
                    name,
                    address,
                    device_id,
                });
            }
            Err(err) => {
                log::warn!("RFCOMM service {listed_name} ({device_id}) did not open: {err}");
            }
        }
    }
    Ok(services)
}

pub(crate) async fn open(wanted: Option<&str>) -> Result<Opened> {
    let services = list_services().await?;
    let chosen = choose(&services, wanted)?.clone_info();
    log::info!(
        "opening RFCOMM to {} ({})",
        chosen.name,
        if chosen.address.is_empty() {
            chosen.device_id.as_str()
        } else {
            chosen.address.as_str()
        }
    );
    let link = connect_id(&chosen.device_id).await?;
    let address = if chosen.address.is_empty() {
        chosen.device_id.clone()
    } else {
        chosen.address.clone()
    };
    Ok(Opened {
        link,
        name: chosen.name,
        address,
    })
}

async fn connect_id(device_id: &str) -> Result<RfcommLink> {
    let id = HSTRING::from(device_id);
    let service = RfcommDeviceService::FromIdAsync(&id)?
        .await
        .with_context(|| format!("opening RFCOMM service for {device_id}"))?;
    match service.RequestAccessAsync()?.await {
        Ok(status) => log::info!("RFCOMM access is {status:?}"),
        Err(err) => log::warn!("RFCOMM access request failed: {err}"),
    }
    let socket = StreamSocket::new().context("creating an RFCOMM socket")?;
    let host = service.ConnectionHostName().context("RFCOMM host")?;
    let channel = service
        .ConnectionServiceName()
        .context("RFCOMM channel from SDP")?;
    log::info!("RFCOMM channel {channel}");
    socket
        .ConnectAsync(&host, &channel)?
        .await
        .with_context(|| format!("connecting RFCOMM channel {channel}"))?;

    let reader = DataReader::CreateDataReader(&socket.InputStream()?)?;
    reader.SetInputStreamOptions(InputStreamOptions::Partial)?;
    let writer = DataWriter::CreateDataWriter(&socket.OutputStream()?)?;
    let (tx, rx) = mpsc::unbounded_channel();
    let reader_task = tokio::spawn(async move {
        loop {
            let loaded = match reader.LoadAsync(512) {
                Ok(operation) => match operation.await {
                    Ok(0) => break,
                    Ok(count) => count,
                    Err(err) => {
                        log::debug!("RFCOMM read ended: {err}");
                        break;
                    }
                },
                Err(err) => {
                    log::debug!("RFCOMM read ended: {err}");
                    break;
                }
            };
            let mut buf = vec![0u8; usize::try_from(loaded).unwrap_or(0)];
            if let Err(err) = reader.ReadBytes(&mut buf) {
                log::debug!("RFCOMM read ended: {err}");
                break;
            }
            if tx.send(buf).is_err() {
                break;
            }
        }
    });
    Ok(RfcommLink {
        out: RfcommOut {
            writer,
            socket,
            service,
            reader: reader_task,
        },
        inp: RfcommIn { rx },
    })
}

fn choose<'a>(
    services: &'a [RfcommServiceInfo],
    wanted: Option<&str>,
) -> Result<&'a RfcommServiceInfo> {
    if services.is_empty() {
        anyhow::bail!("no paired device is exposing RFCOMM service 079A");
    }
    if let Some(wanted) = wanted {
        return services
            .iter()
            .find(|service| {
                same_device(&service.address, wanted) || same_device(&service.device_id, wanted)
            })
            .ok_or_else(|| anyhow!("no RFCOMM service matches {wanted}"));
    }
    let named: Vec<_> = services
        .iter()
        .filter(|service| is_nord_buds_3r(&service.name))
        .collect();
    match named.len() {
        1 => Ok(named[0]),
        0 => anyhow::bail!(
            "paired 079A services are not Nord Buds 3R ({})",
            names(services)
        ),
        _ => anyhow::bail!(
            "several Nord Buds 3R services matched; pass --address. {}",
            names(services)
        ),
    }
}

fn names(services: &[RfcommServiceInfo]) -> String {
    services
        .iter()
        .map(|service| {
            if service.name.is_empty() {
                service.device_id.as_str()
            } else {
                service.name.as_str()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn device_label(service: &RfcommDeviceService, fallback: &str) -> (String, String) {
    let device = service.Device().ok();
    let name = device
        .as_ref()
        .and_then(|device| device.Name().ok())
        .map(|name| name.to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| fallback.to_owned());
    let address = device
        .as_ref()
        .and_then(|device| device.BluetoothAddress().ok())
        .map(format_bluetooth_address)
        .unwrap_or_default();
    (name, address)
}

fn format_bluetooth_address(addr: u64) -> String {
    let bytes = addr.to_be_bytes();
    format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7]
    )
}

impl RfcommServiceInfo {
    fn clone_info(&self) -> Self {
        Self {
            name: self.name.clone(),
            address: self.address.clone(),
            device_id: self.device_id.clone(),
        }
    }
}
