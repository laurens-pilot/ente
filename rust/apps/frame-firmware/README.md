# Ente frame firmware

Firmware for the Ente e-ink photo frame on Seeed Studio XIAO ePaper boards, which
pair an ESP32-S3 (XIAO ESP32-S3 Plus) with a Spectra 6 colour panel:

| Feature     | Board            | Panel                        |
| ----------- | ---------------- | ---------------------------- |
| `ee02`      | XIAO ePaper EE02 | 13.3" Spectra 6, 1200 × 1600 |
| `ee04-7in3` | XIAO ePaper EE04 | 7.3" Spectra 6, 800 × 480    |

The frame's behaviour lives in [`crates/frame`](../../crates/frame). This app is the
hardware side: the panel driver, the buttons, Wi-Fi, HTTPS and flash storage. It is
its own Cargo workspace because it builds for the Xtensa target with the `esp`
toolchain.

## Toolchain

```sh
cargo install espup ldproxy espflash
espup install
```

Run `source ~/export-esp.sh` in each shell that builds the firmware. The first
build downloads and builds ESP-IDF (the version is pinned in
`.cargo/config.toml`), which takes a while.

## Build and flash

Until the frame has its own Wi-Fi setup, the network is baked in at build time:

```sh
FRAME_WIFI_SSID="Office" FRAME_WIFI_PASSWORD="…" cargo build --release --features ee02
```

Set `FRAME_ROTATION=90` or `FRAME_ROTATION=270` to hang the frame the other way
round.

Flash it with the bootloader and partition table that ESP-IDF built:

```sh
espflash flash --chip esp32s3 --flash-size 16mb --partition-table partitions.csv \
  --bootloader target/xtensa-esp32s3-espidf/release/bootloader.bin \
  target/xtensa-esp32s3-espidf/release/ente-frame-firmware --monitor
```

## Using the frame

- On first start the frame shows a pairing code. In Ente Photos, open an album,
  choose Cast album, then Pair using code, and enter it.
- The photo changes at 02:00 and 14:00 India time. Each frame waits a further 0 to
  59 minutes, derived from its MAC address, so frames don't all reach Ente at
  once.
- A short press on any button shows the next photo. Holding a button for five
  seconds unpairs the frame.
- Holding a button while the frame starts shows a test pattern of every ink.

## Storage

The pairing is kept in NVS. Progress (the album's file list, the picker and what
the panel shows) is kept in the `cache` partition from `partitions.csv`, as two
alternating CRC-checked records, so an interrupted write keeps the previous one.
