use std::io::{self, Read};
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

pub const OP_CONTINUATION: u8 = 0x0;
pub const OP_TEXT: u8 = 0x1;
pub const OP_BINARY: u8 = 0x2;
pub const OP_CLOSE: u8 = 0x8;
pub const OP_PING: u8 = 0x9;
pub const OP_PONG: u8 = 0xA;

pub const MSG_AUDIO: u8 = 0x01;
pub const MSG_CLOCK_PING: u8 = 0x02;
pub const MSG_CLOCK_PONG: u8 = 0x03;

pub const AUDIO_HEADER_LEN: usize = 18;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsFrame {
    pub fin: bool,
    pub opcode: u8,
    pub payload: Vec<u8>,
}

/// Process-wide monotonic clock anchored once to UNIX epoch milliseconds.
/// Audio emission and clock replies use the same domain even after wall-clock adjustments.
#[inline]
pub fn now_epoch_ms() -> u64 {
    static ORIGIN: OnceLock<(Instant, u64)> = OnceLock::new();
    let (instant, epoch) = ORIGIN.get_or_init(|| (
        Instant::now(),
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
    ));
    epoch.saturating_add(instant.elapsed().as_millis() as u64)
}

/// Pure-Rust SHA-1 (FIPS 180-4) used exclusively for RFC 6455 Sec-WebSocket-Accept.
pub fn sha1(input: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(input.len() + 72);
    padded.extend_from_slice(input);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            let base = i * 4;
            w[i] = u32::from_be_bytes([chunk[base], chunk[base + 1], chunk[base + 2], chunk[base + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

/// Standard RFC 4648 Base64 encoder with `=` padding.
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    if input.is_empty() {
        return String::new();
    }
    let out_len = input.len().div_ceil(3) * 4;
    let mut out = Vec::with_capacity(out_len);

    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3F) as usize]);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize]);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize]);
        } else {
            out.push(b'=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize]);
        } else {
            out.push(b'=');
        }
    }

    // SAFETY: TABLE and '=' are strictly ASCII.
    unsafe { String::from_utf8_unchecked(out) }
}

/// Computes RFC 6455 `Sec-WebSocket-Accept` from the client's `Sec-WebSocket-Key`.
pub fn compute_ws_accept(client_key: &str) -> String {
    let trimmed = client_key.trim();
    let mut combined = Vec::with_capacity(trimmed.len() + WS_GUID.len());
    combined.extend_from_slice(trimmed.as_bytes());
    combined.extend_from_slice(WS_GUID.as_bytes());
    base64_encode(&sha1(&combined))
}

#[inline]
fn ws_header_len(payload_len: usize, masked: bool) -> usize {
    let base = if payload_len <= 125 {
        2
    } else if payload_len <= 65_535 {
        4
    } else {
        10
    };
    base + if masked { 4 } else { 0 }
}

fn write_ws_header(out: &mut Vec<u8>, fin: bool, opcode: u8, payload_len: usize, mask_key: Option<[u8; 4]>) {
    let b0 = (if fin { 0x80 } else { 0x00 }) | (opcode & 0x0F);
    let mask_bit = if mask_key.is_some() { 0x80 } else { 0x00 };
    out.push(b0);

    if payload_len <= 125 {
        out.push(mask_bit | (payload_len as u8));
    } else if payload_len <= 65_535 {
        out.push(mask_bit | 126);
        out.extend_from_slice(&(payload_len as u16).to_be_bytes());
    } else {
        out.push(mask_bit | 127);
        out.extend_from_slice(&(payload_len as u64).to_be_bytes());
    }

    if let Some(key) = mask_key {
        out.extend_from_slice(&key);
    }
}

/// Encodes an unmasked (server-to-client) WebSocket frame.
pub fn encode_ws_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(ws_header_len(payload.len(), false) + payload.len());
    write_ws_header(&mut out, fin, opcode, payload.len(), None);
    out.extend_from_slice(payload);
    out
}

