//! A StarDict dictionary: lookups with fallbacks, and suggestions.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::data::{DictData, WordList, read_maybe_gzip, stardict_cmp};
use crate::error::{Error, Result};
use crate::fold::{fold, inflections};
use crate::ifo::DictInfo;
use crate::markup::{Markup, to_text};

/// One definition of a word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The word as the dictionary spells it (may differ from the one looked
    /// up in case, accents or inflection).
    pub headword: String,
    /// Plain text with line breaks.
    pub definition: String,
}

/// A StarDict dictionary: `.ifo`, `.idx` (or `.idx.gz`), `.dict` (or
/// `.dict.dz`) and an optional `.syn`.
///
/// The word lists are kept in memory as their raw files; definitions are
/// read from disk on demand.
#[derive(Debug)]
pub struct Dictionary {
    info: DictInfo,
    ifo_path: PathBuf,
    files: Vec<PathBuf>,
    index: WordList,
    synonyms: Option<WordList>,
    data: DictData,
    /// Hashes of folded words (and synonyms) for case and accent
    /// insensitive lookups, built on first need.
    folded: OnceLock<Vec<(u64, u32)>>,
}

impl Dictionary {
    /// Opens the dictionary described by an `.ifo` file. The other files are
    /// found next to it by name.
    pub fn open(ifo_path: impl AsRef<Path>) -> Result<Dictionary> {
        let ifo_path = ifo_path.as_ref();
        let mut info = DictInfo::parse(&String::from_utf8_lossy(&std::fs::read(ifo_path)?))?;
        let dir = ifo_path.parent().unwrap_or(Path::new("."));
        let file_name = ifo_path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let stem = &file_name[..file_name.len().saturating_sub(4)];
        let siblings: Vec<PathBuf> =
            std::fs::read_dir(dir)?.filter_map(|e| e.ok().map(|e| e.path())).collect();
        let find = |suffixes: &[&str]| {
            suffixes.iter().find_map(|suffix| {
                let wanted = format!("{stem}{suffix}").to_lowercase();
                siblings.iter().find(|p| {
                    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_lowercase() == wanted)
                })
            })
        };
        let missing = |what: &str| Error::NotFound(format!("{stem}{what} next to {}", ifo_path.display()));
        let idx_path = find(&[".idx", ".idx.gz", ".idx.dz"]).ok_or_else(|| missing(".idx"))?.clone();
        let dict_path = find(&[".dict", ".dict.dz"]).ok_or_else(|| missing(".dict"))?.clone();
        let syn_path = find(&[".syn", ".syn.gz", ".syn.dz"]).cloned();

