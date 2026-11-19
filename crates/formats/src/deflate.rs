// Written for this project from RFC 1950 (zlib) and RFC 1951 (DEFLATE).
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A small zlib/DEFLATE encoder, the counterpart of [`crate::inflate`].
//!
//! Not in retail (the game only decodes zlib): the port compresses its LAN
//! rejoin snapshots with it. LZ77 over a 32 KiB window with hash chains and
//! one step of lazy matching, then dynamic Huffman blocks of up to
//! [`BLOCK_SYMBOLS`] symbols, each with length-limited canonical codes.
//! [`crate::inflate::zlib_decode`] (and any zlib) reads the output.

use crate::inflate::adler32;

const WINDOW: usize = 32 * 1024;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
const HASH_BITS: u32 = 15;
/// How many earlier positions of a hash a match search tries.
const MAX_CHAIN: usize = 96;
/// A match this long is taken without looking further.
const GOOD_MATCH: usize = 128;
/// Symbols (literals and matches) per block.
const BLOCK_SYMBOLS: usize = 1 << 16;

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const CLEN_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// A literal byte, or a match of `len` bytes `dist` back.
#[derive(Clone, Copy)]
enum Symbol {
    Literal(u8),
    Match { len: u16, dist: u16 },
}

fn length_code(len: usize) -> usize {
    LENGTH_BASE
        .iter()
        .rposition(|&b| usize::from(b) <= len)
        .unwrap()
}

fn dist_code(dist: usize) -> usize {
    DIST_BASE
        .iter()
        .rposition(|&b| usize::from(b) <= dist)
        .unwrap()
}

struct BitWriter {
    out: Vec<u8>,
    buffer: u64,
    count: u32,
}

impl BitWriter {
    /// `n` bits of `value`, least significant first.
    fn bits(&mut self, value: u32, n: u32) {
        self.buffer |= u64::from(value) << self.count;
        self.count += n;
        while self.count >= 8 {
            self.out.push(self.buffer as u8);
            self.buffer >>= 8;
            self.count -= 8;
        }
    }

    /// A Huffman code: its bits go most significant first.
    fn code(&mut self, code: u16, len: u8) {
        let reversed = code.reverse_bits() >> (16 - u32::from(len));
        self.bits(u32::from(reversed), u32::from(len));
    }

    fn flush(&mut self) {
        if self.count > 0 {
            self.out.push(self.buffer as u8);
            self.buffer = 0;
            self.count = 0;
        }
    }
}

/// Code lengths for `freqs`, none longer than `limit`. Unused symbols get
/// 0; with fewer than two used, the used one (or symbol 0 and 1) get 1,
/// which a decoder reads as an incomplete code.
fn code_lengths(freqs: &[u32], limit: u8) -> Vec<u8> {
    let mut freqs: Vec<u32> = freqs.to_vec();
    loop {
        let lengths = huffman_lengths(&freqs);
        if lengths.iter().all(|&l| l <= limit) {
            return lengths;
        }
        // Too deep: flatten the distribution and build again.
        for f in freqs.iter_mut().filter(|f| **f > 0) {
            *f = (*f >> 1).max(1);
        }
    }
}

