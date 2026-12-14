//! StarDict dictionaries built in the test, installs from archives, and the
//! online parsers on fixture responses.

use std::cmp::Ordering;
use std::io::Write;
use std::path::{Path, PathBuf};

use colophon_dict::{
    Dictionary, Entry, Error, Library, install, install_all, parse_wikipedia, parse_wiktionary,
    wikipedia_url, wiktionary_url,
};
use flate2::write::GzEncoder;
use flate2::{Compress, Compression, Crc, FlushCompress};

const WORDS: &[(&str, &str)] = &[
    ("apple", "A fruit."),
    ("Apple", "A company."),
    ("café", "A coffee shop."),
    ("casa", "Edificio para habitar."),
    ("cat", "A small feline."),
    ("flor", "Planta."),
    ("happy", "Feeling joy."),
    ("run", "To move fast.\nAlso: to manage."),
    ("study", "To learn."),
    ("niño", "Child."),
    ("rápido", "Fast."),
    ("luz", "Light."),
    ("ice cream", "Frozen dessert."),
];

const SYNONYMS: &[(&str, &str)] = &[("ran", "run"), ("kitty", "cat")];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DictFile {
    Plain,
    /// `.dict.dz` that is plain gzip, without a chunk table.
    Gzip,
    /// `.dict.dz` in dictzip format, with tiny chunks.
    DictZip,
}

fn stardict_cmp(a: &str, b: &str) -> Ordering {
    let lower = |s: &str| s.bytes().map(|b| b.to_ascii_lowercase()).collect::<Vec<_>>();
    lower(a).cmp(&lower(b)).then_with(|| a.cmp(b))
}

struct Spec<'a> {
    stem: &'a str,
    name: &'a str,
    types: Option<&'a str>,
    words: &'a [(&'a str, &'a str)],
    synonyms: &'a [(&'a str, &'a str)],
    dict: DictFile,
    idx_gz: bool,
}

impl Default for Spec<'_> {
    fn default() -> Self {
        Spec {
            stem: "test",
            name: "Test Dictionary",
            types: Some("m"),
            words: WORDS,
            synonyms: SYNONYMS,
            dict: DictFile::Plain,
            idx_gz: false,
        }
    }
}

/// Writes a StarDict dictionary into `dir` and returns its `.ifo` path.
fn write_dict(dir: &Path, spec: &Spec<'_>) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let mut words: Vec<(&str, &str)> = spec.words.to_vec();
    words.sort_by(|a, b| stardict_cmp(a.0, b.0));

    let mut dict = Vec::new();
    let mut idx = Vec::new();
    for (word, definition) in &words {
        idx.extend_from_slice(word.as_bytes());
        idx.push(0);
        idx.extend((dict.len() as u32).to_be_bytes());
        idx.extend((definition.len() as u32).to_be_bytes());
        dict.extend_from_slice(definition.as_bytes());
    }
    let mut syns: Vec<(&str, &str)> = spec.synonyms.to_vec();
    syns.sort_by(|a, b| stardict_cmp(a.0, b.0));
    let mut syn = Vec::new();
    for (word, target) in &syns {
        let index = words.iter().position(|(w, _)| w == target).unwrap() as u32;
        syn.extend_from_slice(word.as_bytes());
        syn.push(0);
        syn.extend(index.to_be_bytes());
    }

    let stem = spec.stem;
    let mut ifo = format!(
        "StarDict's dict ifo file\nversion=2.4.2\nbookname={}\nwordcount={}\nsynwordcount={}\nidxfilesize={}\n",
        spec.name,
        words.len(),
        syns.len(),
        idx.len()
    );
    if let Some(types) = spec.types {
        ifo.push_str(&format!("sametypesequence={types}\n"));
    }
    std::fs::write(dir.join(format!("{stem}.ifo")), ifo).unwrap();
    if spec.idx_gz {
        std::fs::write(dir.join(format!("{stem}.idx.gz")), gzip(&idx)).unwrap();
    } else {
        std::fs::write(dir.join(format!("{stem}.idx")), idx).unwrap();
    }
    if !syns.is_empty() {
        std::fs::write(dir.join(format!("{stem}.syn")), syn).unwrap();
    }
    match spec.dict {
        DictFile::Plain => std::fs::write(dir.join(format!("{stem}.dict")), dict).unwrap(),
        DictFile::Gzip => std::fs::write(dir.join(format!("{stem}.dict.dz")), gzip(&dict)).unwrap(),
        DictFile::DictZip => std::fs::write(dir.join(format!("{stem}.dict.dz")), dictzip(&dict, 16)).unwrap(),
    }
    dir.join(format!("{stem}.ifo"))
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(data).unwrap();
    gz.finish().unwrap()
}