/// Encodes a masked (client-to-server) WebSocket frame.
pub fn encode_ws_frame_masked(fin: bool, opcode: u8, payload: &[u8], mask_key: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity(ws_header_len(payload.len(), true) + payload.len());
    write_ws_header(&mut out, fin, opcode, payload.len(), Some(mask_key));
    let start = out.len();
    out.extend_from_slice(payload);
    for (i, b) in out[start..].iter_mut().enumerate() {
        *b ^= mask_key[i & 3];
    }
    out
}

#[inline]
pub fn encode_ws_text(text: &str) -> Vec<u8> {
    encode_ws_frame(true, OP_TEXT, text.as_bytes())
}

#[inline]
pub fn encode_ws_binary(data: &[u8]) -> Vec<u8> {
    encode_ws_frame(true, OP_BINARY, data)
}

#[inline]
pub fn encode_ws_ping(data: &[u8]) -> Vec<u8> {
    encode_ws_frame(true, OP_PING, &data[..data.len().min(125)])
}

#[inline]
pub fn encode_ws_pong(data: &[u8]) -> Vec<u8> {
    encode_ws_frame(true, OP_PONG, &data[..data.len().min(125)])
}

#[inline]
pub fn encode_ws_close(code: u16, reason: &str) -> Vec<u8> {
    let reason_bytes = reason.as_bytes();
    let max_reason = reason_bytes.len().min(123);
    let mut payload = Vec::with_capacity(2 + max_reason);
    payload.extend_from_slice(&code.to_be_bytes());
    payload.extend_from_slice(&reason_bytes[..max_reason]);
    encode_ws_frame(true, OP_CLOSE, &payload)
}

/// Reads and unmasks (if masked) one WebSocket frame from `reader`.
pub fn read_ws_frame<R: Read>(reader: &mut R, max_payload: usize) -> io::Result<WsFrame> {
    read_ws_frame_inner(reader, max_payload, false)
}

/// Client frames must be masked; the server only supports complete data messages.
pub fn read_client_ws_frame<R: Read>(reader: &mut R, max_payload: usize) -> io::Result<WsFrame> {
    read_ws_frame_inner(reader, max_payload, true)
}

fn read_ws_frame_inner<R: Read>(reader: &mut R, max_payload: usize, client: bool) -> io::Result<WsFrame> {
    let mut hdr = [0u8; 2];
    reader.read_exact(&mut hdr)?;

    let fin = (hdr[0] & 0x80) != 0;
    let rsv = hdr[0] & 0x70;
    if rsv != 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "non-zero RSV bits"));
    }
    let opcode = hdr[0] & 0x0F;
    let masked = (hdr[1] & 0x80) != 0;
    let len7 = hdr[1] & 0x7F;
    if client && (!masked || !fin || !matches!(opcode, OP_BINARY | OP_TEXT | OP_CLOSE | OP_PING | OP_PONG)
        || (opcode >= OP_CLOSE && len7 > 125)) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "unsupported or invalid client frame"));
    }

    let payload_len: usize = match len7 {
        0..=125 => len7 as usize,
        126 => {
            let mut ext = [0u8; 2];
            reader.read_exact(&mut ext)?;
            u16::from_be_bytes(ext) as usize
        }
        _ => {
            let mut ext = [0u8; 8];
            reader.read_exact(&mut ext)?;
            let len64 = u64::from_be_bytes(ext);
            usize::try_from(len64)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "frame length overflow"))?
        }
    };

    if payload_len > max_payload {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "websocket payload exceeds limit",
        ));
    }

    let mask_key = if masked {
        let mut key = [0u8; 4];
        reader.read_exact(&mut key)?;
        Some(key)
    } else {
        None
    };

    let mut payload = vec![0u8; payload_len];
    if payload_len > 0 {
        reader.read_exact(&mut payload)?;
        if let Some(key) = mask_key {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= key[i & 3];
            }
        }
    }

    Ok(WsFrame { fin, opcode, payload })
}

