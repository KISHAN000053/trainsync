# TrainSync quick-start demo
[Watch the 25-second demo](./TrainSync-demo.mp4).

The video is a Brag Slim workflow adaptation from [latent-spaces/brag](https://github.com/latent-spaces/brag). It uses verified screenshots of the real embedded web app served by TrainSync's Rust simulation host, with two separate Chromium browser contexts consuming synthetic 48 kHz stereo PCM. No Android APK footage was available in this isolated environment, so host steps are explicitly documented instructions. No physical earbuds, live movie audio or hotspot latency were tested.

**Source captured:** `3da43d45fe3e1d2e9c74c540464f9971cb6e608d` (fix/realtime-resilience). The full capture report records both receivers, clock calibration, frame counts and each independent control. The backdrop and transition design are editorial; all receiver UI images came from the running source.

## Reproduce the receiver capture
Run from the repository root on Linux with Rust, Python (Playwright/Pillow/NumPy), Chromium and FFmpeg available. Configure `CHROMIUM_BIN` to your local browser binary (or install Playwright's matching browser). The original run used Chromium 158 via the published scratch-only @sparticuz/chromium package; it is not a TrainSync dependency.

```sh
cargo build --manifest-path rust/Cargo.toml --example sim_host
CHROMIUM_BIN=/path/to/chromium python docs/demo/work/capture.py
python docs/demo/work/render.py
```

The capture uses a temporary synthetic token on a local loopback URL and terminates its own example-host process. Open the resulting `docs/demo/brag.mp4`. The published demo is silent deliberately; no protected movie or music audio was captured. The receiver's displayed drop counters are genuine loopback test observations, not a claim about real hotspot conditions.

Read the [project quick start](../../README.md) for actual Android installation and joining instructions.