/// Dictzip: gzip with an "RA" extra field listing independently deflated chunks.
fn dictzip(data: &[u8], chunk_len: usize) -> Vec<u8> {
    let mut deflate = Compress::new(Compression::best(), false);
    let mut body = Vec::new();
    let mut sizes = Vec::new();
    let chunks: Vec<&[u8]> = data.chunks(chunk_len).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        let flush = if i + 1 == chunks.len() { FlushCompress::Finish } else { FlushCompress::Full };
        let before = deflate.total_out();
        let mut out = Vec::with_capacity(chunk.len() + 64);
        deflate.compress_vec(chunk, &mut out, flush).unwrap();
        sizes.push((deflate.total_out() - before) as u16);
        body.extend(out);
    }
    let mut ra = Vec::new();
    ra.extend(1u16.to_le_bytes());
    ra.extend((chunk_len as u16).to_le_bytes());
    ra.extend((sizes.len() as u16).to_le_bytes());
    sizes.iter().for_each(|s| ra.extend(s.to_le_bytes()));
    let mut out = vec![0x1f, 0x8b, 8, 0x04, 0, 0, 0, 0, 2, 3];
    out.extend(((ra.len() + 4) as u16).to_le_bytes());
    out.extend(b"RA");
    out.extend((ra.len() as u16).to_le_bytes());
    out.extend(ra);
    out.extend(body);
    let mut crc = Crc::new();
    crc.update(data);
    out.extend(crc.sum().to_le_bytes());
    out.extend((data.len() as u32).to_le_bytes());
    out
}

fn headwords(entries: &[Entry]) -> Vec<&str> {
    entries.iter().map(|e| e.headword.as_str()).collect()
}

fn check_lookups(dict: &Dictionary) {
    assert_eq!(dict.name(), "Test Dictionary");
    assert_eq!(dict.word_count(), WORDS.len());

    // Exact match first, then the other case.
    let apple = dict.lookup("apple");
    assert_eq!(headwords(&apple), ["apple", "Apple"]);
    assert_eq!(apple[0].definition, "A fruit.");
    assert_eq!(headwords(&dict.lookup("Apple")), ["Apple", "apple"]);
    let upper_entries = dict.lookup("APPLE");
    let mut upper = headwords(&upper_entries);
    upper.sort();
    assert_eq!(upper, ["Apple", "apple"]);

    // Accents only as a fallback.
    assert_eq!(headwords(&dict.lookup("cafe")), ["café"]);
    assert_eq!(headwords(&dict.lookup("CAFÉ")), ["café"]);
    assert_eq!(headwords(&dict.lookup("nino")), ["niño"]);

    // Inflections.
    for (word, base) in [
        ("running", "run"),
        ("casas", "casa"),
        ("flores", "flor"),
        ("cats", "cat"),
        ("studies", "study"),
        ("studied", "study"),
        ("happier", "happy"),
        ("rápidamente", "rápido"),
        ("luces", "luz"),
        ("Apples", "apple"),
    ] {
        assert_eq!(headwords(&dict.lookup(word)).first(), Some(&base), "{word}");
    }

    // Synonyms point at their entry.
    let ran = dict.lookup("ran");
    assert_eq!(headwords(&ran), ["run"]);
    assert_eq!(ran[0].definition, "To move fast.\nAlso: to manage.");
    assert_eq!(headwords(&dict.lookup("Kitty")), ["cat"]);

    // Punctuation around a selected word, and phrases.
    assert_eq!(headwords(&dict.lookup("“apple,”")), ["apple", "Apple"]);
    assert_eq!(headwords(&dict.lookup(" ice cream ")), ["ice cream"]);
    assert!(dict.lookup("zzz").is_empty());
    assert!(dict.lookup("").is_empty());

    // Suggestions, synonyms included, in dictionary order.
    assert_eq!(dict.suggest("ca", 10), ["café", "casa", "cat"]);
    assert_eq!(dict.suggest("CA", 2), ["café", "casa"]);
    assert_eq!(dict.suggest("r", 10), ["ran", "run", "rápido"]);
    assert_eq!(dict.suggest("ap", 10), ["Apple", "apple"]);
    assert!(dict.suggest("q", 10).is_empty());
}