fn huffman_lengths(freqs: &[u32]) -> Vec<u8> {
    let mut lengths = vec![0u8; freqs.len()];
    let used: Vec<usize> = (0..freqs.len()).filter(|&s| freqs[s] > 0).collect();
    match used.len() {
        0 => {
            lengths[0] = 1;
            if lengths.len() > 1 {
                lengths[1] = 1;
            }
            return lengths;
        }
        1 => {
            lengths[used[0]] = 1;
            return lengths;
        }
        _ => {}
    }
    // Nodes: leaves 0..n, then internal ones; parent links give depths.
    let n = used.len();
    let mut weight: Vec<u64> = used.iter().map(|&s| u64::from(freqs[s])).collect();
    let mut parent: Vec<usize> = vec![usize::MAX; n];
    let mut heap: std::collections::BinaryHeap<std::cmp::Reverse<(u64, usize)>> =
        (0..n).map(|i| std::cmp::Reverse((weight[i], i))).collect();
    while heap.len() > 1 {
        let std::cmp::Reverse((wa, a)) = heap.pop().unwrap();
        let std::cmp::Reverse((wb, b)) = heap.pop().unwrap();
        let node = weight.len();
        weight.push(wa + wb);
        parent.push(usize::MAX);
        parent[a] = node;
        parent[b] = node;
        heap.push(std::cmp::Reverse((wa + wb, node)));
    }
    for (i, &symbol) in used.iter().enumerate() {
        let mut depth = 0u8;
        let mut node = i;
        while parent[node] != usize::MAX {
            node = parent[node];
            depth = depth.saturating_add(1);
        }
        lengths[symbol] = depth;
    }
    lengths
}

/// Canonical codes for `lengths` (RFC 1951 3.2.2).
fn canonical_codes(lengths: &[u8]) -> Vec<u16> {
    let mut count = [0u16; 16];
    for &l in lengths {
        count[usize::from(l)] += 1;
    }
    count[0] = 0;
    let mut next = [0u16; 16];
    let mut code = 0u16;
    for bits in 1..16 {
        code = (code + count[bits - 1]) << 1;
        next[bits] = code;
    }
    lengths
        .iter()
        .map(|&l| {
            if l == 0 {
                0
            } else {
                let c = next[usize::from(l)];
                next[usize::from(l)] += 1;
                c
            }
        })
        .collect()
}

/// The code-length alphabet's run-length coding of `lengths`: (symbol,
/// extra bits value).
fn rle_lengths(lengths: &[u8]) -> Vec<(u8, u8)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lengths.len() {
        let value = lengths[i];
        let mut run = 1;
        while i + run < lengths.len() && lengths[i + run] == value {
            run += 1;
        }
        let mut left = run;
        if value == 0 {
            while left >= 11 {
                let n = left.min(138);
                out.push((18, (n - 11) as u8));
                left -= n;
            }
            if left >= 3 {
                out.push((17, (left - 3) as u8));
                left = 0;
            }
        } else {
            out.push((value, 0));
            left -= 1;
            while left >= 3 {
                let n = left.min(6);
                out.push((16, (n - 3) as u8));
                left -= n;
            }
        }
        for _ in 0..left {
            out.push((value, 0));
        }
        i += run;
    }
    out
}

