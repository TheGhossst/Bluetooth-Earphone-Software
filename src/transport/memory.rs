use super::{InHalf, Link, OutHalf};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

pub(crate) struct MemoryLink {
    tx: UnboundedSender<Vec<u8>>,
    rx: UnboundedReceiver<Vec<u8>>,
}

pub(crate) struct MemoryOut {
    tx: UnboundedSender<Vec<u8>>,
}

pub(crate) struct MemoryIn {
    rx: UnboundedReceiver<Vec<u8>>,
}

impl MemoryLink {
    pub(crate) fn pair() -> (Self, Self) {
        let (to_peer, from_local) = mpsc::unbounded_channel();
        let (to_local, from_peer) = mpsc::unbounded_channel();
        (
            Self {
                tx: to_peer,
                rx: from_peer,
            },
            Self {
                tx: to_local,
                rx: from_local,
            },
        )
    }
}

impl Link for MemoryLink {
    type Out = MemoryOut;
    type In = MemoryIn;

    fn split(self) -> (Self::Out, Self::In) {
        (MemoryOut { tx: self.tx }, MemoryIn { rx: self.rx })
    }
}

#[async_trait]
impl OutHalf for MemoryOut {
    async fn send(&mut self, bytes: &[u8]) -> Result<()> {
        self.tx
            .send(bytes.to_vec())
            .map_err(|_| anyhow!("memory link closed"))
    }

    async fn close(&mut self) -> Result<()> {
        let (closed, _) = mpsc::unbounded_channel();
        self.tx = closed;
        Ok(())
    }
}

#[async_trait]
impl InHalf for MemoryIn {
    async fn recv(&mut self) -> Result<Vec<u8>> {
        self.rx
            .recv()
            .await
            .ok_or_else(|| anyhow!("memory link closed"))
    }
}
