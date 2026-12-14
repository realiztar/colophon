//! Text record decompression: PalmDOC (LZ77) and HUFF/CDIC, and the
//! trailing entries some records carry.

use super::header::{bad, u16_at, u32_at};
use crate::Result;

/// More output than this from one record means the data is damaged.
const MAX_RECORD_OUTPUT: usize = 1 << 20;

/// Cuts the trailing entries that `flags` (from the MOBI header) announce.
pub(super) fn strip_trailing(record: &[u8], flags: u16) -> &[u8] {
    let mut size = record.len();
    let mut bits = flags >> 1;
    while bits != 0 {
        if bits & 1 != 0 {
            let n = backward_varint(&record[..size]);
            if n > size {
                return &[];
            }
            size -= n;
        }
        bits >>= 1;
    }
    if flags & 1 != 0 && size > 0 {
        size = size.saturating_sub(usize::from(record[size - 1] & 3) + 1);
    }
    &record[..size]
}

/// A variable-width number stored backwards at the end of `data`.
fn backward_varint(data: &[u8]) -> usize {
    let (mut result, mut shift) = (0usize, 0);
    for &byte in data.iter().rev() {
        result |= usize::from(byte & 0x7F) << shift;
        shift += 7;
        if byte & 0x80 != 0 || shift >= 28 {
            break;
        }
    }
    result
}

