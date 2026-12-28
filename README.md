# TrainSync

**Offline, ultra-low-load multi-device movie audio sharing for Android — powered by a pure-Rust broadcast engine.**

![Rust](https://img.shields.io/badge/Core-Pure_Rust_(0_crates)-orange?style=flat-square)
![Android](https://img.shields.io/badge/Android-10%2B_(API_29%E2%80%9334)-3DDC84?style=flat-square)
![APK Size](https://img.shields.io/badge/APK_Size-~530_KB-blue?style=flat-square)
![Offline](https://img.shields.io/badge/Network-100%25_Offline_Hotspot-22D3EE?style=flat-square)
![License](https://img.shields.io/badge/License-MIT-lightgrey?style=flat-square)

---

## The Problem

You are on a train with 4 friends wanting to watch a movie together, with **2 pairs of Bluetooth earbuds** (or up to 4 pairs). Standard unrooted Android only routes classic Bluetooth A2DP media audio to **one active Bluetooth sink** at a time — and Bluetooth LE Audio Broadcast (`BluetoothLeBroadcast`) is a privileged `@SystemApi` requiring Auracast hardware on both phone and earbuds.

## How TrainSync Solves It

TrainSync turns your host phone into an **offline local audio broadcast hub** over your phone's Wi-Fi Hotspot (mobile data stays **off**):

- **Zero app install for friends:** Share the in-app **link or QR code** (`http://<hotspot-ip>:8765/?t=<token>`). Friends open it in Chrome or Safari and pair their own earbuds to their phones.
- **2 pairs of earbuds, 4 listeners:** Pair 1 set of buds to the host phone (2 people, 1 bud each) and 1 set of buds to a friend's phone (2 people, 1 bud each) — or scale up to **8 concurrent phones**.
- **Tiny & battery-friendly:** Built with **zero external Rust crates** and **zero AndroidX/Gradle bloat**, compiling down to a **~530 KB signed arm64 APK**.

---

## Architecture

```mermaid
flowchart LR
    Movie["Movie App / Local File / Test Tone"] --> Capture["AudioShareService (48 kHz Stereo PCM16)"]
    Capture -->|JNI Zero-Alloc Push| Hub["Rust BroadcastHub (Arc<[u8]> Fan-Out, <= 8 Clients)"]
    Hub -->|HTTP + QR + WS over Hotspot| F1["Friend Phone 1 (Browser WebAudio)"]
    Hub -->|HTTP + QR + WS over Hotspot| F2["Friend Phone 2..8 (Browser WebAudio)"]
    Capture -->|Local AudioTrack| B1["Host Earbuds A"]
    F1 --> B2["Friend Earbuds B"]
    F2 --> B3["Friend Earbuds C..N"]
```

### Key Engineering Highlights

- **Pure-Rust `std` Core (`rust/src/`):**
  - Custom RFC 6455 WebSocket + HTTP/1.1 server (`server.rs`) with `TCP_NODELAY`, `0x02`/`0x03` sub-ms clock-sync ping/pong, idle heartbeat cleanup, and `/check` token validation.
  - Non-blocking `BroadcastHub` (`hub.rs`) using shared `Arc<[u8]>` frames and bounded `24`-frame per-client queues so one lagging phone never stalls the host or other listeners.
  - Pure-Rust ISO/IEC 18004 QR encoder (`qr.rs`, Byte mode Versions 1–6) and verified 233-slot C-ABI JNI bindings (`jni_sys.rs`).
- **Offline Zero-Dependency Web Receiver (`web/index.html`):**
  - Embedded directly inside the Rust binary (`include_str!`).
  - **Clock-anchored playout:** Uses `hostTsMs - clockOffsetMs` plus an EMA drift tracker (`±15 ms` band) to recover cleanly from Wi-Fi interference spikes and eliminate quartz crystal clock drift over long movies.
  - Live **Lip-Sync Offset (`-400 ms` to `+400 ms`)**, **Volume Boost (`0%–150%` with limiter)**, and **Jitter Buffer presets (`Hotspot 60ms` / `Balanced 110ms` / `Train Safe 180ms`)**.
- **Android Host App (`android/`):**
  - Supports **Movie / App Audio Capture** (`AudioPlaybackCapture` via `MediaProjection`), **Local Video / Audio File** decoding (`MediaExtractor` + `MediaCodec` with `60 ms` host-sync pre-padding), and a **440 Hz Test Tone**.
  - Automatic Hotspot/Wi-Fi IPv4 interface detection (`ap*`, `swlan*`, `wlan*`) with Share Sheet, Copy Link, and crisp QR code rendering.

---

## Virtual Train World Simulation

The automated model connects to the real local Rust server, but **simulates** the listener scheduling and assumed Bluetooth delay (185 ms and 205 ms). It injects 150–160 ms stalls, jitter and 500 ppm clock drift. It is not a measured real phone/hotspot/Bluetooth latency test.

The short model is seeded and fails on insufficient packet reception, excessive simulated playback drops, invalid measurements, or failure to recover after a stall. A second test, `scripts/sim_long_duration.mjs`, runs the actual browser scheduler over 30 virtual minutes per listener with ±500 ppm clock drift, repeated 350 ms stalls, and 6→50→15 ms RTT roaming; it gates playback retention, timing error, scheduled source count and future-timestamp rejection. Rust integration tests also exercise eight simultaneous real TCP/WebSocket connections (300 10ms stereo PCM frames per listener), rejection of a ninth listener and reconnection after a disconnect.

For physical release acceptance, verify two actual phones with different earbuds, screen lock, host capture permission revocation, rapid source switches, hotspot disconnect/rejoin, and a 30-minute ride. Record battery use and audio sync; do not infer these numbers from the scheduler model. Uncompressed PCM uses about 1.54 Mbps per listener (12.3 Mbps for eight, plus protocol overhead).
---

## Quick Start (Users)

1. Download and install [`TrainSync-arm64.apk`](https://github.com/KISHAN000053/trainsync/releases/latest) on the **host phone** (Android 10+ / arm64).
2. Enable a **private, password-protected Mobile Hotspot** on the host phone (mobile data can stay **off**) and connect trusted friends' phones. The local HTTP/WebSocket stream is not encrypted; do not port-forward it or use public Wi-Fi. Treat invite URLs as private.
3. Open **TrainSync** -> share the **Hotspot Link** or **QR Code** -> friends tap **Tap to Join Audio** in their browser.
4. Tap **Test Tone (440 Hz)** to verify sync, then tap **Share Movie / App Audio** and start your movie. Android capture only receives audio from apps that allow it; protected content may not be capturable. The separate **Share Local Video / Audio File** option decodes the audio track, not the video picture.
5. Adjust **Lip-Sync Offset** on a friend's browser if needed to match their Bluetooth earbud delay.

---

## Build & Verify From Source

### Requirements
- Rust toolchain with `aarch64-linux-android` target + NDK r28 or newer ARM64 Android API 29 linker
- OpenJDK 17+ (`javac`, `keytool`), Android Build Tools 35+ (`aapt2`, `d8`, `zipalign`, `apksigner`), `zip`, `readelf`
- Android SDK `android.jar` (API 34), either at `.sdk/android.jar` or provided by `ANDROID_JAR`
- Node.js 24 for the simulation

### Commands

```bash
# Run Rust unit & integration tests (incl. QR roundtrip & 8-client broadcast)
cargo test --locked --manifest-path rust/Cargo.toml

# Set the linker to your NDK's aarch64-linux-android29-clang.
# Build TEST-key signed & 16KB-aligned arm64 APK -> dist/TrainSync-arm64.apk
bash scripts/build_apk.sh

# Run the 2-phone / 2-earbud virtual train simulation
node scripts/sim_train_world.mjs
# 30-minute virtual-time test of the actual listener scheduler
node scripts/sim_long_duration.mjs
```

CI APKs use the separate package ID `com.trainsync.app.test`, the launcher label **TrainSync Test** and a disposable test signing key. Install alongside the original instead of uninstalling it; stop the original TrainSync sharing server before starting the test host because both use port 8765. Official releases require the owner’s original protected signing key. The workflow verifies ELF load alignment, APK ZIP alignment and signature before uploading a test artifact.

---

## Project Structure

```text
train-sync/
├── rust/                  # Pure-Rust HTTP/WS audio hub, QR encoder, JNI bridge
│   ├── src/
│   └── examples/sim_host.rs
├── web/index.html         # Offline HTML5 Web Audio synced listener UI
├── android/               # Pure-Android Java host app & resources (no Gradle/AndroidX)
└── scripts/
    ├── build_apk.sh       # End-to-end Rust + aapt2 + javac + d8 + zipalign + apksigner
    └── sim_train_world.mjs
```

## License

[MIT](LICENSE)

### Sync confidence and connection status

“Live Synced” means the listener has a recent clock-pong and has successfully scheduled recent PCM. It is not a measurement of acoustic alignment. An idle but reachable host shows “waiting for audio”; an unresponsive connection retries automatically. Clock estimates assume approximately symmetric network delays; different Bluetooth codecs, route buffering, and host capture delays can still cause audible skew. Calibrate each actual output route using the generated tone and lip-sync control. The host audio capture path cannot delay the source app. Browser wake lock is optional on secure contexts, so keep the listener visible if using a plain HTTP hotspot.

`node scripts/sim_listener_liveness.mjs` checks deterministic connection/clock/audio lifecycle without hardware. `node scripts/sim_long_duration.mjs` additionally reports an asymmetric path without treating that result as physical timing. Real Android/iOS output routes, hotspot client limits and audio capture restrictions must be checked on actual devices.
