//! One reader task, sequenced commands, and reply matching.

use crate::protocol::{
    encode, game_query_payload, game_set_payload, parse_battery, parse_game_mode, parse_preset_id,
    to_hex, BatteryStatus, CodecError, Decoder, EqFamily, EqPreset, EqStatus, Frame, CMD_BATTERY,
    CMD_FEATURE_QUERY, CMD_FEATURE_SET, CMD_HELLO, CMD_PRODUCT, REGISTER_FRAME,
};
use crate::transport::{InHalf, Link, OutHalf};
use std::time::Duration;
use thiserror::Error;
use tokio::sync::{broadcast, mpsc, oneshot, Mutex};
use tokio::time::{timeout, Instant};

const CMD_TIMEOUT: Duration = Duration::from_secs(3);
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
/// The 3R does not answer product-id queries. Keep the wait short.
const PRODUCT_TIMEOUT: Duration = Duration::from_millis(500);
const REGISTER_WAIT: Duration = Duration::from_millis(1500);

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("timed out waiting for a reply to {cmd:#06x}")]
    Timeout { cmd: u16 },
    #[error("connection closed")]
    Closed,
    #[error("another command is already in flight")]
    Busy,
    #[error("the earbuds did not answer an EQ query")]
    EqUnsupported,
    #[error("game-mode reply was not understood: {raw}")]
    GameUnsupported { raw: String },
    #[error(transparent)]
    Codec(#[from] CodecError),
    #[error("{0}")]
    Io(String),
}

enum IoCmd {
    Request {
        cmd: u16,
        payload: Vec<u8>,
        timeout: Duration,
        reply: oneshot::Sender<Result<Frame, SessionError>>,
    },
    Raw {
        bytes: Vec<u8>,
        timeout: Duration,
        reply: oneshot::Sender<Result<Option<Frame>, SessionError>>,
    },
    Close,
}

enum Pending {
    Reply {
        cmd: u16,
        seq: u8,
        deadline: Instant,
        reply: oneshot::Sender<Result<Frame, SessionError>>,
    },
    Any {
        deadline: Instant,
        reply: oneshot::Sender<Result<Option<Frame>, SessionError>>,
    },
}

impl Pending {
    fn deadline(&self) -> Instant {
        match self {
            Self::Reply { deadline, .. } | Self::Any { deadline, .. } => *deadline,
        }
    }

    fn fail(self, err: SessionError) {
        match self {
            Self::Reply { reply, .. } => {
                let _ = reply.send(Err(err));
            }
            Self::Any { reply, .. } => {
                if matches!(err, SessionError::Timeout { .. }) {
                    let _ = reply.send(Ok(None));
                } else {
                    let _ = reply.send(Err(err));
                }
            }
        }
    }
}

/// A live control session. Dropping it asks the link to disconnect.
pub struct Session {
    cmd_tx: mpsc::UnboundedSender<IoCmd>,
    events: broadcast::Sender<Frame>,
    finished: Option<oneshot::Receiver<()>>,
    product: Option<Vec<u8>>,
    eq_family: Mutex<Option<EqFamily>>,
}

impl Session {
    pub(crate) async fn start<L: Link>(link: L) -> Result<Self, SessionError> {
        let (out, inp) = link.split();
        let (cmd_tx, cmds) = mpsc::unbounded_channel();
        let (events, _) = broadcast::channel(32);
        let (finished_tx, finished_rx) = oneshot::channel();
        let events_for_task = events.clone();
        tokio::spawn(async move {
            run_io(out, inp, cmds, events_for_task, finished_tx).await;
        });
        let mut session = Self {
            cmd_tx,
            events,
            finished: Some(finished_rx),
            product: None,
            eq_family: Mutex::new(None),
        };
        if let Err(err) = session.roundtrip(CMD_HELLO, &[], HANDSHAKE_TIMEOUT).await {
            log::warn!("HELLO was not acknowledged: {err}");
        }
        match session.roundtrip(CMD_PRODUCT, &[], PRODUCT_TIMEOUT).await {
            Ok(frame) => session.product = Some(frame.payload),
            Err(err) => log::warn!("product id was not acknowledged: {err}"),
        }
        Ok(session)
    }