        let payload = if info.idx_offset_bits == 64 { 12 } else { 8 };
        let index = WordList::parse(read_maybe_gzip(&idx_path)?, payload, ".idx")?;
        let synonyms = syn_path.as_ref().and_then(|path| {
            read_maybe_gzip(path)
                .and_then(|bytes| WordList::parse(bytes, 4, ".syn"))
                .map_err(|e| log::warn!("ignoring {}: {e}", path.display()))
                .ok()
        });
        let data = DictData::open(&dict_path)?;
        if info.name.trim().is_empty() {
            info.name = stem.to_owned();
        }
        let mut files = vec![ifo_path.to_owned(), idx_path, dict_path];
        files.extend(syn_path);
        Ok(Dictionary {
            info,
            ifo_path: ifo_path.to_owned(),
            files,
            index,
            synonyms,
            data,
            folded: OnceLock::new(),
        })
    }

    pub fn info(&self) -> &DictInfo {
        &self.info
    }

    /// The dictionary's display name (`bookname`).
    pub fn name(&self) -> &str {
        &self.info.name
    }

    /// Entries in the `.idx`.
    pub fn word_count(&self) -> usize {
        self.index.len()
    }

    pub fn ifo_path(&self) -> &Path {
        &self.ifo_path
    }

    /// The `.ifo`, `.idx`, `.dict` and `.syn` files in use.
    pub(crate) fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// Definitions of `word`. Exact matches come first, then the same word
    /// in other letter case; when there are none, matches ignoring accents
    /// ("cafe" finds "café"); then, if still nothing, simple English and
    /// Spanish base forms ("running" finds "run", "casas" finds "casa").
    /// Surrounding punctuation is ignored.
    pub fn lookup(&self, word: &str) -> Vec<Entry> {
        let word = word.trim();
        if word.is_empty() {
            return Vec::new();
        }
        let mut ids = self.find(word);
        let bare = word.trim_matches(|c: char| !c.is_alphanumeric());
        if ids.is_empty() && bare != word && !bare.is_empty() {
            ids = self.find(bare);
        }
        if ids.is_empty() {
            for base in inflections(bare) {
                ids = self.find(&base);
                if !ids.is_empty() {
                    break;
                }
            }
        }
        ids.into_iter().filter_map(|i| self.entry(i)).collect()
    }

    /// Up to `n` headwords starting with `prefix` (ASCII letters in any
    /// case), in dictionary order.
    pub fn suggest(&self, prefix: &str, n: usize) -> Vec<String> {
        let prefix = prefix.trim().as_bytes();
        if prefix.is_empty() || n == 0 {
            return Vec::new();
        }
        let mut words: Vec<&[u8]> = Vec::new();
        for list in std::iter::once(&self.index).chain(self.synonyms.as_ref()) {
            let mut taken = 0;
            for k in list.lower_bound(prefix)..list.len() {
                let word = list.word(list.sorted(k));
                if word.len() < prefix.len() || !word[..prefix.len()].eq_ignore_ascii_case(prefix) {
                    break;
                }
                if !words.contains(&word) {
                    words.push(word);
                    taken += 1;
                    if taken == n {
                        break;
                    }
                }
            }
        }
        words.sort_by(|a, b| stardict_cmp(a, b));
        words.truncate(n);
        words.into_iter().map(|w| String::from_utf8_lossy(w).into_owned()).collect()
    }

    /// `.idx` entries for a word, without inflection fallbacks.
    fn find(&self, word: &str) -> Vec<usize> {
        let n = self.index.len();
        let mut ids = Vec::new();
        let add = |ids: &mut Vec<usize>, i: usize| {
            if i < n && !ids.contains(&i) {
                ids.push(i);
            }
        };
        let bytes = word.as_bytes();
        for i in self.index.equal_ignoring_ascii_case(bytes) {
            if self.index.word(i) == bytes {
                add(&mut ids, i);
            }
        }
        if let Some(syn) = &self.synonyms {
            for j in syn.equal_ignoring_ascii_case(bytes) {
                if syn.word(j) == bytes {
                    add(&mut ids, syn.target(j));
                }
            }
        }

        let key = fold(word);
        let lower = word.to_lowercase();
        let candidates: Vec<(String, usize)> =
            self.folded_matches(&key).filter_map(|id| self.key(id)).filter(|(w, _)| fold(w) == key).collect();
        for (w, target) in &candidates {
            if w.to_lowercase() == lower {
                add(&mut ids, *target);
            }
        }
        if ids.is_empty() {
            for (_, target) in candidates {
                add(&mut ids, target);
            }
        }
        ids
    }

    /// Key ids (`.idx` entries, then `.syn` entries) whose folded word has
    /// the hash of `key`.
    fn folded_matches(&self, key: &str) -> impl Iterator<Item = usize> + '_ {
        let folded = self.folded.get_or_init(|| {
            let lossy = |w: &[u8]| fold(&String::from_utf8_lossy(w));
            let n = self.index.len();
            let mut v: Vec<(u64, u32)> =
                (0..n).map(|i| (hash(&lossy(self.index.word(i))), i as u32)).collect();
            if let Some(syn) = &self.synonyms {
                v.extend((0..syn.len()).map(|j| (hash(&lossy(syn.word(j))), (n + j) as u32)));
            }
            v.sort_unstable();
            v
        });
        let h = hash(key);
        let start = folded.partition_point(|&(x, _)| x < h);
        folded[start..].iter().take_while(move |&&(x, _)| x == h).map(|&(_, id)| id as usize)
    }

    /// The word of a key id and the `.idx` entry it leads to.
    fn key(&self, id: usize) -> Option<(String, usize)> {
        let n = self.index.len();
        if id < n {
            return Some((String::from_utf8_lossy(self.index.word(id)).into_owned(), id));
        }
        let syn = self.synonyms.as_ref()?;
        let j = id - n;
        Some((String::from_utf8_lossy(syn.word(j)).into_owned(), syn.target(j)))
    }

    fn entry(&self, i: usize) -> Option<Entry> {
        let (offset, size) = self.index.location(i);
        let bytes = self
            .data
            .read(offset, size)
            .map_err(|e| log::warn!("{}: could not read entry {i}: {e}", self.info.name))
            .ok()?;
        Some(Entry {
            headword: String::from_utf8_lossy(self.index.word(i)).into_owned(),
            definition: render(&bytes, self.info.same_type_sequence.as_deref()),
        })
    }
}