#[test]
fn lookups_on_plain_gzip_and_dictzip_data() {
    let dir = tempfile::tempdir().unwrap();
    for (i, dict) in [DictFile::Plain, DictFile::Gzip, DictFile::DictZip].into_iter().enumerate() {
        let ifo =
            write_dict(&dir.path().join(format!("d{i}")), &Spec { dict, idx_gz: i == 1, ..Spec::default() });
        check_lookups(&Dictionary::open(&ifo).unwrap_or_else(|e| panic!("{dict:?}: {e}")));
    }
}

#[test]
fn definitions_from_markup() {
    let dir = tempfile::tempdir().unwrap();
    let words = [
        ("casa", "<b>casa</b> <i>f.</i><br>Edificio para habitar.<ol><li>Hogar</li><li>Familia</li></ol>"),
        ("perro", "<p>Mamífero &amp; amigo.</p>"),
    ];
    let ifo =
        write_dict(dir.path(), &Spec { types: Some("h"), words: &words, synonyms: &[], ..Spec::default() });
    let dict = Dictionary::open(ifo).unwrap();
    assert_eq!(dict.lookup("casa")[0].definition, "casa f.\nEdificio para habitar.\n1. Hogar\n2. Familia");
    assert_eq!(dict.lookup("perro")[0].definition, "Mamífero & amigo.");

    let words = [("run", "rʌn\0<k>run</k>\n<abr>v.</abr> to move fast\n<ex>I run daily</ex>")];
    let dir = tempfile::tempdir().unwrap();
    let ifo =
        write_dict(dir.path(), &Spec { types: Some("tx"), words: &words, synonyms: &[], ..Spec::default() });
    let dict = Dictionary::open(ifo).unwrap();
    assert_eq!(dict.lookup("run")[0].definition, "[rʌn]\nrun\nv. to move fast\nI run daily");
}

#[test]
fn missing_files_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let ifo = write_dict(dir.path(), &Spec::default());
    std::fs::remove_file(dir.path().join("test.dict")).unwrap();
    assert!(matches!(Dictionary::open(&ifo), Err(Error::NotFound(_))));
    std::fs::write(&ifo, "not an ifo").unwrap();
    assert!(matches!(Dictionary::open(&ifo), Err(Error::Invalid(_))));
}

/// The test dictionary's files, as (path inside the archive, bytes).
fn dict_files(prefix: &str, dict: DictFile) -> Vec<(String, Vec<u8>)> {
    let dir = tempfile::tempdir().unwrap();
    write_dict(dir.path(), &Spec { dict, ..Spec::default() });
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| {
            (format!("{prefix}{}", p.file_name().unwrap().to_str().unwrap()), std::fs::read(&p).unwrap())
        })
        .collect();
    files.push((format!("{prefix}README.txt"), b"not a dictionary file".to_vec()));
    files.sort();
    files
}

fn tar_bytes(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    for (name, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, name, bytes.as_slice()).unwrap();
    }
    tar.into_inner().unwrap()
}