fn write_block(w: &mut BitWriter, symbols: &[Symbol], last: bool) {
    let mut lit_freq = [0u32; 286];
    let mut dist_freq = [0u32; 30];
    for s in symbols {
        match *s {
            Symbol::Literal(b) => lit_freq[usize::from(b)] += 1,
            Symbol::Match { len, dist } => {
                lit_freq[257 + length_code(usize::from(len))] += 1;
                dist_freq[dist_code(usize::from(dist))] += 1;
            }
        }
    }
    lit_freq[256] = 1;
    let lit_len = code_lengths(&lit_freq, 15);
    let dist_len = code_lengths(&dist_freq, 15);
    let lit_codes = canonical_codes(&lit_len);
    let dist_codes = canonical_codes(&dist_len);
    let hlit = lit_len.iter().rposition(|&l| l != 0).unwrap().max(256) + 1;
    let hdist = dist_len.iter().rposition(|&l| l != 0).unwrap_or(0) + 1;
    let mut all = lit_len[..hlit].to_vec();
    all.extend_from_slice(&dist_len[..hdist]);
    let rle = rle_lengths(&all);
    let mut clen_freq = [0u32; 19];
    for &(s, _) in &rle {
        clen_freq[usize::from(s)] += 1;
    }
    let clen_len = code_lengths(&clen_freq, 7);
    let clen_codes = canonical_codes(&clen_len);
    let hclen = CLEN_ORDER
        .iter()
        .rposition(|&s| clen_len[s] != 0)
        .unwrap()
        .max(3)
        + 1;

    w.bits(u32::from(last), 1);
    w.bits(2, 2);
    w.bits((hlit - 257) as u32, 5);
    w.bits((hdist - 1) as u32, 5);
    w.bits((hclen - 4) as u32, 4);
    for &s in &CLEN_ORDER[..hclen] {
        w.bits(u32::from(clen_len[s]), 3);
    }
    for &(s, extra) in &rle {
        w.code(clen_codes[usize::from(s)], clen_len[usize::from(s)]);
        match s {
            16 => w.bits(u32::from(extra), 2),
            17 => w.bits(u32::from(extra), 3),
            18 => w.bits(u32::from(extra), 7),
            _ => {}
        }
    }
    for s in symbols {
        match *s {
            Symbol::Literal(b) => w.code(lit_codes[usize::from(b)], lit_len[usize::from(b)]),
            Symbol::Match { len, dist } => {
                let (len, dist) = (usize::from(len), usize::from(dist));
                let lc = length_code(len);
                w.code(lit_codes[257 + lc], lit_len[257 + lc]);
                w.bits(
                    (len - usize::from(LENGTH_BASE[lc])) as u32,
                    u32::from(LENGTH_EXTRA[lc]),
                );
                let dc = dist_code(dist);
                w.code(dist_codes[dc], dist_len[dc]);
                w.bits(
                    (dist - usize::from(DIST_BASE[dc])) as u32,
                    u32::from(DIST_EXTRA[dc]),
                );
            }
        }
    }
    w.code(lit_codes[256], lit_len[256]);
}