/// Builds a binary audio packet:
/// `[0]=0x01`, `[1..5]=seq u32 LE`, `[5..13]=timestamp_ms u64 LE`,
/// `[13..17]=sample_rate u32 LE`, `[17]=channels u8`, `[18..]=raw PCM16 LE`.
pub fn build_audio_packet(seq: u32, timestamp_ms: u64, sample_rate: u32, channels: u8, pcm: &[u8]) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(AUDIO_HEADER_LEN + pcm.len());
    write_audio_packet_into(&mut pkt, seq, timestamp_ms, sample_rate, channels, pcm);
    pkt
}

#[inline]
fn write_audio_packet_into(
    out: &mut Vec<u8>,
    seq: u32,
    timestamp_ms: u64,
    sample_rate: u32,
    channels: u8,
    pcm: &[u8],
) {
    out.push(MSG_AUDIO);
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&timestamp_ms.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.push(channels);
    out.extend_from_slice(pcm);
}

/// Builds a pre-framed WebSocket binary frame containing the binary audio packet
/// in a single allocation so all connected listeners can share one `Arc<[u8]>`.
pub fn build_audio_ws_frame(seq: u32, timestamp_ms: u64, sample_rate: u32, channels: u8, pcm: &[u8]) -> Vec<u8> {
    let payload_len = AUDIO_HEADER_LEN + pcm.len();
    let mut out = Vec::with_capacity(ws_header_len(payload_len, false) + payload_len);
    write_ws_header(&mut out, true, OP_BINARY, payload_len, None);
    write_audio_packet_into(&mut out, seq, timestamp_ms, sample_rate, channels, pcm);
    out
}

