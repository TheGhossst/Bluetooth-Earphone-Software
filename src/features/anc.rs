use anyhow::Result;
use clap::ValueEnum;
use crate::protocol::{self, Protocol};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum AncMode {
    Off,
    Anc,
    Transparency,
}

pub async fn set_anc_mode(proto: &Protocol, mode: AncMode) -> Result<()> {
    let cmd = match mode {
        AncMode::Off          => protocol::cmds::ANC_OFF,
        AncMode::Anc          => protocol::cmds::ANC_ON,
        AncMode::Transparency => protocol::cmds::ANC_TRANSPARENCY,
    };
    proto.write(cmd).await
}
