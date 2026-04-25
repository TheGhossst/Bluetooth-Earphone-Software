mod ble;
mod protocol;
mod features;

use anyhow::Result;
use clap::{Parser, Subcommand};
use log::info;

#[derive(Parser)]
#[command(name = "nord-companion", about = "OnePlus Nord Buds 3R companion for Windows")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Connect and monitor (battery, etc.)
    Monitor,
    /// Print battery levels
    Battery,
    /// Set ANC mode
    Anc {
        /// off | anc | transparency
        #[arg(value_enum)]
        mode: features::anc::AncMode,
    },
    /// Apply EQ preset
    Eq {
        /// flat | bass | treble | vocal
        #[arg(value_enum)]
        preset: features::eq::EqPreset,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info"),
    )
    .init();

    let cli = Cli::parse();

    info!("Scanning for Nord Buds 3R…");
    let device = ble::find_earbuds().await?;
    info!("Found: {}", device.name().await?.unwrap_or_default());

    device.connect().await?;
    device.discover_services().await?;
    info!("Connected and services discovered.");

    let proto = protocol::Protocol::new(device);

    match cli.command {
        Commands::Monitor => {
            proto.start_notifications().await?;
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                let b = features::battery::read_battery(&proto).await?;
                println!("Battery → L: {}%  R: {}%  Case: {}%", b.left, b.right, b.case);
            }
        }
        Commands::Battery => {
            let b = features::battery::read_battery(&proto).await?;
            println!("Left: {}%  Right: {}%  Case: {}%", b.left, b.right, b.case);
        }
        Commands::Anc { mode } => {
            features::anc::set_anc_mode(&proto, mode).await?;
            println!("ANC set to {:?}", mode);
        }
        Commands::Eq { preset } => {
            features::eq::apply_preset(&proto, preset).await?;
            println!("EQ preset applied: {:?}", preset);
        }
    }

    Ok(())
}
