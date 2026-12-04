# ente-frame

The behaviour of the Ente e-ink photo frame. The frame pairs with an album as an
Ente Cast receiver, keeps a local copy of the album's file list, shows two photos
a day and renders them for Spectra 6 colour e-paper. The crate has no hardware
dependencies: the firmware in [`apps/frame-firmware`](../../apps/frame-firmware)
supplies the display, network, storage and clock, and the `frame_sim` example
runs the same code on a computer.

## Layout

- `controller`: the frame's state machine. `Controller::step` handles one wake-up
  (start, deadline or button press) and returns the next deadline. The `Display`,
  `Network`, `Storage`, `Clock` and `Report` traits are the platform.
- `cast`: the Cast API client. It registers for a pairing code, polls for the
  pairing, reads the album name, syncs the album diff, and downloads thumbnails
  and originals.
- `album`: the album's file list, the picker (photos from this day in earlier
  years first, then a preference for the panel's orientation, each photo once
  per cycle) and the daily schedule.
- `photo`: fetches a photo, preferring the original when it adds detail over the
  thumbnail, then decodes and renders it.
- `image`: the JPEG decoder (baseline JPEG, decoded straight to the panel size),
  HEIC decoding behind the `heic` feature, and the render pipeline: Mitchell
  resampling in linear light, tone and gamut mapping baked into a colour table,
  and Stucki error diffusion to the nearest ink in Oklab.
- `display`: panel profiles, frame buffers, and the pairing and status screens.
- `record`: progress records on raw flash that survive an interrupted write.

## Verifying originals

The frame has too little memory to hold a 4 MiB encrypted chunk, so JPEG
originals are decoded while they are decrypted, before each chunk's MAC is
checked. `ente_core::crypto::stream::with_unverified_plaintext` returns the
decoded image only after every MAC and the final tag check out, so nothing
unverified reaches the panel. The JPEG decoder still parses unverified bytes;
its tests feed it truncated and mutated files to check that it fails cleanly.
HEIC originals are read whole and verified before they are decoded.

## Simulator

```sh
cargo run -p ente-frame --features heic --example frame_sim -- <command>
```

- `pair`: register and wait for Cast album, then Pair using code, in Ente Photos.
- `sync`: sync the paired album and print what it holds.
- `render --out DIR [--count N]`: render the photos the frame would pick.
- `run --out DIR [--speed N]`: run the controller, with simulated buttons and
  Wi-Fi on standard input.
- `decode --file JPEG --out DIR`: decode and render a local JPEG.
- `pairing-screen --out DIR`, `status-screens --out DIR`: draw the text screens.
- `unpair`: forget the saved pairing.

`--panel 13in3|7in3` and `--rotation 0|90|270` pick the panel. The pairing and
library are kept in `~/.config/ente/frame/sim-state.json`, or in
`ENTE_FRAME_SIM_STATE`. `ENTE_ENDPOINT` selects the server.

## Tests

```sh
cargo test -p ente-frame --features heic
```

`tests/controller.rs` drives the controller against an in-process museum,
`tests/client.rs` checks the Cast client against a mock server, and
`tests/memory.rs` checks peak memory while decoding and rendering against the
device's budget.
