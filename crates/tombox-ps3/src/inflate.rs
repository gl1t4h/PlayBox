//! DEFLATE (RFC 1951) decompressor for compressed RAGE RPF entries.
//!
//! Zero dependencies. Decodes stored, fixed-Huffman and dynamic-Huffman
//! blocks. Output is capped by the caller; malformed streams, invalid
//! back-references and output larger than the cap fail loudly.

use crate::{Error, Result};

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u64,
    bits: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        BitReader {
            data,
            pos: 0,
            buf: 0,
            bits: 0,
        }
    }

    fn need(&mut self, n: u32) -> Result<()> {
        while self.bits < n {
            if self.pos >= self.data.len() {
                return Err(Error::Format(
                    "deflate stream is truncated".into(),
                ));
            }
            self.buf |= (self.data[self.pos] as u64) << self.bits;
            self.pos += 1;
            self.bits += 8;
        }
        Ok(())
    }

    /// Read `n` bits (LSB first), `n <= 32`.
    fn bits(&mut self, n: u32) -> Result<u32> {
        if n == 0 {
            return Ok(0);
        }
        self.need(n)?;
        let v = (self.buf & ((1u64 << n) - 1)) as u32;
        self.buf >>= n;
        self.bits -= n;
        Ok(v)
    }

    /// Discard bits up to the next byte boundary.
    fn align(&mut self) {
        let drop = self.bits % 8;
        self.buf >>= drop;
        self.bits -= drop;
    }

    fn byte(&mut self) -> Result<u8> {
        debug_assert_eq!(self.bits % 8, 0);
        self.bits(8).map(|v| v as u8)
    }
}

/// Canonical Huffman table built from code lengths (max 15 bits, 7 for the
/// code-length alphabet).
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            if l > 15 {
                return Err(Error::Format(format!("deflate code length {l} is over 15")));
            }
            if l > 0 {
                counts[l as usize] += 1;
            }
        }
        // Reject over-subscribed sets: sum(count[l] * 2^(15-l)) > 2^15.
        let mut left: i32 = 1;
        for len in 1..=15 {
            left <<= 1;
            left -= counts[len] as i32;
            if left < 0 {
                return Err(Error::Format(
                    "deflate Huffman code lengths are over-subscribed".into(),
                ));
            }
        }
        let mut offsets = [0usize; 16];
        let mut total = 0usize;
        for len in 1..=15 {
            offsets[len] = total;
            total += counts[len] as usize;
        }
        let mut symbols = vec![0u16; total];
        for (sym, &l) in lengths.iter().enumerate() {
            if l > 0 {
                symbols[offsets[l as usize]] = sym as u16;
                offsets[l as usize] += 1;
            }
        }
        Ok(Huffman { counts, symbols })
    }

    fn decode(&self, br: &mut BitReader) -> Result<u16> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for len in 1..=15 {
            code |= br.bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                return Ok(self.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err(Error::Format(
            "deflate Huffman code is not in the table".into(),
        ))
    }

    fn is_empty(&self) -> bool {
        self.symbols.is_empty()
    }
}

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u32; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u32; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
    13, 13,
];
const CL_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

