# nord-companion

Windows companion for the OnePlus Nord Buds 3R.

The buds have no ANC toggle. Call noise reduction stays in the earbuds. This app reads battery level, switches the Sound Master EQ (Balanced, Serenade, Bass), and turns game mode on or off.

Control uses the HeyMelody OPOv1 protocol on Bluetooth service `079A`. The app opens the classic Bluetooth RFCOMM channel from the paired device's SDP record, and falls back to BLE if that channel is not there. On the 3R, RFCOMM is the link that answers. Audio keeps using the normal Bluetooth connection.

Only one control link can be open. Close HeyMelody before connecting, and do not run the window and the command line at the same time.

## Prerequisites

- Windows 10 or 11
- Rust: https://rustup.rs
- Nord Buds 3R paired in Windows Settings → Bluetooth, out of the case, and in range

## Window

```powershell
cargo run
```

That opens a dark window: left, right, and case battery, one control for Balanced / Serenade / Bass, and a game-mode switch. Battery refreshes on its own. **Refresh** reads the buds again. If they do not answer, **Try again** reconnects.

The window keeps the connection open. A successful link is remembered under `%APPDATA%\nord-companion\device.json`.

## Commands

The command-line program is a separate binary:

```powershell
cargo run --bin nord-companion -- status
cargo run --bin nord-companion -- battery
cargo run --bin nord-companion -- monitor
cargo run --bin nord-companion -- eq get
cargo run --bin nord-companion -- eq balanced
cargo run --bin nord-companion -- eq serenade
cargo run --bin nord-companion -- eq bass
cargo run --bin nord-companion -- game get
cargo run --bin nord-companion -- game on
cargo run --bin nord-companion -- game off
```

`monitor` prints battery until Ctrl-C. If the buds stay quiet it asks again every few seconds.

```powershell
cargo run --bin nord-companion -- --transport rfcomm status
cargo run --bin nord-companion -- --address AA:BB:CC:DD:EE:FF status
```

`--transport` is `auto` (RFCOMM, then BLE), `rfcomm`, or `ble`.

`RUST_LOG=debug` prints every frame as hex. `raw` sends one hex payload after the handshake:

```powershell
$env:RUST_LOG = "debug"
cargo run --bin nord-companion -- raw "AA 07 00 00 06 01 01 00 00"
```

## GATT / SDP dump

```powershell
cargo run --bin gatt-dump
cargo run --bin gatt-dump -- --all
```

The dump lists paired RFCOMM `079A` services and nearby BLE devices. `--all` includes devices that are not name or service matches. GATT is read for Nord Buds candidates. Empty advertisements are still shown when they carry service `079A`.

## What the buds accept

Frames start with `0xAA`. Battery is command `0x0106` (the reply is `0x8106`). The payload is pairs of component id and level: 1 left, 2 right, 3 case. Bit 7 of a level means that part is charging.

On a 3R, Sound Master reads and writes came back as Balanced `1`, Bass `2`, Serenade `3`. The app tries query `0x010F` and, if that is silent, `0x0105`, then writes the matching set command and reads the preset back. Game mode is feature id `6`. It is written only after a feature read.

The product-id query (`0x0103`) is sent at connect and times out on the 3R. Battery, EQ, and game mode do not depend on it.

## Layout

```
src/
├── main.rs              command line
├── gui.rs               window
├── discover.rs          RFCOMM, then BLE
├── session.rs           handshake, reply matching, disconnect
├── protocol/            OPOv1 codec, battery, EQ, game mode
└── transport/           RFCOMM (Windows) and BLE
src/bin/
├── gui.rs               window entry
└── gatt_dump.rs         service and characteristic listing
```
