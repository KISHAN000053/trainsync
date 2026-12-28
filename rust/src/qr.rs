//! Pure-Rust QR Code generator (Byte mode, Versions 1..=6, ECC-M / ECC-L).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EccLevel {
    L,
    M,
}

impl EccLevel {
    #[inline]
    fn format_bits(self) -> u16 {
        match self {
            EccLevel::L => 0b01,
            EccLevel::M => 0b00,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct VersionSpec {
    version: u8,
    ecc: EccLevel,
    total_codewords: usize,
    data_codewords: usize,
    ec_per_block: usize,
    num_blocks: usize,
}

const SPECS_M: [VersionSpec; 6] = [
    VersionSpec { version: 1, ecc: EccLevel::M, total_codewords: 26,  data_codewords: 16,  ec_per_block: 10, num_blocks: 1 },
    VersionSpec { version: 2, ecc: EccLevel::M, total_codewords: 44,  data_codewords: 28,  ec_per_block: 16, num_blocks: 1 },
    VersionSpec { version: 3, ecc: EccLevel::M, total_codewords: 70,  data_codewords: 44,  ec_per_block: 26, num_blocks: 1 },
    VersionSpec { version: 4, ecc: EccLevel::M, total_codewords: 100, data_codewords: 64,  ec_per_block: 18, num_blocks: 2 },
    VersionSpec { version: 5, ecc: EccLevel::M, total_codewords: 134, data_codewords: 86,  ec_per_block: 24, num_blocks: 2 },
    VersionSpec { version: 6, ecc: EccLevel::M, total_codewords: 172, data_codewords: 108, ec_per_block: 16, num_blocks: 4 },
];

const SPECS_L: [VersionSpec; 6] = [
    VersionSpec { version: 1, ecc: EccLevel::L, total_codewords: 26,  data_codewords: 19,  ec_per_block: 7,  num_blocks: 1 },
    VersionSpec { version: 2, ecc: EccLevel::L, total_codewords: 44,  data_codewords: 34,  ec_per_block: 10, num_blocks: 1 },
    VersionSpec { version: 3, ecc: EccLevel::L, total_codewords: 70,  data_codewords: 55,  ec_per_block: 15, num_blocks: 1 },
    VersionSpec { version: 4, ecc: EccLevel::L, total_codewords: 100, data_codewords: 80,  ec_per_block: 20, num_blocks: 1 },
    VersionSpec { version: 5, ecc: EccLevel::L, total_codewords: 134, data_codewords: 108, ec_per_block: 26, num_blocks: 1 },
    VersionSpec { version: 6, ecc: EccLevel::L, total_codewords: 172, data_codewords: 136, ec_per_block: 18, num_blocks: 2 },
];

struct Gf256 {
    exp: [u8; 512],
    log: [u8; 256],
}

impl Gf256 {
    const fn new() -> Self {
        let mut exp = [0u8; 512];
        let mut log = [0u8; 256];
        let mut x: u16 = 1;
        let mut i = 0usize;
        while i < 255 {
            exp[i] = x as u8;
            log[x as usize] = i as u8;
            x <<= 1;
            if x >= 256 {
                x ^= 0x11d;
            }
            i += 1;
        }
        let mut j = 255usize;
        while j < 512 {
            exp[j] = exp[j - 255];
            j += 1;
        }
        Self { exp, log }
    }

    #[inline]
    fn mul(&self, a: u8, b: u8) -> u8 {
        if a == 0 || b == 0 {
            0
        } else {
            self.exp[self.log[a as usize] as usize + self.log[b as usize] as usize]
        }
    }
}

const GF: Gf256 = Gf256::new();

fn rs_generator_poly(deg: usize) -> Vec<u8> {
    let mut poly = Vec::with_capacity(deg + 1);
    poly.push(1u8);
    for i in 0..deg {
        let factor = GF.exp[i];
        let mut next = vec![0u8; poly.len() + 1];
        for (idx, &coeff) in poly.iter().enumerate() {
            next[idx] ^= coeff;
            next[idx + 1] ^= GF.mul(coeff, factor);
        }
        poly = next;
    }
    poly
}

fn rs_compute_ec(data: &[u8], ec_len: usize) -> Vec<u8> {
    let gen = rs_generator_poly(ec_len);
    let mut rem = vec![0u8; data.len() + ec_len];
    rem[..data.len()].copy_from_slice(data);

    for i in 0..data.len() {
        let factor = rem[i];
        if factor != 0 {
            for j in 0..gen.len() {
                rem[i + j] ^= GF.mul(gen[j], factor);
            }
        }
    }
    rem[data.len()..].to_vec()
}

struct BitWriter {
    bytes: Vec<u8>,
    bit_len: usize,
}

impl BitWriter {
    fn with_byte_capacity(cap: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(cap),
            bit_len: 0,
        }
    }

    fn push_bits(&mut self, val: u32, count: usize) {
        for shift in (0..count).rev() {
            let bit = ((val >> shift) & 1) as u8;
            let byte_idx = self.bit_len >> 3;
            let bit_in_byte = 7 - (self.bit_len & 7);
            if byte_idx >= self.bytes.len() {
                self.bytes.push(0);
            }
            if bit != 0 {
                self.bytes[byte_idx] |= 1 << bit_in_byte;
            }
            self.bit_len += 1;
        }
    }
}

fn select_spec(byte_len: usize) -> Option<VersionSpec> {
    // Byte mode header for Versions 1..=9: 4 mode bits + 8 length bits = 12 bits.
    let min_bits = 12usize.checked_add(byte_len.checked_mul(8)?)?;
    for spec in SPECS_M {
        if min_bits <= spec.data_codewords * 8 {
            return Some(spec);
        }
    }
    for spec in SPECS_L {
        if min_bits <= spec.data_codewords * 8 {
            return Some(spec);
        }
    }
    None
}

fn encode_codewords(data: &[u8], spec: VersionSpec) -> Vec<u8> {
    let mut bw = BitWriter::with_byte_capacity(spec.data_codewords);
    bw.push_bits(0b0100, 4); // Byte mode
    bw.push_bits(data.len() as u32, 8);
    for &b in data {
        bw.push_bits(b as u32, 8);
    }

    let cap_bits = spec.data_codewords * 8;
    let term_bits = (cap_bits - bw.bit_len).min(4);
    bw.push_bits(0, term_bits);

    let pad_bits = (8 - (bw.bit_len & 7)) & 7;
    if pad_bits > 0 {
        bw.push_bits(0, pad_bits);
    }

    let mut pad_idx = 0usize;
    while bw.bytes.len() < spec.data_codewords {
        bw.bytes.push(if pad_idx % 2 == 0 { 0xEC } else { 0x11 });
        pad_idx += 1;
    }

    let block_data_len = spec.data_codewords / spec.num_blocks;
    debug_assert_eq!(block_data_len * spec.num_blocks, spec.data_codewords);

    let mut data_blocks = Vec::with_capacity(spec.num_blocks);
    let mut ec_blocks = Vec::with_capacity(spec.num_blocks);
    for b in 0..spec.num_blocks {
        let start = b * block_data_len;
        let slice = &bw.bytes[start..start + block_data_len];
        data_blocks.push(slice);
        ec_blocks.push(rs_compute_ec(slice, spec.ec_per_block));
    }

    let mut out = Vec::with_capacity(spec.total_codewords);
    for i in 0..block_data_len {
        for blk in &data_blocks {
            out.push(blk[i]);
        }
    }
    for i in 0..spec.ec_per_block {
        for blk in &ec_blocks {
            out.push(blk[i]);
        }
    }
    debug_assert_eq!(out.len(), spec.total_codewords);
    out
}

fn draw_finder_with_sep(modules: &mut [u8], is_func: &mut [bool], side: usize, top: usize, left: usize) {
    // 7x7 finder + 1px white separator around it
    let r_start = top.saturating_sub(1);
    let r_end = (top + 7).min(side - 1);
    let c_start = left.saturating_sub(1);
    let c_end = (left + 7).min(side - 1);

    for r in r_start..=r_end {
        for c in c_start..=c_end {
            let idx = r * side + c;
            is_func[idx] = true;
            if r >= top && r < top + 7 && c >= left && c < left + 7 {
                let dr = r - top;
                let dc = c - left;
                let dark = dr == 0
                    || dr == 6
                    || dc == 0
                    || dc == 6
                    || ((2..=4).contains(&dr) && (2..=4).contains(&dc));
                modules[idx] = u8::from(dark);
            } else {
                modules[idx] = 0;
            }
        }
    }
}

fn draw_alignment(modules: &mut [u8], is_func: &mut [bool], side: usize, center_r: usize, center_c: usize) {
    for dr in 0..5 {
        for dc in 0..5 {
            let r = center_r - 2 + dr;
            let c = center_c - 2 + dc;
            let idx = r * side + c;
            is_func[idx] = true;
            let dark = dr == 0 || dr == 4 || dc == 0 || dc == 4 || (dr == 2 && dc == 2);
            modules[idx] = u8::from(dark);
        }
    }
}

fn reserve_format_areas(is_func: &mut [bool], side: usize) {
    for c in 0..=8 {
        if c != 6 {
            is_func[8 * side + c] = true;
        }
    }
    for r in 0..=7 {
        if r != 6 {
            is_func[r * side + 8] = true;
        }
    }
    for r in (side - 7)..side {
        is_func[r * side + 8] = true;
    }
    for c in (side - 8)..side {
        is_func[8 * side + c] = true;
    }
}

fn compute_format_bits(ecc: EccLevel, mask: u8) -> u16 {
    let data = ((ecc.format_bits() << 3) | (mask as u16 & 0b111)) << 10;
    let mut rem = data;
    for shift in (10..=14).rev() {
        if (rem >> shift) & 1 != 0 {
            rem ^= 0x537 << (shift - 10);
        }
    }
    ((data | rem) ^ 0x5412) & 0x7FFF
}

fn write_format_bits(modules: &mut [u8], side: usize, ecc: EccLevel, mask: u8) {
    let fmt = compute_format_bits(ecc, mask);
    let bit = |i: usize| -> u8 { ((fmt >> i) & 1) as u8 };

    // Top-left strip (MSB bit 14 at (8,0) .. LSB bit 0 at (0,8))
    let tl_coords: [(usize, usize); 15] = [
        (0, 8),
        (1, 8),
        (2, 8),
        (3, 8),
        (4, 8),
        (5, 8),
        (7, 8),
        (8, 8),
        (8, 7),
        (8, 5),
        (8, 4),
        (8, 3),
        (8, 2),
        (8, 1),
        (8, 0),
    ];
    for (i, &(r, c)) in tl_coords.iter().enumerate() {
        modules[r * side + c] = bit(i);
    }

    // Bottom-left vertical (bits 14..=8) + Top-right horizontal (bits 7..=0)
    for i in 0..7 {
        modules[(side - 1 - i) * side + 8] = bit(14 - i);
    }
    for i in 0..8 {
        modules[8 * side + (side - 8 + i)] = bit(7 - i);
    }
}

#[inline]
fn mask_bit(mask: u8, r: usize, c: usize) -> bool {
    match mask {
        0 => (r + c) % 2 == 0,
        1 => r % 2 == 0,
        2 => c % 3 == 0,
        3 => (r + c) % 3 == 0,
        4 => ((r / 2) + (c / 3)) % 2 == 0,
        5 => ((r * c) % 2) + ((r * c) % 3) == 0,
        6 => (((r * c) % 2) + ((r * c) % 3)) % 2 == 0,
        7 => (((r + c) % 2) + ((r * c) % 3)) % 2 == 0,
        _ => false,
    }
}

fn place_data(modules: &mut [u8], is_func: &[bool], side: usize, codewords: &[u8]) {
    let total_bits = codewords.len() * 8;
    let mut bit_idx = 0usize;
    let mut col = side as isize - 1;
    let mut upward = true;

    while col > 0 {
        if col == 6 {
            col -= 1;
        }
        for step in 0..side {
            let r = if upward { side - 1 - step } else { step };
            for offset in 0..2 {
                let c = (col - offset) as usize;
                let idx = r * side + c;
                if !is_func[idx] {
                    let b = if bit_idx < total_bits {
                        let byte = codewords[bit_idx >> 3];
                        (byte >> (7 - (bit_idx & 7))) & 1
                    } else {
                        0
                    };
                    modules[idx] = b;
                    bit_idx += 1;
                }
            }
        }
        upward = !upward;
        col -= 2;
    }
}

fn evaluate_penalty(modules: &[u8], side: usize) -> u32 {
    let mut penalty: u32 = 0;

    // N1: 5+ consecutive modules in rows and columns
    for r in 0..side {
        let mut run_color = modules[r * side];
        let mut run_len = 1u32;
        for c in 1..side {
            let v = modules[r * side + c];
            if v == run_color {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    penalty += 3 + (run_len - 5);
                }
                run_color = v;
                run_len = 1;
            }
        }
        if run_len >= 5 {
            penalty += 3 + (run_len - 5);
        }
    }
    for c in 0..side {
        let mut run_color = modules[c];
        let mut run_len = 1u32;
        for r in 1..side {
            let v = modules[r * side + c];
            if v == run_color {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    penalty += 3 + (run_len - 5);
                }
                run_color = v;
                run_len = 1;
            }
        }
        if run_len >= 5 {
            penalty += 3 + (run_len - 5);
        }
    }

