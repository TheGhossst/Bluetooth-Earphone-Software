//! List paired RFCOMM service 079A and nearby BLE GATT tables.
//!
//! Usage: cargo run --bin gatt-dump
//!        cargo run --bin gatt-dump -- --all

use anyhow::Result;
use clap::Parser;

#[derive(Parser)]
#[command(name = "gatt-dump", about = "List Nord Buds control channels")]
struct Args {
    /// Print every nearby BLE device, not only Nord Buds candidates.
    #[arg(long)]
    all: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args = Args::parse();
    let report = nord_companion::dump(args.all).await?;
    print!("{report}");
    Ok(())
}
