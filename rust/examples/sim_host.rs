use std::io::{self, BufRead, Write};
use std::thread;
use std::time::{Duration, Instant};

use trainsync::proto;
use trainsync::server::ServerHandle;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let token = args.get(1).cloned().unwrap_or_else(|| "SIM123".to_string());
    let frames: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(600);
    let wait_for_clients: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
    // Optional port permits deterministic host interruption/restart acceptance tests.
    let requested_port: u16 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);

    let srv = ServerHandle::start(requested_port, token.clone(), 48_000, 2).expect("failed to start sim server");
    println!("SIM_READY port={} token={}", srv.port(), token);
    let _ = io::stdout().flush();

    // Wait up to 10s for simulated friend phone(s) to join before starting movie audio.
    let deadline = Instant::now() + Duration::from_secs(10);
    while srv.hub().connected_count() < wait_for_clients && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    println!("SIM_CLIENTS_JOINED count={}", srv.hub().connected_count());
    let _ = io::stdout().flush();

    // Generate 10ms stereo 48kHz PCM16 frames (1920 bytes each) with an impulse marker every 100 frames (1s).
    let start = Instant::now();
    let mut pcm = vec![0u8; 1920];
    for idx in 0..frames {
        // Put a recognizable deterministic marker in sample 0 on beat frames (every 1000ms)
        let sample_val: i16 = if idx % 100 == 0 { 16000 } else { ((idx % 48) as i16) * 200 };
        for s in 0..480 {
            let off = s * 4;
            let bytes = sample_val.to_le_bytes();
            pcm[off] = bytes[0];
            pcm[off + 1] = bytes[1];
            pcm[off + 2] = bytes[0];
            pcm[off + 3] = bytes[1];
        }

        let host_ts_ms = proto::now_epoch_ms();
        srv.hub().push_audio_frame(&pcm, host_ts_ms);
        if idx % 100 == 0 {
            println!("SIM_TX seq={} host_ts_ms={}", idx + 1, host_ts_ms);
            let _ = io::stdout().flush();
        }

        let target = start + Duration::from_millis(((idx + 1) * 10) as u64);
        let now = Instant::now();
        if target > now {
            thread::sleep(target - now);
        }
    }

    println!("SIM_TX_DONE total_frames={}", frames);
    let _ = io::stdout().flush();

    // Wait briefly for stdin EOF or trailing pongs before shutting down
    let mut line = String::new();
    let _ = io::stdin().lock().read_line(&mut line);
    srv.stop();
}