    // N2: 2x2 same-color blocks
    for r in 0..(side - 1) {
        for c in 0..(side - 1) {
            let v = modules[r * side + c];
            if v == modules[r * side + c + 1]
                && v == modules[(r + 1) * side + c]
                && v == modules[(r + 1) * side + c + 1]
            {
                penalty += 3;
            }
        }
    }

    // N3: 1011101 preceded or followed by 4 light modules
    const PAT_A: [u8; 11] = [1, 0, 1, 1, 1, 0, 1, 0, 0, 0, 0];
    const PAT_B: [u8; 11] = [0, 0, 0, 0, 1, 0, 1, 1, 1, 0, 1];
    for r in 0..side {
        let row = &modules[r * side..(r + 1) * side];
        for c in 0..=side.saturating_sub(11) {
            let win = &row[c..c + 11];
            if win == PAT_A || win == PAT_B {
                penalty += 40;
            }
        }
    }
    for c in 0..side {
        for r in 0..=side.saturating_sub(11) {
            let mut match_a = true;
            let mut match_b = true;
            for k in 0..11 {
                let v = modules[(r + k) * side + c];
                if v != PAT_A[k] {
                    match_a = false;
                }
                if v != PAT_B[k] {
                    match_b = false;
                }
                if !match_a && !match_b {
                    break;
                }
            }
            if match_a || match_b {
                penalty += 40;
            }
        }
    }

