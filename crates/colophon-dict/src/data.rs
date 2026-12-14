//! Reading StarDict files: word lists (`.idx`, `.syn`) and definition data
//! (`.dict`, or `.dict.dz` in dictzip format).
//!
//! Dictzip is gzip with a chunk table in the header's extra field: the data
//! is deflated in independent chunks, so one definition is read by inflating
//! only the chunks that hold it.

use std::cmp::Ordering;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use flate2::read::MultiGzDecoder;
use flate2::{Decompress, FlushDecompress, Status};

use crate::error::{Error, Result};

/// Reads a whole file, gunzipping `.gz` and `.dz` files.
pub(crate) fn read_maybe_gzip(path: &Path) -> Result<Vec<u8>> {
    let bytes = std::fs::read(path)?;
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::with_capacity(bytes.len() * 3);
        MultiGzDecoder::new(bytes.as_slice()).read_to_end(&mut out)?;
        Ok(out)
    } else {
        Ok(bytes)
    }
}

/// StarDict's word order: ASCII case-insensitive, then byte order.
pub(crate) fn stardict_cmp(a: &[u8], b: &[u8]) -> Ordering {
    ascii_casecmp(a, b).then_with(|| a.cmp(b))
}

pub(crate) fn ascii_casecmp(a: &[u8], b: &[u8]) -> Ordering {
    let a = a.iter().map(u8::to_ascii_lowercase);
    let b = b.iter().map(u8::to_ascii_lowercase);
    a.cmp(b)
}

/// NUL-terminated words, each followed by a fixed-size payload (offset and
/// size in `.idx`, entry number in `.syn`), kept as the raw file.
#[derive(Debug)]
pub(crate) struct WordList {
    data: Vec<u8>,
    /// Start of each word in `data`, in file order.
    starts: Vec<u32>,
    payload: usize,
    /// File positions in StarDict order, when the file isn't sorted.
    order: Option<Vec<u32>>,
}

impl WordList {
    pub(crate) fn parse(data: Vec<u8>, payload: usize, what: &str) -> Result<WordList> {
        if data.len() > u32::MAX as usize {
            return Err(Error::Invalid(format!("{what} file too large")));
        }
        let mut starts = Vec::new();
        let mut pos = 0;
        while pos < data.len() {
            let end =
                memchr0(&data[pos..]).ok_or_else(|| Error::Invalid(format!("truncated {what} file")))?;
            if pos + end + 1 + payload > data.len() {
                return Err(Error::Invalid(format!("truncated {what} file")));
            }
            starts.push(pos as u32);
            pos += end + 1 + payload;
        }
        let mut list = WordList { data, starts, payload, order: None };
        let sorted =
            (1..list.len()).all(|i| stardict_cmp(list.word(i - 1), list.word(i)) != Ordering::Greater);
        if !sorted {
            log::warn!("{what} file is not in StarDict order; sorting it");
            let mut order: Vec<u32> = (0..list.len() as u32).collect();
            order.sort_by(|&a, &b| stardict_cmp(list.word(a as usize), list.word(b as usize)));
            list.order = Some(order);
        }
        Ok(list)
    }

    pub(crate) fn len(&self) -> usize {
        self.starts.len()
    }

    /// Word `i` in file order.
    pub(crate) fn word(&self, i: usize) -> &[u8] {
        let start = self.starts[i] as usize;
        let end = start + memchr0(&self.data[start..]).unwrap_or(0);
        &self.data[start..end]
    }

    fn payload(&self, i: usize) -> &[u8] {
        let start = self.starts[i] as usize + self.word(i).len() + 1;
        &self.data[start..start + self.payload]
    }

    /// `.idx`: offset and size of entry `i` in the `.dict`.
    pub(crate) fn location(&self, i: usize) -> (u64, u32) {
        let p = self.payload(i);
        if self.payload == 12 {
            (u64::from_be_bytes(p[..8].try_into().unwrap_or_default()), be32(&p[8..]))
        } else {
            (be32(p) as u64, be32(&p[4..]))
        }
    }

    /// `.syn`: the `.idx` entry a synonym points to.
    pub(crate) fn target(&self, i: usize) -> usize {
        be32(self.payload(i)) as usize
    }

    /// File position of the `k`-th word in StarDict order.
    pub(crate) fn sorted(&self, k: usize) -> usize {
        self.order.as_ref().map_or(k, |o| o[k] as usize)
    }

