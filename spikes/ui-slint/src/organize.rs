//! How the reader organizes their library, apart from the books themselves:
//! collections, tags and favorites; titles, authors and covers they changed;
//! the books Connect leaves alone; and the name Connect knows a book by.
//!
//! A cover the reader chose is the thumbnails' (`own-<key>` in `covers/`).
//!
//! It lives in `shelves.json` in the data folder, by each book's key, so it
//! follows a book wherever it sits in the library. The EPUB files are never
//! changed: what the reader edits shows over what the file says.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A collection: a name, and its books in the order they were put in.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub name: String,
    pub books: Vec<String>,
}

/// The name Connect knows a book by, when the file's own isn't the one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Known {
    pub title: String,
    pub author: String,
    /// Open Library's work, "/works/OL…W", when the reader picked one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<u64>,
}

/// What the reader set for one book. Empty fields keep the file's own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub favorite: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Connect neither sends nor takes this book's progress.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unsynced: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Where the file was imported from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub known: Option<Known>,
}

impl Notes {
    fn is_empty(&self) -> bool {
        *self == Notes::default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shelves {
    pub collections: Vec<Collection>,
    pub books: BTreeMap<String, Notes>,
    /// The library's order: 0 last added, 1 last read, 2 title, 3 author,
    /// 4 progress.
    pub sort: i32,
}

impl Shelves {
    pub fn read(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                log::error!("{}: {e}", path.display());
                Shelves::default()
            }),
            Err(_) => Shelves::default(),
        }
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        // Written whole or not at all.
        let partial = path.with_extension("part");
        fs::write(&partial, text)?;
        fs::rename(partial, path)
    }

    pub fn notes(&self, key: &str) -> Notes {
        self.books.get(key).cloned().unwrap_or_default()
    }

    /// Changes the notes of `key`, dropping them when nothing is left.
    pub fn edit(&mut self, key: &str, change: impl FnOnce(&mut Notes)) {
        let notes = self.books.entry(key.to_string()).or_default();
        change(notes);
        if notes.is_empty() {
            self.books.remove(key);
        }
    }

    /// Every tag in use, with how many books have it, by name.
    pub fn tags(&self) -> Vec<(String, usize)> {
        let mut counts: BTreeMap<String, (String, usize)> = BTreeMap::new();
        for notes in self.books.values() {
            for tag in &notes.tags {
                let entry = counts.entry(tag.to_lowercase()).or_insert_with(|| (tag.clone(), 0));
                entry.1 += 1;
            }
        }
        counts.into_values().collect()
    }

    pub fn add_tag(&mut self, key: &str, tag: &str) {
        let tag = clean(tag);
        if tag.is_empty() {
            return;
        }
        // The name as the library already writes it, if it has it.
        let tag = self
            .tags()
            .into_iter()
            .map(|(t, _)| t)
            .find(|t| t.to_lowercase() == tag.to_lowercase())
            .unwrap_or(tag);
        self.edit(key, |n| {
            if !n.tags.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
                n.tags.push(tag);
            }
        });
    }

    pub fn remove_tag(&mut self, key: &str, tag: &str) {
        self.edit(key, |n| n.tags.retain(|t| !t.eq_ignore_ascii_case(tag)));
    }

    pub fn in_collection(&self, index: usize, key: &str) -> bool {
        self.collections.get(index).is_some_and(|c| c.books.iter().any(|k| k == key))
    }

    pub fn toggle_collection(&mut self, index: usize, key: &str) {
        if let Some(c) = self.collections.get_mut(index) {
            if let Some(at) = c.books.iter().position(|k| k == key) {
                c.books.remove(at);
            } else {
                c.books.push(key.to_string());
            }
        }
    }

    /// A new collection, or the one of that name: its index.
    pub fn create_collection(&mut self, name: &str) -> Option<usize> {
        let name = clean(name);
        if name.is_empty() {
            return None;
        }
        if let Some(at) = self.collections.iter().position(|c| c.name.to_lowercase() == name.to_lowercase()) {
            return Some(at);
        }
        self.collections.push(Collection { name, books: Vec::new() });
        Some(self.collections.len() - 1)
    }

    pub fn rename_collection(&mut self, index: usize, name: &str) {
        let name = clean(name);
        if let Some(c) = self.collections.get_mut(index)
            && !name.is_empty()
        {
            c.name = name;
        }
    }

    pub fn delete_collection(&mut self, index: usize) {
        if index < self.collections.len() {
            self.collections.remove(index);
        }
    }

    /// The book with `key` left the library: nothing of it stays.
    pub fn forget(&mut self, key: &str) {
        self.books.remove(key);
        for c in &mut self.collections {
            c.books.retain(|k| k != key);
        }
    }

    /// The names of the collections that hold `key`.
    pub fn collections_of(&self, key: &str) -> Vec<String> {
        self.collections.iter().filter(|c| c.books.iter().any(|k| k == key)).map(|c| c.name.clone()).collect()
    }

    /// The tags of the books, lowercased, for filtering.
    pub fn tag_set(&self, key: &str) -> BTreeSet<String> {
        self.books.get(key).map(|n| n.tags.iter().map(|t| t.to_lowercase()).collect()).unwrap_or_default()
    }
}

/// One line, without the spaces around it, and not too long.
fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_collections_and_round_trip() {
        let mut shelves = Shelves::default();
        shelves.add_tag("a", "  Light   novel ");
        shelves.add_tag("b", "light NOVEL");
        shelves.add_tag("b", "Fantasy");
        assert_eq!(shelves.notes("b").tags, vec!["Light novel", "Fantasy"], "the library's spelling");
        assert_eq!(shelves.tags(), vec![("Fantasy".to_string(), 1), ("Light novel".to_string(), 2)]);

        let fav = shelves.create_collection("Favorites of 2026").unwrap();
        assert_eq!(shelves.create_collection("favorites OF 2026"), Some(fav));
        shelves.toggle_collection(fav, "a");
        assert!(shelves.in_collection(fav, "a"));
        assert_eq!(shelves.collections_of("a"), vec!["Favorites of 2026"]);

        shelves.edit("c", |n| n.favorite = true);
        shelves.edit("c", |n| n.favorite = false);
        assert!(!shelves.books.contains_key("c"), "nothing left, no entry");

        let path = std::env::temp_dir().join(format!("colophon-shelves-{}.json", std::process::id()));
        shelves.write(&path).unwrap();
        assert_eq!(Shelves::read(&path), shelves);
        let _ = fs::remove_file(&path);

        shelves.forget("a");
        assert!(!shelves.in_collection(fav, "a"));
        shelves.remove_tag("b", "fantasy");
        assert_eq!(shelves.notes("b").tags, vec!["Light novel"]);
    }
}