/// PalmDOC (LZ77 with space pairs) decompression, appending to `out`.
pub(super) fn palmdoc(input: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < input.len() {
        let c = input[i];
        i += 1;
        match c {
            0x00 | 0x09..=0x7F => out.push(c),
            0x01..=0x08 => {
                let end = (i + usize::from(c)).min(input.len());
                out.extend_from_slice(&input[i..end]);
                i = end;
            }
            0x80..=0xBF => {
                let Some(&d) = input.get(i) else { break };
                i += 1;
                let pair = (u16::from(c) << 8 | u16::from(d)) & 0x3FFF;
                let distance = usize::from(pair >> 3);
                let length = usize::from(pair & 7) + 3;
                if distance == 0 || distance > out.len() {
                    continue;
                }
                let from = out.len() - distance;
                for k in 0..length {
                    out.push(out[from + k]);
                }
            }
            0xC0..=0xFF => {
                out.push(b' ');
                out.push(c ^ 0x80);
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Code {
    length: u32,
    terminal: bool,
    max: u64,
}

#[derive(Debug)]
enum Phrase<'a> {
    Packed(&'a [u8]),
    Busy,
    Plain(Vec<u8>),
}

/// The HUFF/CDIC (Huffman with a phrase dictionary) decompressor.
#[derive(Debug)]
pub(super) struct Huffman<'a> {
    codes: Vec<Code>,
    min: [u64; 33],
    max: [u64; 33],
    phrases: Vec<Phrase<'a>>,
}

impl<'a> Huffman<'a> {
    /// Builds the decoder from the HUFF record and the CDIC records.
    pub fn new(huff: &[u8], cdics: &[&'a [u8]]) -> Result<Self> {
        if !huff.starts_with(b"HUFF\x00\x00\x00\x18") {
            return Err(bad("the Huffman table is damaged"));
        }
        let damaged = || bad("the Huffman table is damaged");
        let table1 = u32_at(huff, 8).ok_or_else(damaged)? as usize;
        let table2 = u32_at(huff, 12).ok_or_else(damaged)? as usize;
        let mut codes = Vec::with_capacity(256);
        for i in 0..256 {
            let v = u32_at(huff, table1 + i * 4).ok_or_else(damaged)?;
            let length = v & 0x1F;
            if length == 0 {
                return Err(damaged());
            }
            let max = ((u64::from(v >> 8) + 1) << (32 - length)) - 1;
            codes.push(Code { length, terminal: v & 0x80 != 0, max });
        }
        let (mut min, mut max) = ([0u64; 33], [u64::from(u32::MAX); 33]);
        for length in 1..=32usize {
            let lo = u32_at(huff, table2 + (length - 1) * 8).ok_or_else(damaged)?;
            let hi = u32_at(huff, table2 + (length - 1) * 8 + 4).ok_or_else(damaged)?;
            min[length] = u64::from(lo) << (32 - length);
            max[length] = ((u64::from(hi) + 1) << (32 - length)) - 1;
        }
        let mut phrases = Vec::new();
        for cdic in cdics {
            if !cdic.starts_with(b"CDIC\x00\x00\x00\x10") {
                return Err(bad("the Huffman dictionary is damaged"));
            }
            let total = u32_at(cdic, 8).ok_or_else(damaged)? as usize;
            let bits = u32_at(cdic, 12).ok_or_else(damaged)?.min(31);
            let n = (1usize << bits).min(total.saturating_sub(phrases.len()));
            for k in 0..n {
                let offset = usize::from(u16_at(cdic, 16 + k * 2).ok_or_else(damaged)?);
                let len = u16_at(cdic, 16 + offset).ok_or_else(damaged)?;
                let data =
                    cdic.get(18 + offset..18 + offset + usize::from(len & 0x7FFF)).ok_or_else(damaged)?;
                phrases.push(if len & 0x8000 != 0 {
                    Phrase::Plain(data.to_vec())
                } else {
                    Phrase::Packed(data)
                });
            }
        }
        Ok(Self { codes, min, max, phrases })
    }

    /// Decompresses one record, appending to `out`.
    pub fn unpack(&mut self, data: &[u8], out: &mut Vec<u8>) -> Result<()> {
        let limit = out.len() + MAX_RECORD_OUTPUT;
        self.unpack_into(data, out, limit, 0)
    }

    fn unpack_into(&mut self, data: &[u8], out: &mut Vec<u8>, limit: usize, depth: usize) -> Result<()> {
        let damaged = || bad("the compressed text is damaged");
        if depth > 32 {
            return Err(damaged());
        }
        let mut padded = Vec::with_capacity(data.len() + 8);
        padded.extend_from_slice(data);
        padded.extend_from_slice(&[0; 8]);
        let window = |pos: usize| u64::from_be_bytes(padded[pos..pos + 8].try_into().expect("8 bytes"));

        let mut bits_left = data.len() as i64 * 8;
        let mut pos = 0;
        let mut x = window(pos);
        let mut n: i64 = 32;
        loop {
            if n <= 0 {
                pos += 4;
                if pos + 8 > padded.len() {
                    break;
                }
                x = window(pos);
                n += 32;
            }
            let code = (x >> n) & 0xFFFF_FFFF;
            let Code { mut length, terminal, mut max } = self.codes[(code >> 24) as usize];
            if !terminal {
                while code < self.min[length as usize] {
                    length += 1;
                    if length > 32 {
                        return Err(damaged());
                    }
                }
                max = self.max[length as usize];
            }
            n -= i64::from(length);
            bits_left -= i64::from(length);
            if bits_left < 0 {
                break;
            }
            let index = (max.checked_sub(code).ok_or_else(damaged)? >> (32 - length)) as usize;
            let phrase = std::mem::replace(self.phrases.get_mut(index).ok_or_else(damaged)?, Phrase::Busy);
            let plain = match phrase {
                Phrase::Plain(plain) => plain,
                Phrase::Packed(packed) => {
                    let mut plain = Vec::new();
                    self.unpack_into(packed, &mut plain, limit.saturating_sub(out.len()), depth + 1)?;
                    plain
                }
                Phrase::Busy => return Err(damaged()),
            };
            out.extend_from_slice(&plain);
            self.phrases[index] = Phrase::Plain(plain);
            if out.len() > limit {
                return Err(damaged());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palmdoc_literals_pairs_and_copies() {
        // "abc", then a copy of distance 3 length 3, then " x" as a pair.
        let input = [b'a', b'b', b'c', 0x80, 0x18, 0xC0 | b'x', 0x02, 0xC8, 0xC9];
        let mut out = Vec::new();
        palmdoc(&input, &mut out);
        assert_eq!(out, b"abcabc x\xC8\xC9");
    }

    /// Codes of 8 bits: byte `b` is phrase `255 - b`. Phrase for byte 1 is
    /// itself compressed ("ab").
    fn tables() -> (Vec<u8>, Vec<u8>) {
        let mut huff = b"HUFF\x00\x00\x00\x18".to_vec();
        huff.extend_from_slice(&24u32.to_be_bytes());
        huff.extend_from_slice(&(24u32 + 1024).to_be_bytes());
        huff.extend_from_slice(&[0; 8]);
        for _ in 0..256 {
            huff.extend_from_slice(&(255u32 << 8 | 0x80 | 8).to_be_bytes());
        }
        huff.extend_from_slice(&[0; 64 * 4]);

        let mut cdic = b"CDIC\x00\x00\x00\x10".to_vec();
        cdic.extend_from_slice(&256u32.to_be_bytes());
        cdic.extend_from_slice(&8u32.to_be_bytes());
        let mut entries = Vec::new();
        for k in 0..256usize {
            cdic.extend_from_slice(&((512 + entries.len()) as u16).to_be_bytes());
            let byte = 255 - k as u8;
            if byte == 1 {
                entries.extend_from_slice(&[0x00, 0x02, b'a', b'b']);
            } else {
                entries.extend_from_slice(&[0x80, 0x01, byte]);
            }
        }
        cdic.extend_from_slice(&entries);
        (huff, cdic)
    }

    #[test]
    fn huffman_dictionary() {
        let (huff, cdic) = tables();
        let mut huffman = Huffman::new(&huff, &[&cdic]).unwrap();
        let mut out = Vec::new();
        huffman.unpack(b"Hi\x01!", &mut out).unwrap();
        huffman.unpack(b"\x01", &mut out).unwrap();
        assert_eq!(out, b"Hiab!ab");
    }

    #[test]
    fn trailing_entries() {
        // One entry of size 3 (flag bit 1) after multibyte overlap of 1 byte + its count byte.
        let record = [b'h', b'i', b'X', 0x01, b'?', b'?', 0x83];
        assert_eq!(strip_trailing(&record, 0b11), b"hi");
        assert_eq!(strip_trailing(b"plain", 0), b"plain");
    }
}