    /// First position in StarDict order whose word is not below `key`,
    /// comparing ASCII case-insensitively.
    pub(crate) fn lower_bound(&self, key: &[u8]) -> usize {
        let (mut lo, mut hi) = (0, self.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            if ascii_casecmp(self.word(self.sorted(mid)), key) == Ordering::Less {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// File positions of the words equal to `key` ignoring ASCII case.
    pub(crate) fn equal_ignoring_ascii_case(&self, key: &[u8]) -> impl Iterator<Item = usize> + '_ {
        let key = key.to_vec();
        (self.lower_bound(&key)..self.len())
            .map(|k| self.sorted(k))
            .take_while(move |&i| ascii_casecmp(self.word(i), &key) == Ordering::Equal)
    }
}

fn memchr0(bytes: &[u8]) -> Option<usize> {
    bytes.iter().position(|&b| b == 0)
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// Where definitions are read from.
#[derive(Debug)]
pub(crate) enum DictData {
    Plain(Mutex<File>),
    /// A gzip file without a chunk table, inflated once.
    Memory(Vec<u8>),
    DictZip(Mutex<DictZip>),
}

impl DictData {
    pub(crate) fn open(path: &Path) -> Result<DictData> {
        let mut file = File::open(path)?;
        let mut magic = [0u8; 2];
        let is_gzip = file.read_exact(&mut magic).is_ok() && magic == [0x1f, 0x8b];
        file.seek(SeekFrom::Start(0))?;
        if !is_gzip {
            return Ok(DictData::Plain(Mutex::new(file)));
        }
        match DictZip::open(file)? {
            Some(dz) => Ok(DictData::DictZip(Mutex::new(dz))),
            None => Ok(DictData::Memory(read_maybe_gzip(path)?)),
        }
    }

    /// `size` bytes at `offset` of the uncompressed data.
    pub(crate) fn read(&self, offset: u64, size: u32) -> Result<Vec<u8>> {
        match self {
            DictData::Plain(file) => {
                let mut file = lock(file);
                file.seek(SeekFrom::Start(offset))?;
                let mut out = vec![0; size as usize];
                file.read_exact(&mut out)?;
                Ok(out)
            }
            DictData::Memory(bytes) => {
                let start = usize::try_from(offset).unwrap_or(usize::MAX);
                bytes
                    .get(start..start.saturating_add(size as usize))
                    .map(<[u8]>::to_vec)
                    .ok_or_else(|| Error::Invalid("definition past the end of the .dict".into()))
            }
            DictData::DictZip(dz) => lock(dz).read(offset, size),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A dictzip file: gzip whose deflate stream restarts every `chunk_len`
/// uncompressed bytes.
#[derive(Debug)]
pub(crate) struct DictZip {
    file: File,
    chunk_len: u64,
    /// File offset where each compressed chunk starts, plus the end.
    chunk_starts: Vec<u64>,
    /// The last chunk inflated, as definitions are often read in a row.
    cached: Option<(usize, Vec<u8>)>,
}

impl DictZip {
    /// Reads the gzip header. `None` when there is no chunk table.
    fn open(mut file: File) -> Result<Option<DictZip>> {
        let mut header = [0u8; 10];
        file.read_exact(&mut header)?;
        let flags = header[3];
        if header[2] != 8 || flags & 0x04 == 0 {
            return Ok(None);
        }
        let mut len = [0u8; 2];
        file.read_exact(&mut len)?;
        let mut extra = vec![0u8; u16::from_le_bytes(len) as usize];
        file.read_exact(&mut extra)?;
        if flags & 0x08 != 0 {
            skip_zero_terminated(&mut file)?;
        }
        if flags & 0x10 != 0 {
            skip_zero_terminated(&mut file)?;
        }
        if flags & 0x02 != 0 {
            file.seek(SeekFrom::Current(2))?;
        }
        let data_start = file.stream_position()?;

        let mut fields = extra.as_slice();
        while fields.len() >= 4 {
            let id = [fields[0], fields[1]];
            let len = u16::from_le_bytes([fields[2], fields[3]]) as usize;
            let body = fields.get(4..4 + len).ok_or_else(|| Error::Invalid("bad dictzip header".into()))?;
            fields = &fields[4 + len..];
            if id != *b"RA" || body.len() < 6 {
                continue;
            }
            let le16 = |i: usize| u16::from_le_bytes([body[i], body[i + 1]]) as u64;
            let (chunk_len, count) = (le16(2), le16(4) as usize);
            if chunk_len == 0 || body.len() < 6 + count * 2 {
                return Err(Error::Invalid("bad dictzip chunk table".into()));
            }
            let mut chunk_starts = Vec::with_capacity(count + 1);
            let mut pos = data_start;
            chunk_starts.push(pos);
            for i in 0..count {
                pos += le16(6 + i * 2);
                chunk_starts.push(pos);
            }
            return Ok(Some(DictZip { file, chunk_len, chunk_starts, cached: None }));
        }
        Ok(None)
    }

    fn read(&mut self, offset: u64, size: u32) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(size as usize);
        let end = offset + size as u64;
        let mut pos = offset;
        while pos < end {
            let index = (pos / self.chunk_len) as usize;
            let chunk_start = index as u64 * self.chunk_len;
            let chunk = self.chunk(index)?;
            let from = (pos - chunk_start) as usize;
            let to = ((end - chunk_start) as usize).min(chunk.len());
            if from >= to {
                return Err(Error::Invalid("definition past the end of the .dict.dz".into()));
            }
            out.extend_from_slice(&chunk[from..to]);
            pos += (to - from) as u64;
        }
        Ok(out)
    }

    fn chunk(&mut self, index: usize) -> Result<&[u8]> {
        if self.cached.as_ref().is_none_or(|(i, _)| *i != index) {
            let (start, end) = match (self.chunk_starts.get(index), self.chunk_starts.get(index + 1)) {
                (Some(&s), Some(&e)) if e >= s => (s, e),
                _ => return Err(Error::Invalid("definition past the end of the .dict.dz".into())),
            };
            let mut packed = vec![0u8; (end - start) as usize];
            self.file.seek(SeekFrom::Start(start))?;
            self.file.read_exact(&mut packed)?;
            let mut inflater = Decompress::new(false);
            let mut out = Vec::with_capacity(self.chunk_len as usize);
            loop {
                let (before_in, before_out) = (inflater.total_in(), inflater.total_out());
                let status = inflater
                    .decompress_vec(&packed[before_in as usize..], &mut out, FlushDecompress::Sync)
                    .map_err(|e| Error::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;
                let done = inflater.total_in() as usize >= packed.len() || status == Status::StreamEnd;
                if done || out.len() as u64 >= self.chunk_len {
                    break;
                }
                if out.len() == out.capacity() {
                    out.reserve(self.chunk_len as usize);
                } else if (inflater.total_in(), inflater.total_out()) == (before_in, before_out) {
                    return Err(Error::Invalid("damaged .dict.dz chunk".into()));
                }
            }
            self.cached = Some((index, out));
        }
        Ok(self.cached.as_ref().map(|(_, c)| c.as_slice()).unwrap_or_default())
    }
}

fn skip_zero_terminated(file: &mut File) -> io::Result<()> {
    let mut b = [0u8; 1];
    loop {
        file.read_exact(&mut b)?;
        if b[0] == 0 {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stardict_order() {
        assert_eq!(stardict_cmp(b"Apple", b"apple"), Ordering::Less);
        assert_eq!(stardict_cmp(b"apple", b"Banana"), Ordering::Less);
        assert_eq!(stardict_cmp(b"zoo", b"\xc3\xa9t\xc3\xa9"), Ordering::Less);
    }

    #[test]
    fn unsorted_lists_are_sorted() {
        let mut data = Vec::new();
        for w in ["b", "A", "c", "a"] {
            data.extend_from_slice(w.as_bytes());
            data.push(0);
            data.extend_from_slice(&[0, 0, 0, 7]);
        }
        let list = WordList::parse(data, 4, ".syn").unwrap();
        let sorted: Vec<&[u8]> = (0..4).map(|k| list.word(list.sorted(k))).collect();
        assert_eq!(sorted, [b"A", b"a", b"b", b"c"]);
        assert_eq!(list.equal_ignoring_ascii_case(b"A").collect::<Vec<_>>(), [1, 3]);
        assert_eq!(list.target(0), 7);
        assert!(WordList::parse(b"word\0\0\0".to_vec(), 4, ".syn").is_err());
    }
}