    // N4: balance of dark vs light modules
    let dark_count: usize = modules.iter().map(|&m| m as usize).sum();
    let total = side * side;
    let pct_floor = (dark_count * 100) / total;
    let pct_ceil = (dark_count * 100).div_ceil(total);
    let prev5 = (pct_floor / 5) * 5;
    let next5 = pct_ceil.div_ceil(5) * 5;
    let k = (prev5.abs_diff(50) / 5).min(next5.abs_diff(50) / 5);
    penalty += (k as u32) * 10;

    penalty
}

/// Encodes arbitrary bytes into a QR matrix `(side, modules)` where `modules` has length
/// `side * side` in row-major order with values `0` (light) and `1` (dark).
pub fn encode_qr(data: &[u8]) -> Result<(u8, Vec<u8>), &'static str> {
    let spec = select_spec(data.len()).ok_or("payload exceeds Version 6 QR capacity (134 bytes)")?;
    let side = 17usize + 4 * (spec.version as usize);
    let codewords = encode_codewords(data, spec);

    let mut base = vec![0u8; side * side];
    let mut is_func = vec![false; side * side];

    // Finder patterns + separators
    draw_finder_with_sep(&mut base, &mut is_func, side, 0, 0);
    draw_finder_with_sep(&mut base, &mut is_func, side, 0, side - 7);
    draw_finder_with_sep(&mut base, &mut is_func, side, side - 7, 0);

    // Timing patterns
    for i in 8..(side - 8) {
        let dark = u8::from(i % 2 == 0);
        base[6 * side + i] = dark;
        is_func[6 * side + i] = true;
        base[i * side + 6] = dark;
        is_func[i * side + 6] = true;
    }

    // Alignment pattern for Version 2..=6
    if spec.version >= 2 {
        draw_alignment(&mut base, &mut is_func, side, side - 7, side - 7);
    }

    // Dark module
    let dark_r = 4 * (spec.version as usize) + 9;
    base[dark_r * side + 8] = 1;
    is_func[dark_r * side + 8] = true;

    // Format info areas reserved before placing data bits
    reserve_format_areas(&mut is_func, side);
    place_data(&mut base, &is_func, side, &codewords);

    let mut best_mask = 0u8;
    let mut best_penalty = u32::MAX;
    let mut best_modules = Vec::new();
    let mut candidate = vec![0u8; side * side];

    for mask in 0..8u8 {
        candidate.copy_from_slice(&base);
        for r in 0..side {
            for c in 0..side {
                let idx = r * side + c;
                if !is_func[idx] && mask_bit(mask, r, c) {
                    candidate[idx] ^= 1;
                }
            }
        }
        write_format_bits(&mut candidate, side, spec.ecc, mask);
        let penalty = evaluate_penalty(&candidate, side);
        if penalty < best_penalty {
            best_penalty = penalty;
            best_mask = mask;
            best_modules = candidate.clone();
        }
    }

    let _ = best_mask;
    Ok((side as u8, best_modules))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_finder_at(modules: &[u8], side: usize, top: usize, left: usize) {
        for dr in 0..7 {
            for dc in 0..7 {
                let expected = u8::from(
                    dr == 0
                        || dr == 6
                        || dc == 0
                        || dc == 6
                        || ((2..=4).contains(&dr) && (2..=4).contains(&dc)),
                );
                assert_eq!(
                    modules[(top + dr) * side + (left + dc)],
                    expected,
                    "finder mismatch at ({top}+{dr}, {left}+{dc})"
                );
            }
        }
    }

    #[test]
    fn qr_dimensions_and_finders_for_urls() {
        let short = b"http://10.0.0.1";
        let (side1, m1) = encode_qr(short).unwrap();
        assert_eq!(side1, 25); // 15 bytes -> Version 2-M (max 26 bytes)
        assert_eq!(m1.len(), 25 * 25);

        let url = b"http://192.168.43.1:8765/?t=ABCD1234";
        let (side, modules) = encode_qr(url).unwrap();
        assert_eq!(side, 29); // 36 bytes -> Version 3-M (max 42 bytes)
        assert_eq!(modules.len(), 29 * 29);
        assert!(modules.iter().all(|&v| v == 0 || v == 1));

        let s = side as usize;
        assert_finder_at(&modules, s, 0, 0);
        assert_finder_at(&modules, s, 0, s - 7);
        assert_finder_at(&modules, s, s - 7, 0);

        // Dark module at (side - 8, 8)
        assert_eq!(modules[(s - 8) * s + 8], 1);

        // Timing pattern
        for i in 8..(s - 8) {
            let expected = u8::from(i % 2 == 0);
            assert_eq!(modules[6 * s + i], expected);
            assert_eq!(modules[i * s + 6], expected);
        }

        // Alignment pattern center at (22, 22)
        assert_eq!(modules[22 * s + 22], 1);
        assert_eq!(modules[21 * s + 22], 0);
        assert_eq!(modules[20 * s + 22], 1);
    }

    #[test]
    fn qr_handles_up_to_134_bytes_and_rejects_oversize() {
        let long_url = vec![b'a'; 100];
        let (side, modules) = encode_qr(&long_url).unwrap();
        assert_eq!(side, 41); // Version 6-M (max 106 bytes)
        assert_eq!(modules.len(), 41 * 41);

        let max_l = vec![b'b'; 134];
        let (side_l, modules_l) = encode_qr(&max_l).unwrap();
        assert_eq!(side_l, 41); // Version 6-L (max 134 bytes)
        assert_eq!(modules_l.len(), 41 * 41);

        let too_long = vec![b'c'; 135];
        assert!(encode_qr(&too_long).is_err());
    }

    #[test]
    fn reed_solomon_syndrome_is_zero() {
        // Verify RS parity bytes produce zero syndrome for all alpha^0..alpha^(ec_len-1)
        let data = b"http://192.168.43.1:8765/?t=ABCD1234";
        let spec = select_spec(data.len()).unwrap();
        let ec_len = spec.ec_per_block;
        let codewords = encode_codewords(data, spec);
        assert_eq!(codewords.len(), spec.total_codewords);

        // Version 3-M has 1 block: first 44 are data, last 26 are EC
        for i in 0..ec_len {
            let root = GF.exp[i];
            let mut eval = 0u8;
            for &cw in &codewords {
                eval = GF.mul(eval, root) ^ cw;
            }
            assert_eq!(eval, 0, "non-zero RS syndrome at root alpha^{i}");
        }
    }

    #[test]
    fn format_bch_canonical_vector() {
        // L + mask 0 -> 0x77C4
        assert_eq!(compute_format_bits(EccLevel::L, 0), 0x77C4);
        // M + mask 0 -> 0x5412 ^ (0^rem) -> data=0 => rem=0 => 0x5412
        assert_eq!(compute_format_bits(EccLevel::M, 0), 0x5412);
    }

    /// Independent ISO/IEC 18004 QR matrix decoder used in tests to prove
    /// generated QR matrices decode back to the exact input payload bytes.
    fn decode_qr_matrix_for_test(side: usize, modules: &[u8]) -> Vec<u8> {
        // 1. Read format info from top-left strip and verify against bottom-left/top-right copy.
        let tl_coords: [(usize, usize); 15] = [
            (0, 8), (1, 8), (2, 8), (3, 8), (4, 8), (5, 8), (7, 8), (8, 8),
            (8, 7), (8, 5), (8, 4), (8, 3), (8, 2), (8, 1), (8, 0),
        ];
        let mut fmt_tl = 0u16;
        for (i, &(r, c)) in tl_coords.iter().enumerate() {
            fmt_tl |= ((modules[r * side + c] & 1) as u16) << i;
        }
        let mut fmt_br = 0u16;
        for i in 0..7 {
            fmt_br |= ((modules[(side - 1 - i) * side + 8] & 1) as u16) << (14 - i);
        }
        for i in 0..8 {
            fmt_br |= ((modules[8 * side + (side - 8 + i)] & 1) as u16) << (7 - i);
        }
        assert_eq!(fmt_tl, fmt_br, "format strip copies must match");

        let raw_fmt = fmt_tl ^ 0x5412;
        let ecc_bits = (raw_fmt >> 13) & 0b11;
        let mask = ((raw_fmt >> 10) & 0b111) as u8;
        let ecc = match ecc_bits {
            0b01 => EccLevel::L,
            0b00 => EccLevel::M,
            _ => panic!("unexpected ecc bits {ecc_bits:#b}"),
        };
        assert_eq!(compute_format_bits(ecc, mask), fmt_tl, "format BCH mismatch");

        let version = ((side - 17) / 4) as u8;
        let spec = match ecc {
            EccLevel::M => SPECS_M[(version - 1) as usize],
            EccLevel::L => SPECS_L[(version - 1) as usize],
        };

        // 2. Reconstruct function module map independently.
        let mut is_func = vec![false; side * side];
        let mut dummy = vec![0u8; side * side];
        draw_finder_with_sep(&mut dummy, &mut is_func, side, 0, 0);
        draw_finder_with_sep(&mut dummy, &mut is_func, side, 0, side - 7);
        draw_finder_with_sep(&mut dummy, &mut is_func, side, side - 7, 0);
        for i in 8..(side - 8) {
            is_func[6 * side + i] = true;
            is_func[i * side + 6] = true;
        }
        if version >= 2 {
            draw_alignment(&mut dummy, &mut is_func, side, side - 7, side - 7);
        }
        is_func[(4 * (version as usize) + 9) * side + 8] = true;
        reserve_format_areas(&mut is_func, side);

        // 3. Extract unmasked bits in zigzag order.
        let mut bits = Vec::new();
        let mut col = side as isize - 1;
        let mut upward = true;
        while col > 0 {
            if col == 6 {
                col -= 1;
            }
            for step in 0..side {
                let r = if upward { side - 1 - step } else { step };
                for offset in 0..2 {
                    let c = (col - offset) as usize;
                    let idx = r * side + c;
                    if !is_func[idx] {
                        let mut b = modules[idx] & 1;
                        if mask_bit(mask, r, c) {
                            b ^= 1;
                        }
                        bits.push(b);
                    }
                }
            }
            upward = !upward;
            col -= 2;
        }

        let mut codewords = Vec::with_capacity(spec.total_codewords);
        for i in 0..spec.total_codewords {
            let mut byte = 0u8;
            for bit in 0..8 {
                byte = (byte << 1) | bits[i * 8 + bit];
            }
            codewords.push(byte);
        }

        // 4. De-interleave blocks and check zero RS syndrome on each block.
        let block_data_len = spec.data_codewords / spec.num_blocks;
        let mut data_stream = Vec::with_capacity(spec.data_codewords);
        for b in 0..spec.num_blocks {
            let mut blk = Vec::with_capacity(block_data_len + spec.ec_per_block);
            for i in 0..block_data_len {
                blk.push(codewords[i * spec.num_blocks + b]);
            }
            for i in 0..spec.ec_per_block {
                blk.push(codewords[spec.data_codewords + i * spec.num_blocks + b]);
            }
            for root_i in 0..spec.ec_per_block {
                let root = GF.exp[root_i];
                let mut eval = 0u8;
                for &cw in &blk {
                    eval = GF.mul(eval, root) ^ cw;
                }
                assert_eq!(eval, 0, "RS syndrome failed on block {b} root {root_i}");
            }
            data_stream.extend_from_slice(&blk[..block_data_len]);
        }

        // 5. Parse Byte-mode bitstream back to original bytes.
        let read_bits = |stream: &[u8], bit_pos: &mut usize, count: usize| -> usize {
            let mut val = 0usize;
            for _ in 0..count {
                let byte = stream[*bit_pos >> 3];
                let bit = (byte >> (7 - (*bit_pos & 7))) & 1;
                val = (val << 1) | (bit as usize);
                *bit_pos += 1;
            }
            val
        };
        let mut pos = 0usize;
        let mode = read_bits(&data_stream, &mut pos, 4);
        assert_eq!(mode, 0b0100, "expected Byte mode");
        let len = read_bits(&data_stream, &mut pos, 8);
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push(read_bits(&data_stream, &mut pos, 8) as u8);
        }
        out
    }

    #[test]
    fn qr_full_roundtrip_decode_all_versions_and_ecc() {
        let samples: [&[u8]; 7] = [
            b"http://10.0.0.1",
            b"http://192.168.43.1:8765/?t=ABCD12",
            b"http://192.168.49.1:8765/?t=TRAIN9&v=1",
            b"http://192.168.137.1:8765/?t=XYZ987_LONG_ROOM_TOKEN_TEST",
            &vec![b'M'; 84],  // Version 5-M
            &vec![b'K'; 106], // Version 6-M
            &vec![b'L'; 134], // Version 6-L
        ];
        for sample in samples {
            let (side, modules) = encode_qr(sample).unwrap();
            let decoded = decode_qr_matrix_for_test(side as usize, &modules);
            assert_eq!(decoded, sample, "roundtrip failed for len={}", sample.len());
        }
    }
}
