# nord-companion

Windows command-line companion for the OnePlus Nord Buds 3R.

The buds have no ANC toggle. Call noise reduction stays in the earbuds. This tool reads battery level, switches the Sound Master EQ (Balanced, Serenade, Bass), and turns game mode on or off.

Control uses the HeyMelody OPOv1 protocol on Bluetooth service `079A`. The app opens the classic Bluetooth RFCOMM channel from the paired device's SDP record, and falls back to BLE if that channel is not there. Audio keeps using the normal Bluetooth connection.

Only one control link can be open. Close HeyMelody before connecting.

## Prerequisites

- Windows 10 or 11
- Rust: https://rustup.rs
- Nord Buds 3R paired in Windows Settings → Bluetooth, out of the case, and in range

## Commands

```powershell
cargo run -- status
cargo run -- battery
cargo run -- monitor
cargo run -- eq get
cargo run -- eq balanced
cargo run -- eq serenade
cargo run -- eq bass
cargo run -- game get
cargo run -- game on
cargo run -- game off
```

`monitor` prints battery updates until Ctrl-C. If the buds stay quiet it asks again every few seconds.

Connection flags:

```powershell
cargo run -- --transport ble battery
cargo run -- --address AA:BB:CC:DD:EE:FF status
```

`--transport` is `auto` (RFCOMM, then BLE), `rfcomm`, or `ble`. A successful connection is remembered under `%APPDATA%\nord-companion\device.json`.

`RUST_LOG=debug` prints every frame as hex. `raw` sends one hex payload after the handshake:

```powershell
$env:RUST_LOG = "debug"
cargo run -- raw "AA 07 00 00 06 01 01 00 00"
```

## GATT / SDP dump

```powershell
cargo run --bin gatt-dump
cargo run --bin gatt-dump -- --all
```

The dump lists paired RFCOMM `079A` services and BLE characteristics. `--all` includes nearby devices that are not name or service matches. Empty advertisements are still shown when they carry service `079A`.

## What the buds accept

Frames start with `0xAA`. Battery is command `0x0106` (the reply is `0x8106`) and the payload is pairs of component id and level: 1 left, 2 right, 3 case. Bit 7 of a level means that part is charging.

EQ preset ids start as Balanced `1`, Bass `2`, Serenade `3`, from public Nord Buds 3 Pro captures. The app queries `0x010F` and, if that is silent, `0x0105`, then writes the matching set command and reads the preset back. If a set does not match, the command says so. Game mode is feature id `6` and is written only after a feature read.

Those EQ ids are the part most likely to need a one-line correction after the first run on a 3R.

## Check on hardware

1. `status` shows left, right, and case battery.
2. `eq bass` then `eq get` report the same preset.
3. `game on` then `game get` agree.
4. Ctrl-C during `monitor` disconnects instead of leaving the process hung.

## Layout

```
src/
├── main.rs              CLI
├── discover.rs          RFCOMM, then BLE
├── session.rs           handshake, reply matching, disconnect
├── protocol/            OPOv1 codec, battery, EQ, game mode
└── transport/           RFCOMM (Windows) and BLE
src/bin/gatt_dump.rs     service and characteristic listing
```
