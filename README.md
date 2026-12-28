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

Verified against the live Rust WebSocket server using [`scripts/sim_train_world.mjs`](scripts/sim_train_world.mjs) modeling **2 phones**, **2 pairs of Bluetooth earbuds** (`185 ms` vs `205 ms` A2DP latency), Wi-Fi hotspot jitter, **`150–160 ms` coach interference stalls**, and **`+500 ppm` audio crystal drift**:

| Metric | Baseline | Clock-Anchored (Current) |
|---|---|---|
| Default Ear Skew vs Host Buds | `+128.9 ms` | `+87.4 ms` (`+47.6 ms` with `-50 ms` trim) |
| Peak Skew During `150 ms` Wi-Fi Stall | `+265.2 ms` | `+114.1 ms` (`+65.8 ms` with `-50 ms` trim) |
| Post-Spike Recovery Drift | `+13.0 ms` (ratchets up) | **`-0.7 ms`** (`-4.0 ms` on `160 ms` spike) |

---

## Quick Start (Users)

1. Download and install [`TrainSync-arm64.apk`](https://github.com/KISHAN000053/trainsync/releases/latest) on the **host phone** (Android 10+ / arm64).
2. Enable **Mobile Hotspot** on the host phone (mobile data can stay **off**) and connect friends' phones.
3. Open **TrainSync** -> share the **Hotspot Link** or **QR Code** -> friends tap **Tap to Join Audio** in their browser.
4. Tap **Test Tone (440 Hz)** to verify sync, then tap **Share Movie / App Audio** (or **Share Local Video / Audio File**) and start your movie.
5. Adjust **Lip-Sync Offset** on a friend's browser if needed to match their Bluetooth earbud delay.

---

## Build & Verify From Source

### Requirements
- Rust toolchain with `aarch64-linux-android` target + `aarch64-linux-android-clang` linker
- OpenJDK 17+ (`javac`, `keytool`), `aapt2`, `d8`, `apksigner`, `zip`, `python3`
- Android SDK `android.jar` (API 34) placed at `.sdk/android.jar`

### Commands

```bash
# Run all 16 Rust unit & integration tests (incl. QR roundtrip & 4-client WS broadcast)
cargo test --manifest-path rust/Cargo.toml

# Build signed & 16KB-aligned arm64 APK -> dist/TrainSync-arm64.apk
./scripts/build_apk.sh

# Run the 2-phone / 2-earbud virtual train simulation
node scripts/sim_train_world.mjs
```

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
