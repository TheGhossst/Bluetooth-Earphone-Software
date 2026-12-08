//! Link halves. The session task reads one half while it writes the other.

use anyhow::Result;
use async_trait::async_trait;

#[cfg(test)]
pub(crate) mod memory;

pub(crate) mod ble;

#[cfg(windows)]
pub(crate) mod rfcomm;

#[async_trait]
pub(crate) trait OutHalf: Send + 'static {
    async fn send(&mut self, bytes: &[u8]) -> Result<()>;
    async fn close(&mut self) -> Result<()>;
}

#[async_trait]
pub(crate) trait InHalf: Send + 'static {
    async fn recv(&mut self) -> Result<Vec<u8>>;
}

pub(crate) trait Link: Send + 'static {
    type Out: OutHalf;
    type In: InHalf;
    fn split(self) -> (Self::Out, Self::In);
}