    pub fn product_id(&self) -> Option<&[u8]> {
        self.product.as_deref()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Frame> {
        self.events.subscribe()
    }

    pub async fn battery(&self) -> Result<BatteryStatus, SessionError> {
        let frame = self.roundtrip(CMD_BATTERY, &[], CMD_TIMEOUT).await?;
        Ok(parse_battery(&frame.payload)?)
    }

    pub async fn eq_get(&self) -> Result<EqStatus, SessionError> {
        if let Some(family) = *self.eq_family.lock().await {
            return self.query_eq(family, CMD_TIMEOUT).await;
        }
        let mut last_timeout = None;
        for family in [EqFamily::Standard, EqFamily::Legacy] {
            match self.query_eq(family, PROBE_TIMEOUT).await {
                Ok(status) => {
                    *self.eq_family.lock().await = Some(family);
                    return Ok(status);
                }
                Err(err @ SessionError::Timeout { .. }) => last_timeout = Some(err),
                Err(SessionError::EqUnsupported) => {}
                Err(err) => return Err(err),
            }
        }
        Err(last_timeout.unwrap_or(SessionError::EqUnsupported))
    }

    pub async fn eq_set(&self, preset: EqPreset) -> Result<EqStatus, SessionError> {
        let family = self.eq_get().await?.family;
        let payload = family.set_payload(preset.id());
        self.write_command(family.set_cmd(), &payload).await?;
        self.query_eq(family, CMD_TIMEOUT).await
    }

    pub async fn game_get(&self) -> Result<bool, SessionError> {
        let frame = self
            .roundtrip(CMD_FEATURE_QUERY, &game_query_payload(), CMD_TIMEOUT)
            .await?;
        parse_game_mode(&frame.payload).ok_or_else(|| SessionError::GameUnsupported {
            raw: to_hex(&frame.payload),
        })
    }

    pub async fn game_set(&self, on: bool) -> Result<bool, SessionError> {
        let _current = self.game_get().await?;
        self.write_command(CMD_FEATURE_SET, &game_set_payload(on))
            .await?;
        self.game_get().await
    }

    /// Send bytes unchanged and return the next frame, if one arrives.
    pub async fn send_raw(&self, bytes: &[u8]) -> Result<Option<Frame>, SessionError> {
        self.send_raw_timeout(bytes, CMD_TIMEOUT).await
    }

    pub async fn close(mut self) -> Result<(), SessionError> {
        let _ = self.cmd_tx.send(IoCmd::Close);
        if let Some(finished) = self.finished.take() {
            let _ = timeout(Duration::from_secs(3), finished).await;
        }
        Ok(())
    }

    async fn query_eq(&self, family: EqFamily, limit: Duration) -> Result<EqStatus, SessionError> {
        let frame = self.roundtrip(family.query_cmd(), &[], limit).await?;
        let preset_id = parse_preset_id(&frame.payload).ok_or(SessionError::EqUnsupported)?;
        Ok(EqStatus {
            preset_id,
            preset: EqPreset::from_id(preset_id),
            raw: frame.payload,
            family,
        })
    }

    async fn write_command(&self, cmd: u16, payload: &[u8]) -> Result<Frame, SessionError> {
        match self.roundtrip(cmd, payload, CMD_TIMEOUT).await {
            Err(SessionError::Timeout { .. }) => {
                log::info!("no reply to {cmd:#06x}; sending the register frame and retrying once");
                self.send_raw_timeout(REGISTER_FRAME, REGISTER_WAIT).await?;
                self.roundtrip(cmd, payload, CMD_TIMEOUT).await
            }
            other => other,
        }
    }

    async fn roundtrip(
        &self,
        cmd: u16,
        payload: &[u8],
        limit: Duration,
    ) -> Result<Frame, SessionError> {
        let (reply, rx) = oneshot::channel();
        self.cmd_tx
            .send(IoCmd::Request {
                cmd,
                payload: payload.to_vec(),
                timeout: limit,
                reply,
            })
            .map_err(|_| SessionError::Closed)?;
        rx.await.map_err(|_| SessionError::Closed)?
    }

    async fn send_raw_timeout(
        &self,
        bytes: &[u8],
        limit: Duration,
    ) -> Result<Option<Frame>, SessionError> {
        let (reply, rx) = oneshot::channel();
        self.cmd_tx
            .send(IoCmd::Raw {
                bytes: bytes.to_vec(),
                timeout: limit,
                reply,
            })
            .map_err(|_| SessionError::Closed)?;
        rx.await.map_err(|_| SessionError::Closed)?
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(IoCmd::Close);
    }
}

async fn run_io<O, I>(
    mut out: O,
    mut inp: I,
    mut cmds: mpsc::UnboundedReceiver<IoCmd>,
    events: broadcast::Sender<Frame>,
    finished: oneshot::Sender<()>,
) where
    O: OutHalf,
    I: InHalf,
{
    let mut decoder = Decoder::new();
    let mut seq: u8 = 1;
    let mut pending: Option<Pending> = None;
    loop {
        let deadline = pending.as_ref().map(Pending::deadline);
        tokio::select! {
            incoming = inp.recv() => {
                match incoming {
                    Ok(bytes) => on_bytes(&mut decoder, &events, &mut pending, &bytes),
                    Err(err) => {
                        if let Some(pending) = pending.take() {
                            pending.fail(SessionError::Io(err.to_string()));
                        }
                        break;
                    }
                }
            }
            cmd = cmds.recv() => {
                match cmd {
                    Some(IoCmd::Close) | None => {
                        if let Some(pending) = pending.take() {
                            pending.fail(SessionError::Closed);
                        }
                        break;
                    }
                    Some(cmd) => {
                        if let Err(err) = on_cmd(&mut out, &mut seq, &mut pending, cmd).await {
                            log::warn!("send failed: {err}");
                            break;
                        }
                    }
                }
            }
            () = wait_until(deadline) => {
                if let Some(pending) = pending.take() {
                    let err = match &pending {
                        Pending::Reply { cmd, .. } => SessionError::Timeout { cmd: *cmd },
                        Pending::Any { .. } => SessionError::Timeout { cmd: 0 },
                    };
                    log::debug!("command timed out");
                    pending.fail(err);
                }
            }
        }
    }
    if let Err(err) = out.close().await {
        log::warn!("closing the link: {err}");
    }
    let _ = finished.send(());
}

fn on_bytes(
    decoder: &mut Decoder,
    events: &broadcast::Sender<Frame>,
    pending: &mut Option<Pending>,
    bytes: &[u8],
) {
    log::debug!("RX {}", to_hex(bytes));
    decoder.push_bytes(bytes);
    loop {
        match decoder.next_frame() {
            Ok(Some(frame)) => deliver(events, pending, frame),
            Ok(None) => break,
            Err(err) => log::warn!("dropping a malformed frame: {err}"),
        }
    }
}

fn deliver(events: &broadcast::Sender<Frame>, pending: &mut Option<Pending>, frame: Frame) {
    log::debug!(
        "RX frame cmd={:#06x} seq={:#04x} {}",
        frame.cmd,
        frame.seq,
        to_hex(&frame.payload)
    );
    let matched = match pending {
        Some(Pending::Reply { cmd, seq, .. }) => frame.is_reply_to(*cmd, *seq),
        Some(Pending::Any { .. }) => true,
        None => false,
    };
    if !matched {
        let _ = events.send(frame);
        return;
    }
    match pending.take() {
        Some(Pending::Reply { reply, .. }) => {
            let _ = reply.send(Ok(frame));
        }
        Some(Pending::Any { reply, .. }) => {
            let _ = reply.send(Ok(Some(frame)));
        }
        None => {}
    }
}

async fn on_cmd<O: OutHalf>(
    out: &mut O,
    seq: &mut u8,
    pending: &mut Option<Pending>,
    cmd: IoCmd,
) -> Result<(), SessionError> {
    if pending.is_some() {
        match cmd {
            IoCmd::Request { reply, .. } => {
                let _ = reply.send(Err(SessionError::Busy));
            }
            IoCmd::Raw { reply, .. } => {
                let _ = reply.send(Err(SessionError::Busy));
            }
            IoCmd::Close => {}
        }
        return Ok(());
    }
    match cmd {
        IoCmd::Request {
            cmd,
            payload,
            timeout: limit,
            reply,
        } => {
            let frame = Frame {
                cmd,
                seq: next_seq(seq),
                payload,
            };
            let bytes = match encode(&frame) {
                Ok(bytes) => bytes,
                Err(err) => {
                    let _ = reply.send(Err(err.into()));
                    return Ok(());
                }
            };
            if let Err(err) = send_bytes(out, &bytes).await {
                let _ = reply.send(Err(SessionError::Io(err.to_string())));
                return Err(err);
            }
            *pending = Some(Pending::Reply {
                cmd: frame.cmd,
                seq: frame.seq,
                deadline: Instant::now() + limit,
                reply,
            });
        }
        IoCmd::Raw {
            bytes,
            timeout: limit,
            reply,
        } => {
            if let Err(err) = send_bytes(out, &bytes).await {
                let _ = reply.send(Err(SessionError::Io(err.to_string())));
                return Err(err);
            }
            *pending = Some(Pending::Any {
                deadline: Instant::now() + limit,
                reply,
            });
        }
        IoCmd::Close => {}
    }
    Ok(())
}

async fn send_bytes<O: OutHalf>(out: &mut O, bytes: &[u8]) -> Result<(), SessionError> {
    log::debug!("TX {}", to_hex(bytes));
    out.send(bytes)
        .await
        .map_err(|err| SessionError::Io(err.to_string()))
}

fn next_seq(seq: &mut u8) -> u8 {
    let current = *seq;
    *seq = seq.wrapping_add(1);
    if *seq == 0 {
        *seq = 1;
    }
    current
}

async fn wait_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use crate::protocol::{
        encode, BatteryStatus, Frame, CMD_BATTERY, CMD_HELLO, CMD_PRODUCT, SAMPLE_BATTERY_PAYLOAD,
    };
    use crate::session::Session;
    use crate::transport::memory::MemoryLink;
    use crate::transport::{InHalf, Link, OutHalf};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::time::timeout;