fn hash(data: &[u8], at: usize) -> usize {
    let v = u32::from(data[at]) | u32::from(data[at + 1]) << 8 | u32::from(data[at + 2]) << 16;
    (v.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
}

/// LZ77 parse of `data` into literals and matches.
fn parse(data: &[u8]) -> Vec<Symbol> {
    let n = data.len();
    let mut head = vec![usize::MAX; 1 << HASH_BITS];
    let mut prev = vec![usize::MAX; WINDOW];
    let mut symbols = Vec::with_capacity(n / 3 + 16);
    let insert = |head: &mut Vec<usize>, prev: &mut Vec<usize>, at: usize| {
        if at + MIN_MATCH <= n {
            let h = hash(data, at);
            prev[at % WINDOW] = head[h];
            head[h] = at;
        }
    };
    let longest = |head: &Vec<usize>, prev: &Vec<usize>, at: usize| -> (usize, usize) {
        if at + MIN_MATCH > n {
            return (0, 0);
        }
        let max = (n - at).min(MAX_MATCH);
        let mut candidate = head[hash(data, at)];
        let (mut best_len, mut best_dist) = (0, 0);
        let mut chain = MAX_CHAIN;
        while candidate != usize::MAX && chain > 0 && at - candidate <= WINDOW {
            if candidate < at
                && data[candidate + best_len.min(max - 1)] == data[at + best_len.min(max - 1)]
            {
                let mut len = 0;
                while len < max && data[candidate + len] == data[at + len] {
                    len += 1;
                }
                if len > best_len {
                    best_len = len;
                    best_dist = at - candidate;
                    if len >= GOOD_MATCH.min(max) {
                        break;
                    }
                }
            }
            let next = prev[candidate % WINDOW];
            if next == usize::MAX || next >= candidate {
                break;
            }
            candidate = next;
            chain -= 1;
        }
        if best_len >= MIN_MATCH {
            (best_len, best_dist)
        } else {
            (0, 0)
        }
    };
    let mut at = 0;
    while at < n {
        let (len, dist) = longest(&head, &prev, at);
        if len == 0 {
            symbols.push(Symbol::Literal(data[at]));
            insert(&mut head, &mut prev, at);
            at += 1;
            continue;
        }
        // Lazy matching: a longer match one byte on wins.
        insert(&mut head, &mut prev, at);
        let (next_len, _) = if len < GOOD_MATCH {
            longest(&head, &prev, at + 1)
        } else {
            (0, 0)
        };
        if next_len > len {
            symbols.push(Symbol::Literal(data[at]));
            at += 1;
            continue;
        }
        symbols.push(Symbol::Match {
            len: len as u16,
            dist: dist as u16,
        });
        for p in at + 1..at + len {
            insert(&mut head, &mut prev, p);
        }
        at += len;
    }
    symbols
}

/// `data` as a zlib stream (RFC 1950): header, dynamic-Huffman DEFLATE
/// blocks, the big-endian Adler-32.
pub fn zlib_encode(data: &[u8]) -> Vec<u8> {
    let symbols = parse(data);
    let mut w = BitWriter {
        out: vec![0x78, 0x9c],
        buffer: 0,
        count: 0,
    };
    if symbols.is_empty() {
        write_block(&mut w, &[], true);
    } else {
        let blocks = symbols.chunks(BLOCK_SYMBOLS).count();
        for (i, block) in symbols.chunks(BLOCK_SYMBOLS).enumerate() {
            write_block(&mut w, block, i + 1 == blocks);
        }
    }
    w.flush();
    w.out.extend_from_slice(&adler32(data).to_be_bytes());
    w.out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inflate::zlib_decode;

    fn round_trip(data: &[u8]) -> usize {
        let packed = zlib_encode(data);
        let unpacked = zlib_decode(&packed, data.len()).expect("decodes");
        assert_eq!(unpacked, data);
        packed.len()
    }

    fn noise(len: usize, seed: u64) -> Vec<u8> {
        let mut x = seed | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    #[test]
    fn empty_and_tiny_inputs_round_trip() {
        round_trip(&[]);
        round_trip(&[7]);
        round_trip(&[1, 2]);
        round_trip(&[0, 0, 0]);
        round_trip(b"abcabcabcabc");
    }

    #[test]
    fn noise_round_trips_and_barely_grows() {
        let data = noise(200_000, 5);
        let len = round_trip(&data);
        assert!(len < data.len() + data.len() / 50, "{len}");
    }

    #[test]
    fn repetitive_data_shrinks() {
        let mut data = vec![0u8; 300_000];
        for (i, b) in data.iter_mut().enumerate() {
            if i % 97 < 8 {
                *b = (i / 97) as u8;
            }
        }
        let len = round_trip(&data);
        assert!(len * 20 < data.len(), "{len}");
        let text = b"The packet router relays every command. ".repeat(5000);
        let len = round_trip(&text);
        assert!(len * 50 < text.len(), "{len}");
    }

    #[test]
    fn mixed_structured_data_round_trips() {
        // Records of small integers and floats with noise, like a save.
        let mut data = Vec::new();
        let n = noise(40_000, 9);
        for i in 0..40_000u32 {
            data.extend_from_slice(&(i / 7).to_le_bytes());
            data.extend_from_slice(&(f32::from(n[i as usize]) * 0.25).to_le_bytes());
            data.push(n[i as usize] & 3);
            data.extend_from_slice(&[0, 0, 0]);
        }
        let len = round_trip(&data);
        assert!(len * 3 < data.len(), "{len}");
    }

    #[test]
    fn a_skewed_alphabet_keeps_codes_within_fifteen_bits() {
        // Fibonacci-like frequencies would make a 25-deep tree unlimited.
        let mut data = Vec::new();
        let (mut a, mut b) = (1usize, 1usize);
        for symbol in 0..25u8 {
            for _ in 0..a {
                data.push(symbol.wrapping_mul(37));
                data.push(symbol);
            }
            (a, b) = (b, a + b);
            if a > 100_000 {
                break;
            }
        }
        round_trip(&data);
    }
}