fn check_installed(installed: &colophon_dict::Installed, dest: &Path) {
    assert_eq!(installed.name, "Test Dictionary");
    assert_eq!(installed.word_count, WORDS.len());
    assert_eq!(installed.dir, dest.join("Test_Dictionary"));
    let ifo = installed.dir.join("test.ifo");
    check_lookups(&Dictionary::open(ifo).unwrap());
    // Only the dictionary's own files are kept, and no staging folder is left.
    assert!(!installed.dir.join("README.txt").exists());
    let leftovers: Vec<_> = std::fs::read_dir(dest)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| n.to_str().unwrap().starts_with('.'))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn install_from_zip_and_tarballs() {
    let work = tempfile::tempdir().unwrap();
    let dest = work.path().join("dictionaries");

    // A zip with the dictionary in a subfolder.
    let zip_path = work.path().join("dict.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
    for (name, bytes) in dict_files("stardict-test-2.4.2/", DictFile::DictZip) {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap();
    check_installed(&install(&zip_path, &dest).unwrap(), &dest);

    // Installing again replaces it.
    check_installed(&install(&zip_path, &dest).unwrap(), &dest);

    let tar = tar_bytes(&dict_files("a/b/", DictFile::Plain));
    let tgz = work.path().join("dict.tar.gz");
    std::fs::write(&tgz, gzip(&tar)).unwrap();
    check_installed(&install(&tgz, &dest).unwrap(), &dest);

    let tbz = work.path().join("dict.tar.bz2");
    let mut bz = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::default());
    bz.write_all(&tar).unwrap();
    std::fs::write(&tbz, bz.finish().unwrap()).unwrap();
    check_installed(&install(&tbz, &dest).unwrap(), &dest);

    let txz = work.path().join("dict.tar.xz");
    let mut xz = lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
    xz.write_all(&tar).unwrap();
    std::fs::write(&txz, xz.finish().unwrap()).unwrap();
    check_installed(&install(&txz, &dest).unwrap(), &dest);

    let plain_tar = work.path().join("dict.tar");
    std::fs::write(&plain_tar, &tar).unwrap();
    check_installed(&install(&plain_tar, &dest).unwrap(), &dest);
}

#[test]
fn install_from_folder_or_ifo() {
    let work = tempfile::tempdir().unwrap();
    let source = work.path().join("source");
    let ifo = write_dict(&source, &Spec::default());
    std::fs::write(source.join("other.txt"), "x").unwrap();
    let dest = work.path().join("dest");
    check_installed(&install(&source, &dest).unwrap(), &dest);
    check_installed(&install(&ifo, &dest).unwrap(), &dest);
    // The source is copied, not moved.
    assert!(ifo.exists());
}

#[test]
fn install_errors_and_several_dictionaries() {
    let work = tempfile::tempdir().unwrap();
    let dest = work.path().join("dest");

    let junk = work.path().join("junk.rar");
    std::fs::write(&junk, b"Rar!\x1A\x07\x00 something").unwrap();
    assert!(matches!(install(&junk, &dest), Err(Error::Unsupported(_))));

    let empty = work.path().join("empty.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&empty).unwrap());
    zip.start_file("readme.txt", zip::write::SimpleFileOptions::default()).unwrap();
    zip.finish().unwrap();
    assert!(matches!(install(&empty, &dest), Err(Error::NotFound(_))));

    // Two dictionaries in one archive go to two folders.
    let source = work.path().join("bundle");
    write_dict(&source.join("en"), &Spec { stem: "en", name: "English", ..Spec::default() });
    write_dict(&source.join("es"), &Spec { stem: "es", name: "Español", ..Spec::default() });
    // A broken one among them is skipped.
    std::fs::create_dir_all(source.join("broken")).unwrap();
    std::fs::write(source.join("broken/broken.ifo"), "StarDict's dict ifo file\nbookname=Broken\n").unwrap();
    let mut all = install_all(&source, &dest).unwrap();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(all.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["English", "Español"]);
    assert!(all.iter().all(|i| i.dir.parent() == Some(dest.as_path())));
}

#[test]
fn library_puts_the_hinted_language_first() {
    let dir = tempfile::tempdir().unwrap();
    let english = [("casa", "A house (Spanish loanword)."), ("house", "A building.")];
    let spanish = [("casa", "Edificio para habitar.")];
    write_dict(
        &dir.path().join("a"),
        &Spec { stem: "en", name: "English Dictionary", words: &english, synonyms: &[], ..Spec::default() },
    );
    write_dict(
        &dir.path().join("b"),
        &Spec {
            stem: "es",
            name: "Diccionario de español",
            words: &spanish,
            synonyms: &[],
            ..Spec::default()
        },
    );
    std::fs::create_dir_all(dir.path().join("broken")).unwrap();
    std::fs::write(dir.path().join("broken/x.ifo"), "garbage").unwrap();

    let library = Library::scan(dir.path()).unwrap();
    assert_eq!(library.dictionaries().len(), 2);
    let names = |hint| -> Vec<String> {
        library.lookup("casa", hint).into_iter().map(|r| r.dictionary).collect::<Vec<_>>()
    };
    assert_eq!(names(Some("es")), ["Diccionario de español", "English Dictionary"]);
    assert_eq!(names(Some("en-US")), ["English Dictionary", "Diccionario de español"]);
    let house = library.lookup("houses", None);
    assert_eq!(house.len(), 1);
    assert_eq!(house[0].entries[0].headword, "house");
    assert!(Library::scan(dir.path().join("missing")).unwrap().dictionaries().is_empty());
    let spanish = &library.dictionaries()[0];
    assert_eq!(spanish.name(), "Diccionario de español");
    assert!(spanish.matches_language("es") && spanish.matches_language("ES_es"));
    assert!(!spanish.matches_language("en") && !spanish.matches_language(""));
}

// Online parsers.

const WIKTIONARY: &str = r#"{
  "es": [
    {
      "partOfSpeech": "Noun",
      "language": "Spanish",
      "definitions": [
        {
          "definition": "<a rel=\"mw:WikiLink\" href=\"/wiki/house\" title=\"house\">house</a>, <a href=\"/wiki/home\">home</a>",
          "parsedExamples": [{"example": "Mi <b>casa</b> es tu casa.", "translation": "My house is your house."}],
          "examples": []
        },
        {"definition": ""}
      ]
    }
  ],
  "en": [
    {
      "partOfSpeech": "Noun",
      "language": "English",
      "definitions": [
        {
          "definition": "A <i>house</i>&#160;in Spanish-speaking places.<ol><li>Sub-sense</li></ol>",
          "examples": ["We stayed at the <b>casa</b>."]
        }
      ]
    },
    {
      "partOfSpeech": "Verb",
      "language": "English",
      "definitions": [{"definition": "To <span class=\"x\">shelter</span>."}]
    }
  ]
}"#;

#[test]
fn wiktionary() {
    assert_eq!(wiktionary_url("en", "casa"), "https://en.wiktionary.org/api/rest_v1/page/definition/casa");
    assert_eq!(
        wiktionary_url("fr", "œuvre d'art"),
        "https://fr.wiktionary.org/api/rest_v1/page/definition/%C5%93uvre_d%27art"
    );

    let all = parse_wiktionary(WIKTIONARY, None);
    assert_eq!(all.len(), 3);
    // The response's language order is kept.
    assert_eq!(all[0].language, "Spanish");
    assert_eq!(all[0].part_of_speech, "Noun");
    assert_eq!(all[0].definition, "house, home");
    assert_eq!(all[0].examples, ["Mi casa es tu casa."]);
    assert_eq!(all[1].definition, "A house in Spanish-speaking places.\n1. Sub-sense");
    assert_eq!(all[1].examples, ["We stayed at the casa."]);
    assert_eq!((all[2].part_of_speech.as_str(), all[2].definition.as_str()), ("Verb", "To shelter."));

    let english = parse_wiktionary(WIKTIONARY, Some("en"));
    assert_eq!(english.len(), 2);
    assert!(english.iter().all(|s| s.language == "English"));
    assert_eq!(parse_wiktionary(WIKTIONARY, Some("Spanish")).len(), 1);
    assert_eq!(parse_wiktionary(WIKTIONARY, Some("es-ES")).len(), 1);
    assert!(parse_wiktionary(WIKTIONARY, Some("de")).is_empty());
    assert!(parse_wiktionary("not json", None).is_empty());
    assert!(parse_wiktionary(r#"{"title": "Not found."}"#, None).is_empty());
}

#[test]
fn wikipedia() {
    assert_eq!(
        wikipedia_url("es", "Gabriel García Márquez"),
        "https://es.wikipedia.org/api/rest_v1/page/summary/Gabriel_Garc%C3%ADa_M%C3%A1rquez"
    );

    let standard = r#"{
      "type": "standard",
      "title": "Paris",
      "displaytitle": "<span class=\"mw-page-title-main\">Paris</span>",
      "titles": {"canonical": "Paris", "normalized": "Paris"},
      "description": "Capital of France",
      "extract": "Paris is the capital and largest city of France.",
      "extract_html": "<p><b>Paris</b> is the capital and largest city of France.</p>",
      "content_urls": {
        "desktop": {"page": "https://en.wikipedia.org/wiki/Paris"},
        "mobile": {"page": "https://en.m.wikipedia.org/wiki/Paris"}
      }
    }"#;
    let summary = parse_wikipedia(standard).unwrap();
    assert_eq!(summary.title, "Paris");
    assert_eq!(summary.description.as_deref(), Some("Capital of France"));
    assert_eq!(summary.extract, "Paris is the capital and largest city of France.");
    assert_eq!(summary.page_url.as_deref(), Some("https://en.wikipedia.org/wiki/Paris"));
    assert!(!summary.is_disambiguation);

    let disambiguation = r#"{
      "type": "disambiguation",
      "title": "Mercury",
      "extract": "Mercury commonly refers to:",
      "content_urls": {"desktop": {"page": "https://en.wikipedia.org/wiki/Mercury"}}
    }"#;
    let summary = parse_wikipedia(disambiguation).unwrap();
    assert!(summary.is_disambiguation);
    assert_eq!(summary.description, None);

    let not_found = r#"{
      "type": "https://mediawiki.org/wiki/HyperSwitch/errors/not_found",
      "title": "Not found.",
      "method": "get",
      "detail": "Page or revision not found.",
      "uri": "/en.wikipedia.org/v1/page/summary/Nonexistent_page_xyz"
    }"#;
    assert_eq!(parse_wikipedia(not_found), None);
    assert_eq!(parse_wikipedia("<html>"), None);
}