/// FNV-1a: stable and quick for short keys.
fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

/// Turns an entry's data into text. With a `sametypesequence` the field
/// types are implied; without one each field starts with its type.
/// Lowercase types are text (NUL-terminated, except a last implied field),
/// uppercase ones binary (sized by a big-endian u32, except a last implied
/// field).
pub(crate) fn render(data: &[u8], sequence: Option<&str>) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut rest = data;
    let take = |rest: &mut &[u8], kind: u8, last: bool| -> Option<Vec<u8>> {
        let field: &[u8];
        if last {
            field = rest;
            *rest = &[];
        } else if kind.is_ascii_lowercase() {
            let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
            field = &rest[..end];
            *rest = rest.get(end + 1..).unwrap_or_default();
        } else {
            let len = rest.get(..4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)?;
            let end = (4 + len).min(rest.len());
            field = &rest[4..end];
            *rest = &rest[end..];
        }
        Some(field.to_vec())
    };
    match sequence.filter(|s| !s.is_empty()) {
        Some(sequence) => {
            let kinds = sequence.as_bytes();
            for (k, &kind) in kinds.iter().enumerate() {
                let Some(field) = take(&mut rest, kind, k + 1 == kinds.len()) else {
                    break;
                };
                parts.extend(field_text(kind, &field));
            }
        }
        None => {
            while let Some((&kind, after)) = rest.split_first() {
                rest = after;
                let Some(field) = take(&mut rest, kind, false) else {
                    break;
                };
                parts.extend(field_text(kind, &field));
            }
        }
    }
    parts.join("\n")
}

fn field_text(kind: u8, bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let out = match kind {
        b'h' => to_text(&text, Markup::Html),
        b'g' | b'k' => to_text(&text, Markup::Pango),
        b'x' => to_text(&text, Markup::Xdxf),
        b't' => format!("[{}]", text.trim()),
        // Resources and binary data (sounds, pictures).
        b'r' | b'W' | b'P' | b'X' => return None,
        // m, l, y, n, w and anything newer: plain text.
        _ => text.replace("\r\n", "\n").trim().to_owned(),
    };
    (!out.trim().is_empty() && out != "[]").then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_typed_fields() {
        assert_eq!(render(b"plain text", Some("m")), "plain text");
        assert_eq!(render(b"ran\0<b>run</b><br>to move", Some("th")), "[ran]\nrun\nto move");
        let mut data = b"mfirst\0".to_vec();
        data.extend(b"W");
        data.extend(3u32.to_be_bytes());
        data.extend(b"wav");
        data.extend(b"g<i>second</i>\0");
        assert_eq!(render(&data, None), "first\nsecond");
        assert_eq!(render(b"x\0", Some("tm")), "[x]");
    }
}
