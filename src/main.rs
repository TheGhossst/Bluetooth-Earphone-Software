use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use nord_companion::protocol::{battery_from_frame, format_product_id};
use nord_companion::{connect, ConnectOptions, Connected, EqPreset, Session, TransportChoice};
use std::time::{Duration, Instant};
use tokio::time::{interval, MissedTickBehavior};

#[derive(Parser)]
#[command(
    name = "nord-companion",
    about = "OnePlus Nord Buds 3R companion for Windows"
)]
struct Cli {
    /// Bluetooth address or a previously saved device id.
    #[arg(long)]
    address: Option<String>,

    /// Prefer RFCOMM, BLE, or try RFCOMM and then BLE.
    #[arg(long, value_enum, default_value = "auto")]
    transport: TransportArg,

    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum TransportArg {
    Auto,
    Rfcomm,
    Ble,
}

#[derive(Subcommand)]
enum Command {
    /// Print battery levels.
    Battery,
    /// Print product id, battery, EQ, and game mode.
    Status,
    /// Print battery until Ctrl-C. Polls when the buds stay quiet.
    Monitor,
    /// Read or set the Sound Master EQ preset.
    Eq {
        /// get, balanced, serenade, or bass.
        #[arg(value_enum)]
        action: EqArg,
    },
    /// Read or set low-latency game mode.
    Game {
        /// get, on, or off.
        #[arg(value_enum)]
        action: GameArg,
    },
    /// Send hex bytes after the handshake. Spaces are optional.
    Raw { hex: String },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum EqArg {
    Get,
    Balanced,
    Serenade,
    Bass,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum GameArg {
    Get,
    On,
    Off,
}

#[tokio::main]
async fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let cli = Cli::parse();
    let connected = connect(ConnectOptions {
        address: cli.address,
        transport: match cli.transport {
            TransportArg::Auto => TransportChoice::Auto,
            TransportArg::Rfcomm => TransportChoice::Rfcomm,
            TransportArg::Ble => TransportChoice::Ble,
        },
    })
    .await?;

    let outcome = tokio::select! {
        result = dispatch(&connected, cli.command) => result,
        _ = tokio::signal::ctrl_c() => {
            println!();
            Ok(())
        }
    };
    connected.session.close().await?;
    outcome
}

async fn dispatch(connected: &Connected, command: Command) -> Result<()> {
    match command {
        Command::Battery => {
            println!("{}", connected.session.battery().await?);
        }
        Command::Status => print_status(connected).await?,
        Command::Monitor => monitor(&connected.session).await?,
        Command::Eq { action } => match action {
            EqArg::Get => println!("EQ: {}", connected.session.eq_get().await?),
            EqArg::Balanced => set_eq(connected, EqPreset::Balanced).await?,
            EqArg::Serenade => set_eq(connected, EqPreset::Serenade).await?,
            EqArg::Bass => set_eq(connected, EqPreset::Bass).await?,
        },
        Command::Game { action } => match action {
            GameArg::Get => println!("Game mode: {}", on_off(connected.session.game_get().await?)),
            GameArg::On => set_game(&connected.session, true).await?,
            GameArg::Off => set_game(&connected.session, false).await?,
        },
        Command::Raw { hex } => {
            let bytes = nord_companion::parse_hex(&hex)
                .map_err(|err| anyhow::anyhow!("parsing hex: {err}"))?;
            println!("Sent {}", nord_companion::to_hex(&bytes));
            match connected.session.send_raw(&bytes).await? {
                Some(frame) => println!(
                    "Received cmd={:#06x} seq={:#04x} {}",
                    frame.cmd,
                    frame.seq,
                    nord_companion::to_hex(&frame.payload)
                ),
                None => println!("No reply."),
            }
        }
    }
    Ok(())
}

async fn print_status(connected: &Connected) -> Result<()> {
    let name = if connected.name.is_empty() {
        "Nord Buds 3R"
    } else {
        connected.name.as_str()
    };
    println!("Name: {name}");
    println!("Address: {}", connected.address);
    println!("Transport: {}", connected.transport.as_str());
    match connected.session.product_id() {
        Some(raw) => println!("Product: {}", format_product_id(raw)),
        None => println!("Product: unknown"),
    }
    println!("{}", connected.session.battery().await?);
    match connected.session.eq_get().await {
        Ok(eq) => println!("EQ: {eq}"),
        Err(err) => println!("EQ: unavailable ({err})"),
    }
    match connected.session.game_get().await {
        Ok(on) => println!("Game mode: {}", on_off(on)),
        Err(err) => println!("Game mode: unavailable ({err})"),
    }
    Ok(())
}

async fn set_eq(connected: &Connected, preset: EqPreset) -> Result<()> {
    let status = connected.session.eq_set(preset).await?;
    if status.preset_id != preset.id() {
        eprintln!(
            "Buds report EQ id {} after setting {} (id {}).",
            status.preset_id,
            preset,
            preset.id()
        );
    }
    println!("EQ: {status}");
    Ok(())
}

async fn set_game(session: &Session, on: bool) -> Result<()> {
    let actual = session.game_set(on).await?;
    if actual != on {
        eprintln!(
            "Buds report game mode {} after setting {}.",
            on_off(actual),
            on_off(on)
        );
    }
    println!("Game mode: {}", on_off(actual));
    Ok(())
}

async fn monitor(session: &Session) -> Result<()> {
    println!("{}", session.battery().await?);
    let mut events = session.subscribe();
    let mut ticker = interval(Duration::from_secs(5));
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ticker.tick().await;
    let mut last = Instant::now();
    loop {
        tokio::select! {
            event = events.recv() => {
                match event {
                    Ok(frame) => {
                        if let Some(status) = battery_from_frame(&frame) {
                            println!("{status}");
                            last = Instant::now();
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            _ = ticker.tick() => {
                if last.elapsed() >= Duration::from_secs(5) {
                    println!("{}", session.battery().await?);
                    last = Instant::now();
                }
            }
        }
    }
    Ok(())
}

fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}