/// Builds a 17-byte clock-sync Pong packet from a `0x02` Ping packet:
/// Input:  `[0]=0x02` + `client_ts (8 bytes)`
/// Output: `[0]=0x03` + `client_ts (8 bytes)` + `server_now_ms (u64 LE, 8 bytes)`
pub fn build_clock_sync_pong(input: &[u8], server_now_ms: u64) -> Option<[u8; 17]> {
    if input.len() < 9 || input[0] != MSG_CLOCK_PING {
        return None;
    }
    let mut out = [0u8; 17];
    out[0] = MSG_CLOCK_PONG;
    out[1..9].copy_from_slice(&input[1..9]);
    out[9..17].copy_from_slice(&server_now_ms.to_le_bytes());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn sha1_known_vectors() {
        assert_eq!(
            sha1(b""),
            [
                0xda, 0x39, 0xa3, 0xee, 0x5e, 0x6b, 0x4b, 0x0d, 0x32, 0x55, 0xbf, 0xef, 0x95, 0x60, 0x18, 0x90, 0xaf,
                0xd8, 0x07, 0x09
            ]
        );
        assert_eq!(
            sha1(b"abc"),
            [
                0xa9, 0x99, 0x3e, 0x36, 0x47, 0x06, 0x81, 0x6a, 0xba, 0x3e, 0x25, 0x71, 0x78, 0x50, 0xc2, 0x6c, 0x9c,
                0xd0, 0xd8, 0x9d
            ]
        );
    }

    #[test]
    fn rfc6455_accept_vector() {
        // RFC 6455 Section 1.3 / 4.2.2 canonical test vector
        assert_eq!(
            compute_ws_accept("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn ws_frame_roundtrip_all_lengths_and_masking() {
        // 7-bit unmasked text
        let f7 = encode_ws_text("hello");
        let parsed = read_ws_frame(&mut Cursor::new(&f7), 1024).unwrap();
        assert!(parsed.fin);
        assert_eq!(parsed.opcode, OP_TEXT);
        assert_eq!(parsed.payload, b"hello");

        // 16-bit masked binary
        let payload16 = vec![0xABu8; 300];
        let mask = [0x12, 0x34, 0x56, 0x78];
        let f16 = encode_ws_frame_masked(true, OP_BINARY, &payload16, mask);
        assert_eq!(f16[1] & 0x7F, 126);
        let parsed16 = read_ws_frame(&mut Cursor::new(&f16), 1024).unwrap();
        assert_eq!(parsed16.opcode, OP_BINARY);
        assert_eq!(parsed16.payload, payload16);

        // 64-bit unmasked binary
        let payload64 = vec![0x55u8; 70_000];
        let f64 = encode_ws_binary(&payload64);
        assert_eq!(f64[1] & 0x7F, 127);
        let parsed64 = read_ws_frame(&mut Cursor::new(&f64), 100_000).unwrap();
        assert_eq!(parsed64.payload, payload64);

        // Ping / Pong / Close
        let ping = encode_ws_ping(b"ping");
        assert_eq!(read_ws_frame(&mut Cursor::new(&ping), 128).unwrap().opcode, OP_PING);
        let pong = encode_ws_pong(b"pong");
        assert_eq!(read_ws_frame(&mut Cursor::new(&pong), 128).unwrap().opcode, OP_PONG);
        let close = encode_ws_close(1000, "bye");
        let c = read_ws_frame(&mut Cursor::new(&close), 128).unwrap();
        assert_eq!(c.opcode, OP_CLOSE);
        assert_eq!(&c.payload[..2], &1000u16.to_be_bytes());
        assert_eq!(&c.payload[2..], b"bye");
    }

    #[test]
    fn client_control_frames_are_strict_and_payload_bounded() {
        let mask = [1,2,3,4];
        for bad in [
            encode_ws_binary(&[0x02;9]),
            encode_ws_frame_masked(false, OP_PING, b"ping", mask),
            encode_ws_frame_masked(true, OP_PING, &[0;126], mask),
            encode_ws_frame_masked(true, 0xB, b"bad", mask),
            encode_ws_frame_masked(true, OP_BINARY, &[0;257], mask),
        ] {
            assert!(read_client_ws_frame(&mut Cursor::new(bad), 256).is_err());
        }
        let valid = encode_ws_frame_masked(true, OP_PING, b"ping", mask);
        assert_eq!(read_client_ws_frame(&mut Cursor::new(valid), 256).unwrap().payload, b"ping");
    }

    #[test]
    fn audio_packet_and_ws_frame_match() {
        let pcm = [1u8, 2, 3, 4, 5, 6];
        let pkt = build_audio_packet(42, 1_700_000_000_123, 48_000, 2, &pcm);
        assert_eq!(pkt.len(), 24);
        assert_eq!(pkt[0], 0x01);
        assert_eq!(u32::from_le_bytes(pkt[1..5].try_into().unwrap()), 42);
        assert_eq!(u64::from_le_bytes(pkt[5..13].try_into().unwrap()), 1_700_000_000_123);
        assert_eq!(u32::from_le_bytes(pkt[13..17].try_into().unwrap()), 48_000);
        assert_eq!(pkt[17], 2);
        assert_eq!(&pkt[18..], &pcm);

        let frame = build_audio_ws_frame(42, 1_700_000_000_123, 48_000, 2, &pcm);
        let parsed = read_ws_frame(&mut Cursor::new(&frame), 1024).unwrap();
        assert_eq!(parsed.opcode, OP_BINARY);
        assert_eq!(parsed.payload, pkt);
    }

    #[test]
    fn clock_sync_pong_layout() {
        let client_ts = 123_456_789u64.to_le_bytes();
        let mut ping = [0u8; 9];
        ping[0] = MSG_CLOCK_PING;
        ping[1..9].copy_from_slice(&client_ts);

        let pong = build_clock_sync_pong(&ping, 987_654_321).unwrap();
        assert_eq!(pong[0], MSG_CLOCK_PONG);
        assert_eq!(&pong[1..9], &client_ts);
        assert_eq!(u64::from_le_bytes(pong[9..17].try_into().unwrap()), 987_654_321);

        assert!(build_clock_sync_pong(&[0x01; 9], 10).is_none());
        assert!(build_clock_sync_pong(&[0x02; 8], 10).is_none());
    }
}
