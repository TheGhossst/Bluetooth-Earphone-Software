# nord-companion

Custom Windows companion app for OnePlus Nord Buds 3R — written in Rust.

## Features
- Battery level (left, right, case)
- ANC mode toggle (off / anc / transparency)
- EQ presets (flat / bass / treble / vocal)

## Prerequisites

- Windows 10 or 11 (Bluetooth LE support required)
- Rust toolchain: https://rustup.rs
- OnePlus Nord Buds 3R paired in Windows Settings → Bluetooth

## Quick start

```powershell
# Step 1: discover GATT UUIDs (run once, earbuds must be in range)
cargo run --bin gatt-dump

# Step 2: update src/protocol.rs with the UUIDs from the dump output

# Step 3: run features
cargo run -- battery
cargo run -- anc anc
cargo run -- eq bass
cargo run -- monitor
```

## Protocol reverse-engineering

OnePlus earbuds use a proprietary protocol (HeyMelody) over BLE.
The byte sequences in `src/protocol.rs → cmds` are **placeholders**.

To get the real bytes:

### Method A — nRF Connect (recommended)
1. Install **nRF Connect for Mobile** on Android.
2. Connect to the buds. You'll see the GATT services.
3. Install the **HeyMelody** app. While it's running, switch back to nRF Connect.
4. Observe the Write and Notify characteristic values as you change ANC/EQ in HeyMelody.
5. Copy those hex bytes into `src/protocol.rs`.

### Method B — APK decompilation
1. Pull `com.nearme.heymelody` APK from your phone.
2. Decompile with `jadx`: https://github.com/skylot/jadx
3. Search for `0xAB` or the service UUID — the command constants are usually in a class like `BluetoothCommand` or `ProtocolHelper`.

### Method C — Windows Bluetooth ETW trace
1. Run `logman start bthtrace -p {8a1f9517-3a8c-4a9e-a018-4f17a200f277} 0xffffffffffffffff 0xff -ets`
2. Use the HeyMelody PC app (if available) or an Android emulator while earbuds are paired.
3. Stop with `logman stop bthtrace -ets` and analyse with **Windows Performance Analyzer**.

## Project layout

```
src/
├── main.rs          # CLI entry point
├── ble.rs           # BLE scan + connect (btleplug / WinRT)
├── protocol.rs      # GATT UUIDs, raw command bytes, packet parser
└── features/
    ├── battery.rs   # Read battery levels
    ├── anc.rs       # Set ANC mode
    └── eq.rs        # Apply EQ preset or custom bands
src/bin/
└── gatt_dump.rs     # Run first to discover characteristic UUIDs
```

## Next steps (optional)
- Add a system-tray icon using `tray-icon` crate
- Add a settings GUI using `egui` crate
- Auto-reconnect on disconnect
- Windows startup via Task Scheduler or registry
