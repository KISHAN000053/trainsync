# TrainSync quick-start demo
[Watch the 29-second demo](./TrainSync-demo.mp4).

The video is a Brag Slim workflow adaptation from [latent-spaces/brag](https://github.com/latent-spaces/brag). It uses verified screenshots of the real embedded web app served by TrainSync's Rust simulation host, with two separate Chromium browser contexts consuming synthetic 48 kHz stereo PCM. No Android APK footage was available in this isolated environment, so host steps are explicitly documented instructions. No physical earbuds, live movie audio or hotspot latency were tested.

**Source captured:** `71a68d7a5a9b6371a0d9def977c59707e8286bec` (fix/listener-liveness; hosted CI green). The capture report records the actual source SHA, browser version, both receiver status/hints, clock estimate, frame counts, independent controls and idle-state transition after the finite synthetic stream stops. **Live Synced is a software liveness state, not measured acoustic synchronization.** No audio was captured in the video.

## Reproduce the receiver capture
Use the captured source revision or a descendant containing the same receiver code and these demo scripts. Run from the repository root on Linux with Rust, Python (Playwright/Pillow/NumPy), Chromium, FFmpeg, and DejaVu Sans fonts available. Configure `CHROMIUM_BIN` to your local browser binary (or install Playwright's matching browser). The test used Chromium 158 via the published scratch-only @sparticuz/chromium package; it is not a TrainSync dependency. Override `FONT_REGULAR` and `FONT_BOLD` if DejaVu fonts are installed elsewhere.

```sh
cargo build --locked --manifest-path rust/Cargo.toml --example sim_host
CHROMIUM_BIN=/path/to/chromium python docs/demo/work/capture.py
python docs/demo/work/render.py
```

The capture uses a disposable random synthetic token on loopback and terminates its own example-host process. The script asserts fresh clock plus scheduled PCM, matching viewport width, independent tuning, the subsequent reachable idle state, and no browser errors. It writes updated screenshots and `capture-verification.json`. The renderer writes `docs/demo/TrainSync-demo.mp4` and `brag.jpg`. The published demo is silent deliberately; no protected movie or music audio was captured. Frame/drop counters are genuine loopback observations and vary between runs.

Read the [project quick start](../../README.md) for Android installation and joining instructions. Use a private password-protected hotspot, share links only with trusted receivers, and calibrate actual Bluetooth output routes with the generated test tone.