    #[tokio::test]
    async fn session_reads_battery_from_memory_link() {
        let result = timeout(Duration::from_secs(5), exercise()).await;
        let result = result.expect("session test timed out");
        result.expect("session");
    }

    async fn exercise() -> Result<(), super::SessionError> {
        let (local, peer) = MemoryLink::pair();
        let (mut peer_out, mut peer_in) = peer.split();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_task = Arc::clone(&seen);
        let peer_task = tokio::spawn(async move {
            let mut decoder = crate::protocol::Decoder::new();
            while let Ok(chunk) = peer_in.recv().await {
                decoder.push_bytes(&chunk);
                loop {
                    let frame = match decoder.next_frame() {
                        Ok(Some(frame)) => frame,
                        Ok(None) => break,
                        Err(_) => continue,
                    };
                    seen_task.lock().expect("seen").push(frame.cmd);
                    let payload = match frame.cmd {
                        CMD_PRODUCT => b"065854".to_vec(),
                        CMD_BATTERY => SAMPLE_BATTERY_PAYLOAD.to_vec(),
                        _ => Vec::new(),
                    };
                    let reply = encode(&Frame {
                        cmd: frame.cmd | 0x8000,
                        seq: frame.seq,
                        payload,
                    })
                    .expect("reply");
                    peer_out.send(&reply).await.expect("peer send");
                }
            }
        });

        let session = Session::start(local).await?;
        assert_eq!(session.product_id(), Some(b"065854".as_slice()));
        let battery = session.battery().await?;
        assert_eq!(
            battery,
            BatteryStatus {
                left: Some(crate::protocol::BatteryLevel {
                    percent: 90,
                    charging: false,
                }),
                right: Some(crate::protocol::BatteryLevel {
                    percent: 90,
                    charging: false,
                }),
                case: Some(crate::protocol::BatteryLevel {
                    percent: 0,
                    charging: false,
                }),
            }
        );
        let cmds = seen.lock().expect("seen").clone();
        assert!(cmds.contains(&CMD_HELLO));
        assert!(cmds.contains(&CMD_PRODUCT));
        assert!(cmds.contains(&CMD_BATTERY));
        session.close().await?;
        peer_task.abort();
        Ok(())
    }
}