fn fixed_tables() -> (Huffman, Huffman) {
    let mut lit = [0u8; 288];
    for (i, l) in lit.iter_mut().enumerate() {
        *l = match i {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    let dist = [5u8; 32];
    (
        Huffman::new(&lit).expect("fixed literal table"),
        Huffman::new(&dist).expect("fixed distance table"),
    )
}

fn dynamic_tables(br: &mut BitReader) -> Result<(Huffman, Huffman)> {
    let hlit = br.bits(5)? as usize + 257;
    let hdist = br.bits(5)? as usize + 1;
    let hclen = br.bits(4)? as usize + 4;
    if hlit > 286 || hdist > 30 {
        return Err(Error::Format(format!(
            "deflate dynamic header has {hlit} literal/length and {hdist} distance codes"
        )));
    }
    let mut cl = [0u8; 19];
    for &idx in CL_ORDER.iter().take(hclen) {
        cl[idx] = br.bits(3)? as u8;
    }
    let cl_table = Huffman::new(&cl)?;
    let total = hlit + hdist;
    let mut lengths = vec![0u8; total];
    let mut i = 0usize;
    while i < total {
        let sym = cl_table.decode(br)?;
        match sym {
            0..=15 => {
                lengths[i] = sym as u8;
                i += 1;
            }
            16 => {
                if i == 0 {
                    return Err(Error::Format(
                        "deflate code length repeat with no previous length".into(),
                    ));
                }
                let prev = lengths[i - 1];
                let repeat = 3 + br.bits(2)? as usize;
                if i + repeat > total {
                    return Err(Error::Format(
                        "deflate code length repeat runs past the table".into(),
                    ));
                }
                for l in &mut lengths[i..i + repeat] {
                    *l = prev;
                }
                i += repeat;
            }
            17 => {
                let repeat = 3 + br.bits(3)? as usize;
                if i + repeat > total {
                    return Err(Error::Format(
                        "deflate zero-length repeat runs past the table".into(),
                    ));
                }
                i += repeat;
            }
            18 => {
                let repeat = 11 + br.bits(7)? as usize;
                if i + repeat > total {
                    return Err(Error::Format(
                        "deflate zero-length repeat runs past the table".into(),
                    ));
                }
                i += repeat;
            }
            other => {
                return Err(Error::Format(format!(
                    "deflate code length symbol {other} is invalid"
                )))
            }
        }
    }
    if lengths[256] == 0 {
        return Err(Error::Format(
            "deflate dynamic block has no end-of-block code".into(),
        ));
    }
    let lit = Huffman::new(&lengths[..hlit])?;
    let dist = Huffman::new(&lengths[hlit..])?;
    Ok((lit, dist))
}

fn inflate_with(data: &[u8], max_output: usize) -> Result<Vec<u8>> {
    let mut br = BitReader::new(data);
    let mut out: Vec<u8> = Vec::new();
    loop {
        let final_block = br.bits(1)? == 1;
        let btype = br.bits(2)?;
        match btype {
            0 => {
                br.align();
                let len = br.byte()? as u16 | ((br.byte()? as u16) << 8);
                let nlen = br.byte()? as u16 | ((br.byte()? as u16) << 8);
                if len != !nlen {
                    return Err(Error::Format(format!(
                        "deflate stored block length {len:#x} does not match its complement {nlen:#x}"
                    )));
                }
                if out.len() + len as usize > max_output {
                    return Err(Error::Format(format!(
                        "deflate output exceeds the {max_output}-byte limit"
                    )));
                }
                for _ in 0..len {
                    out.push(br.byte()?);
                }
            }
            1 | 2 => {
                let (lit, dist) = if btype == 1 {
                    fixed_tables()
                } else {
                    dynamic_tables(&mut br)?
                };
                loop {
                    let sym = lit.decode(&mut br)? as usize;
                    if sym < 256 {
                        if out.len() >= max_output {
                            return Err(Error::Format(format!(
                                "deflate output exceeds the {max_output}-byte limit"
                            )));
                        }
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else if sym <= 285 {
                        let li = sym - 257;
                        let length = LEN_BASE[li] as usize + br.bits(LEN_EXTRA[li])? as usize;
                        if dist.is_empty() {
                            return Err(Error::Format(
                                "deflate block uses a back-reference but has no distance codes"
                                    .into(),
                            ));
                        }
                        let dsym = dist.decode(&mut br)? as usize;
                        if dsym >= 30 {
                            return Err(Error::Format(format!(
                                "deflate distance code {dsym} is invalid"
                            )));
                        }
                        let distance =
                            DIST_BASE[dsym] as usize + br.bits(DIST_EXTRA[dsym])? as usize;
                        if distance > out.len() {
                            return Err(Error::Format(format!(
                                "deflate back-reference distance {distance} is past the {} bytes produced so far",
                                out.len()
                            )));
                        }
                        if out.len() + length > max_output {
                            return Err(Error::Format(format!(
                                "deflate output exceeds the {max_output}-byte limit"
                            )));
                        }
                        for _ in 0..length {
                            let b = out[out.len() - distance];
                            out.push(b);
                        }
                    } else {
                        return Err(Error::Format(format!(
                            "deflate literal/length symbol {sym} is invalid"
                        )));
                    }
                }
            }
            _ => {
                return Err(Error::Format(
                    "deflate block type 3 is reserved".into(),
                ))
            }
        }
        if final_block {
            break;
        }
    }
    Ok(out)
}

/// Decompress a raw DEFLATE stream, refusing output larger than `max_output`.
pub fn inflate_raw(data: &[u8], max_output: usize) -> Result<Vec<u8>> {
    if data.is_empty() {
        return Err(Error::Format("deflate stream is empty".into()));
    }
    inflate_with(data, max_output)
}

/// Decompress a zlib-wrapped (RFC 1950) stream and verify its Adler-32
/// checksum.
pub fn inflate_zlib(data: &[u8], max_output: usize) -> Result<Vec<u8>> {
    if data.len() < 6 {
        return Err(Error::Format(format!(
            "zlib stream is truncated: {} bytes",
            data.len()
        )));
    }
    let cmf = data[0];
    let flg = data[1];
    if cmf & 0x0f != 8 || cmf >> 4 > 7 {
        return Err(Error::Format(format!(
            "zlib header {cmf:#04x} is not deflate with a 32 KiB window"
        )));
    }
    if (u16::from(cmf) * 256 + u16::from(flg)) % 31 != 0 {
        return Err(Error::Format(format!(
            "zlib header checksum is invalid ({cmf:#04x} {flg:#04x})"
        )));
    }
    if flg & 0x20 != 0 {
        return Err(Error::Unsupported(
            "zlib preset dictionaries are not supported".into(),
        ));
    }
    let out = inflate_with(&data[2..data.len() - 4], max_output)?;
    let want = u32::from_be_bytes(data[data.len() - 4..].try_into().unwrap());
    if adler32(&out) != want {
        return Err(Error::Format(format!(
            "zlib Adler-32 mismatch: computed {:#010x}, stored {want:#010x}",
            adler32(&out)
        )));
    }
    Ok(out)
}

/// Adler-32 checksum (RFC 1950).
pub fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &x in chunk {
            a += x as u32;
            b += a;
        }
        a %= MOD;
        b %= MOD;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        (0..clean.len() / 2)
            .map(|i| u8::from_str_radix(&clean[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn inflates_fixed_huffman_text() {
        let raw = hex("cb48cdc9c957c8c04e0200");
        assert_eq!(
            inflate_raw(&raw, 1024).unwrap(),
            b"hello hello hello hello hello"
        );
    }

    #[test]
    fn inflates_zero_runs_and_rejects_overflow() {
        let raw = hex("63601805c40200");
        assert_eq!(inflate_raw(&raw, 1024).unwrap(), vec![0u8; 300]);
        let err = inflate_raw(&raw, 299).unwrap_err().to_string();
        assert!(err.contains("exceeds the 299-byte limit"), "{err}");
    }

    #[test]
    fn inflates_stored_blocks_and_rejects_bad_complement() {
        // Final stored block, LEN=3, NLEN=0xfffc, "abc".
        let raw = hex("010300fcff616263");
        assert_eq!(inflate_raw(&raw, 16).unwrap(), b"abc");
        let bad = hex("010300fdff616263");
        let err = inflate_raw(&bad, 16).unwrap_err().to_string();
        assert!(err.contains("does not match its complement"), "{err}");
    }

    #[test]
    fn inflates_dynamic_huffman_blocks() {
        let raw = hex("95d5495203410c44d1bd4f5147b032db13b76168c0d0b8c1c64ca727a0d207f86bc55fe98534ed0f63ababf6fe38b6b7f3fef6b9dd1ce7cf43bb9fbfdad3f9e5f5d4e68ff1f83f9eae7fbedbddfcd06a31fd5562957a6556b95703ab865ead58b5ead59a55eb5e6d58b5e9d59655db5eed58b5eb552de19a97e9288ff82808a422a420918a9182482a4a0a32a9382908a522a520958a9582582a5a0a72a97811f4a27811f4a2cb3da107255e04bd285e04bd285e04bd285e04bd285e04bd285e04bd285e04bd285e0cbd385e0cbd385e0cbdf8f281e80b8a17432f8e17432f8e17432f8e17432f8e17432f8e17432f8e97017a19968b5f");
        let out = inflate_raw(&raw, 1 << 20).unwrap();
        let text = String::from_utf8(out).unwrap();
        let mut want = String::new();
        for i in 1..=40 {
            want.push_str(&format!(
                "line {i}: the quick brown fox jumps over the lazy dog {i}\n"
            ));
        }
        assert_eq!(text, want);
    }

    #[test]
    fn inflates_zlib_stream_and_checks_adler32() {
        // zlib header 78 9c, raw deflate of "abc", Adler-32 0x024d0127.
        let z = hex("789c4b4c4a0600024d0127");
        assert_eq!(inflate_zlib(&z, 16).unwrap(), b"abc");
        let mut bad = z.clone();
        bad[1] = 0x9d; // breaks the header checksum
        assert!(inflate_zlib(&bad, 16).is_err());
        let mut bad_crc = z.clone();
        *bad_crc.last_mut().unwrap() ^= 1;
        let err = inflate_zlib(&bad_crc, 16).unwrap_err().to_string();
        assert!(err.contains("Adler-32 mismatch"), "{err}");
    }

    #[test]
    fn rejects_truncated_and_invalid_streams() {
        assert!(inflate_raw(&[], 16).is_err());
        assert!(inflate_raw(&hex("cb48cdc9"), 1024).is_err());
        // BTYPE 3 is reserved.
        let err = inflate_raw(&hex("07"), 16).unwrap_err().to_string();
        assert!(err.contains("reserved"), "{err}");
    }
}
