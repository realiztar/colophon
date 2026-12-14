//! Social DRM: the marks some shops put in the DRM-free books they sell, so
//! that a copy shared around can be traced to whoever bought it. A
//! watermarked book opens like any other; this only tells what the marks
//! say. Nothing here removes or changes a mark.
//!
//! What counts as a trace:
//! - files of the container named after a watermark or a watermarking
//!   service (`META-INF/watermark.xml`, `OEBPS/booxtream.xhtml`…);
//! - package `<meta>`s of a watermarking service, or naming a buyer, an
//!   order or a watermark, and a `dc:rights` that says whom the copy was
//!   sold or licensed to;
//! - in the content documents: the `Adept.resource` `<meta>`s Adobe
//!   Content Server leaves, comments and hidden elements that name a
//!   watermark, a buyer or an order, and visible lines that name the buyer
//!   with an email or an order ("This e-book is licensed to Jane Roe,
//!   jane@example.com").
//!
//! It reads text only, with no layout, so it is cheap even for long books.

use roxmltree::Node;

use crate::book::{Book, decode_text};
use crate::cfi::roxml;
use crate::features::start_tags;

/// What a book's watermark says, as far as it can be read. Each field is
/// as the book writes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Watermark {
    /// The service that made it, when the book names it ("BooXtream",
    /// "Adobe Content Server").
    pub service: Option<String>,
    /// Who bought the copy.
    pub buyer: Option<String>,
    pub email: Option<String>,
    /// When it was sold, as written ("2024-03-01", "12.05.2023").
    pub date: Option<String>,
    /// The order or transaction it came from.
    pub transaction: Option<String>,
    /// The files that carry a trace, by their path in the container
    /// without the leading `/`.
    pub found_in: Vec<String>,
}

impl Book {
    /// The traces of a watermark in the book, or `None` when it has none.
    /// Reads the container's file names, the package and every content
    /// document once; nothing is changed.
    pub fn watermark(&self) -> Option<Watermark> {
        let mut found = Found::default();
        let names = self.container_names();
        for name in &names {
            scan_name(self, name, &mut found);
        }
        scan_package(self, &mut found);
        let named = |path: &str| has_mark_word(&fold(path.trim_start_matches('/')));
        let mut documents: Vec<String> = self
            .spine()
            .iter()
            .filter(|item| item.media_type.contains("html"))
            .map(|item| item.path.clone())
            .collect();
        // A page named after a watermark, outside the reading order.
        for name in &names {
            let path = format!("/{name}");
            let html = name.ends_with(".xhtml") || name.ends_with(".html") || name.ends_with(".htm");
            if html && named(&path) && !documents.contains(&path) {
                documents.push(path);
            }
        }
        for path in documents {
            match self.resource(&path) {
                Ok(bytes) => scan_document(&path, &decode_text(bytes), named(&path), &mut found),
                Err(e) => log::warn!("unreadable document: {e}"),
            }
        }
        (!found.mark.found_in.is_empty()).then_some(found.mark)
    }
}

/// The traces found so far.
#[derive(Default)]
struct Found {
    mark: Watermark,
}

impl Found {
    /// A trace in `path`, with what it says.
    fn trace(&mut self, path: &str, fields: Fields) {
        let path = path.trim_start_matches('/').to_string();
        if !self.mark.found_in.contains(&path) {
            self.mark.found_in.push(path);
        }
        let mark = &mut self.mark;
        for (slot, value) in [
            (&mut mark.service, fields.service),
            (&mut mark.buyer, fields.buyer),
            (&mut mark.email, fields.email),
            (&mut mark.date, fields.date),
            (&mut mark.transaction, fields.transaction),
        ] {
            if slot.is_none() {
                *slot = value;
            }
        }
    }
}

/// What one trace says.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Fields {
    service: Option<String>,
    buyer: Option<String>,
    email: Option<String>,
    date: Option<String>,
    transaction: Option<String>,
}

impl Fields {
    /// It names someone or something that was sold: not only a word.
    fn says_something(&self) -> bool {
        self.buyer.is_some() || self.email.is_some() || self.transaction.is_some()
    }

    fn or(mut self, other: Fields) -> Fields {
        self.service = self.service.or(other.service);
        self.buyer = self.buyer.or(other.buyer);
        self.email = self.email.or(other.email);
        self.date = self.date.or(other.date);
        self.transaction = self.transaction.or(other.transaction);
        self
    }
}

/// Words that name a watermark, or a service that makes them, folded.
const MARK_WORDS: &[&str] = &[
    "watermark",
    "booxtream",
    "wasserzeichen",
    "filigrane",
    "watermerk",
    "marca de agua",
    "marca d'água",
    "ex libris",
    "exlibris",
    "ex-libris",
    "ex_libris",
];

/// Services that make watermarks: a word of theirs, and their name.
const SERVICES: &[(&str, &str)] = &[("booxtream", "BooXtream"), ("digimarc", "Digimarc")];

/// What comes before the buyer's name, folded.
const BUYER_PHRASES: &[&str] = &[
    "licensed to",
    "licenced to",
    "license holder:",
    "purchased by",
    "bought by",
    "sold to",
    "personalized for",
    "personalised for",
    "this copy belongs to",
    "this ebook belongs to",
    "this e-book belongs to",
    "this book belongs to",
    "registered to",
    "ex libris",
    "buyer:",
    "customer:",
    "purchaser:",
    "licensee:",
    "licenciado a",
    "licenciado para",
    "comprado por",
    "adquirido por",
    "este ejemplar pertenece a",
    "este libro pertenece a",
    "este ebook pertenece a",
    "comprador:",
    "cliente:",
    "lizenziert für",
    "lizenziert an",
    "gekauft von",
    "erworben von",
    "personalisiert für",
    "käufer:",
    "kunde:",
    "acheté par",
    "achete par",
    "licence accordée à",
    "acheteur:",
    "acquistato da",
    "concesso in licenza a",
    "gekocht door",
    "gelicentieerd aan",
];

/// What comes before an order or transaction number, folded.
const ORDER_LABELS: &[&str] = &[
    "transaction id",
    "transaction",
    "transaktion",
    "transacción",
    "transaccion",
    "order number",
    "order id",
    "order",
    "purchase id",
    "download id",
    "bestellnummer",
    "auftragsnummer",
    "bestellung",
    "número de pedido",
    "numero de pedido",
    "pedido",
    "commande",
    "ordine",
    "bestelnummer",
];

/// Files every EPUB may have in `META-INF`.
const STANDARD_META_INF: &[&str] = &[
    "container.xml",
    "encryption.xml",
    "manifest.xml",
    "metadata.xml",
    "rights.xml",
    "signatures.xml",
    "com.apple.ibooks.display-options.xml",
    "calibre_bookmarks.txt",
];

/// Lowercase, keeping every character where it was (byte offsets stay).
fn fold(text: &str) -> String {
    text.chars()
        .map(|c| {
            let mut lower = c.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(l), None) if l.len_utf8() == c.len_utf8() => l,
                _ => c,
            }
        })
        .collect()
}

fn has_mark_word(folded: &str) -> bool {
    MARK_WORDS.iter().any(|w| folded.contains(w))
}

fn service_in(folded: &str) -> Option<String> {
    SERVICES.iter().find(|(word, _)| folded.contains(word)).map(|(_, name)| (*name).to_string())
}

/// A file of the container: named after a watermark or its service, or an
/// unusual `META-INF` file that says what was sold.
fn scan_name(book: &Book, name: &str, found: &mut Found) {
    let folded = fold(name);
    let meta_inf = folded.strip_prefix("meta-inf/");
    if meta_inf.is_some_and(|file| STANDARD_META_INF.contains(&file)) {
        return;
    }
    let service = service_in(&folded);
    let marked = service.is_some()
        || (meta_inf.is_some()
            && (has_mark_word(&folded)
                || ["buyer", "customer", "transaction", "order"].iter().any(|w| folded.contains(w))));
    if !marked {
        return;
    }
    // Content documents are read with the others.
    let document = [".xhtml", ".html", ".htm"].iter().any(|e| folded.ends_with(e));
    let mut fields = Fields { service, ..Fields::default() };
    if meta_inf.is_some() && !document {
        match book.resource(&format!("/{name}")) {
            Ok(bytes) => fields = fields.or(fields_of_file(&decode_text(bytes))),
            Err(e) => log::warn!("unreadable {name}: {e}"),
        }
    }
    // Pictures and fonts named so are not marks: only their service is.
    if meta_inf.is_some() || fields.service.is_some() {
        found.trace(name, fields);
    }
}

/// A file that holds a watermark: XML as `name: value` lines, or text.
fn fields_of_file(source: &str) -> Fields {
    let Ok(doc) = roxmltree::Document::parse_with_options(source, roxml::parsing_options()) else {
        return fields(source);
    };
    let mut lines = String::new();
    for node in doc.descendants().filter(Node::is_element) {
        for attribute in node.attributes() {
            lines.push_str(&format!("{}: {}\n", attribute.name(), attribute.value()));
        }
        let text: String = node.children().filter(Node::is_text).filter_map(|t| t.text()).collect();
        let text = collapse(&text);
        if !text.is_empty() {
            lines.push_str(&format!("{}: {text}\n", node.tag_name().name()));
        }
    }
    let mut out = Fields::default();
    for line in lines.lines() {
        if let Some((label, value)) = line.split_once(": ") {
            out = out.or(labeled(label, value));
        }
    }
    out.or(fields(&lines))
}

/// A field by its label (a `<meta>`'s name, an element's), from its value.
fn labeled(label: &str, value: &str) -> Fields {
    let label = fold(label);
    let value = collapse(value);
    let mut out =
        Fields { service: service_in(&label).or_else(|| service_in(&fold(&value))), ..Fields::default() };
    if value.is_empty() {
        return out;
    }
    if label.contains("mail") {
        out.email = email(&value);
    } else if ["transaction", "order", "bestell", "pedido", "commande"].iter().any(|w| label.contains(w)) {
        out.transaction = token(&value);
    } else if label.contains("date") || label.contains("time") || label.contains("datum") {
        out.date = date(&value).or_else(|| (value.chars().count() <= 40).then(|| value.clone()));
    } else if ["buyer", "customer", "purchaser", "licensee", "name", "user", "käufer", "kunde", "comprador"]
        .iter()
        .any(|w| label.contains(w))
        && !value.contains('@')
        && value.chars().count() <= 60
    {
        out.buyer = Some(value);
    } else {
        out = out.or(fields(&value));
    }
    out
}

/// The package: its `<meta>`s, `dc:rights`, any mention of a service, and
/// its comments.
fn scan_package(book: &Book, found: &mut Found) {
    let location = book.epub().package().location();
    let path = location.decode().into_owned();
    let Ok(bytes) = book.epub().read_resource_bytes(location.as_str()) else { return };
    let source = decode_text(bytes);
    scan_comments(&path, &source, found);
    let Ok(doc) = roxmltree::Document::parse_with_options(&source, roxml::parsing_options()) else { return };
    let Some(metadata) = doc.descendants().find(|n| n.has_tag_name_local("metadata")) else { return };
    for node in metadata.descendants().filter(Node::is_element) {
        let text = collapse(node.text().unwrap_or_default());
        let local = node.tag_name().name();
        if local == "meta" {
            let name = node.attribute("name").or_else(|| node.attribute("property")).unwrap_or_default();
            let value = node.attribute("content").map_or(text.clone(), collapse);
            let folded = fold(name);
            let named = has_mark_word(&folded)
                || service_in(&folded).is_some()
                || ["buyer", "customer", "purchaser", "licensee", "transaction", "order"]
                    .iter()
                    .any(|w| folded.contains(w));
            if named || service_in(&fold(&value)).is_some() {
                found.trace(&path, labeled(name, &value));
            }
            continue;
        }
        if text.is_empty() {
            continue;
        }
        let folded = fold(&text);
        if let Some(service) = service_in(&folded) {
            found.trace(&path, Fields { service: Some(service), ..fields(&text) });
        } else if local == "rights" {
            // "This e-book is licensed to Jane Roe": a rights statement
            // that names who bought it.
            let said = fields(&text);
            if said.buyer.is_some() || said.email.is_some() {
                found.trace(&path, said);
            }
        }
    }
}

/// A content document.
fn scan_document(path: &str, source: &str, named: bool, found: &mut Found) {
    let folded = fold(source);
    scan_adept(path, source, &folded, found);
    scan_comments(path, source, found);
    let worth_parsing = named
        || has_mark_word(&folded)
        || folded.contains('@')
        || ["hidden", "display:none", "display: none", "visibility", "font-size:0", "font-size: 0"]
            .iter()
            .any(|w| folded.contains(w))
        || BUYER_PHRASES.iter().any(|p| folded.contains(p));
    if !worth_parsing {
        return;
    }
    let compatible = roxml::xml_compatible(source);
    let Ok(doc) = roxml::parse(&compatible) else {
        log::warn!("watermark: skipping unparseable document {path}");
        return;
    };
    let root = doc.root_element();
    let body = root.children().find(|n| n.has_tag_name_local("body")).unwrap_or(root);
    walk(path, body, named, found);
    let mut text = String::new();
    crate::text::collect(body, false, &mut text);
    // A page named after a watermark (an ex libris page): what it says,
    // its lines read as one.
    if named {
        found.trace(path, fields(&collapse(&text)));
    }
    // Lines everyone sees: the buyer's name with an email or an order, or
    // after the name of a watermark.
    for line in text.lines().map(collapse).filter(|l| !l.is_empty()) {
        let line_folded = fold(&line);
        if !has_mark_word(&line_folded) && !BUYER_PHRASES.iter().any(|p| line_folded.contains(p)) {
            continue;
        }
        let said = fields(&line);
        let names_buyer = said.buyer.is_some() && (named || has_mark_word(&line_folded));
        if said.email.is_some() && (said.buyer.is_some() || said.transaction.is_some()) || names_buyer {
            found.trace(path, said);
        }
    }
}

/// Hidden elements, and those whose class or id names a watermark.
fn walk(path: &str, node: Node<'_, '_>, named: bool, found: &mut Found) {
    for child in node.children().filter(Node::is_element) {
        let classes = fold(&format!(
            "{} {}",
            child.attribute("class").unwrap_or_default(),
            child.attribute("id").unwrap_or_default()
        ));
        let marked_class = has_mark_word(&classes) || service_in(&classes).is_some();
        let hidden = is_hidden(child);
        if hidden || marked_class {
            let mut text = String::new();
            crate::text::collect(child, false, &mut text);
            let text = collapse(&text);
            if !text.is_empty() {
                let folded = fold(&text);
                let said = fields(&text);
                let marked = has_mark_word(&folded) || service_in(&folded).is_some();
                if said.says_something() || (hidden && marked) || (hidden && named) {
                    found.trace(path, said);
                    continue;
                }
            }
        }
        walk(path, child, named, found);
    }
}

/// Hidden with the `hidden` attribute or its style: no display, hidden,
/// no size, or transparent.
fn is_hidden(node: Node<'_, '_>) -> bool {
    let style = fold(node.attribute("style").unwrap_or_default());
    let value = |property: &str| {
        style
            .split(';')
            .filter_map(|declaration| declaration.split_once(':'))
            .find(|(name, _)| name.trim() == property)
            .map(|(_, value)| value.trim().to_string())
    };
    let zero = |value: Option<String>| {
        value.is_some_and(|v| {
            let number: String = v.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
            number.parse::<f32>().is_ok_and(|n| n == 0.0)
        })
    };
    node.has_attribute("hidden")
        || value("display").is_some_and(|v| v.starts_with("none"))
        || value("visibility").is_some_and(|v| v.starts_with("hidden"))
        || zero(value("font-size"))
        || zero(value("opacity"))
}

/// Adobe Content Server's `<meta name="Adept.expected.resource">` (and
/// `Adept.resource`): the sale's resource id, in every document.
fn scan_adept(path: &str, source: &str, folded: &str, found: &mut Found) {
    for (at, name) in start_tags(source) {
        if !name.eq_ignore_ascii_case("meta") {
            continue;
        }
        let Some(end) = folded[at..].find('>') else { continue };
        let tag = &folded[at..at + end];
        if !tag.contains("adept.expected.resource") && !tag.contains("adept.resource") {
            continue;
        }
        let id = attribute(&source[at..at + end], "content");
        found.trace(
            path,
            Fields { service: Some("Adobe Content Server".into()), transaction: id, ..Fields::default() },
        );
    }
}

/// The value of attribute `name` in a start tag, as written.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let folded = fold(tag);
    let mut from = 0;
    while let Some(found) = folded[from..].find(name) {
        let at = from + found;
        from = at + name.len();
        let before = folded[..at].chars().next_back();
        if !before.is_some_and(char::is_whitespace) {
            continue;
        }
        let rest = tag[from..].trim_start().strip_prefix('=')?.trim_start();
        let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let value = &rest[1..];
        let value = &value[..value.find(quote)?];
        return Some(value.trim().to_string()).filter(|v| !v.is_empty());
    }
    None
}

/// Comments that name a watermark, or a buyer with an email or an order.
fn scan_comments(path: &str, source: &str, found: &mut Found) {
    let mut rest = source;
    while let Some(start) = rest.find("<!--") {
        let after = &rest[start + 4..];
        let Some(end) = after.find("-->") else { break };
        let comment = collapse(&after[..end]);
        rest = &after[end + 3..];
        let folded = fold(&comment);
        let said = fields(&comment);
        let marked = has_mark_word(&folded) || service_in(&folded).is_some();
        if marked || (said.buyer.is_some() && (said.email.is_some() || said.transaction.is_some())) {
            found.trace(path, said);
        }
    }
}

/// What a watermark's text says: the buyer after a phrase that names
/// them, the first email, an order number after its label, a date, and
/// the service when it is named.
fn fields(text: &str) -> Fields {
    let folded = fold(text);
    Fields {
        service: service_in(&folded),
        buyer: buyer(text, &folded),
        email: email(text),
        date: date(text),
        transaction: transaction(text, &folded),
    }
}

/// The name after the first phrase that names the buyer.
fn buyer(text: &str, folded: &str) -> Option<String> {
    let mut phrases: Vec<(usize, &str)> =
        BUYER_PHRASES.iter().flat_map(|p| words_at(folded, p).into_iter().map(move |at| (at, *p))).collect();
    phrases.sort_by_key(|(at, phrase)| (*at, std::cmp::Reverse(phrase.len())));
    phrases.into_iter().find_map(|(at, phrase)| name_at(&text[at + phrase.len()..]))
}

/// Where `phrase` starts in `folded` as words of their own.
fn words_at(folded: &str, phrase: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(i) = folded[from..].find(phrase) {
        let at = from + i;
        from = at + phrase.len();
        let before = folded[..at].chars().next_back();
        let after = folded[from..].chars().next();
        let starts = before.is_none_or(|c| !c.is_alphanumeric());
        let ends = phrase.ends_with(':') || after.is_none_or(|c| !c.is_alphanumeric());
        if starts && ends {
            found.push(at);
        }
    }
    found
}

/// A person's name at the start of `rest`: up to the punctuation, digit,
/// email or small word that ends it. `None` unless it looks like a name.
fn name_at(rest: &str) -> Option<String> {
    let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ':');
    let mut end = rest.len();
    for (i, c) in rest.char_indices() {
        let stop =
            matches!(c, '(' | '<' | '[' | ',' | ';' | '|' | '\n' | '\r' | '/' | '"' | '“' | '”' | '«' | '»')
                || c.is_ascii_digit()
                || (c == '.' && {
                    // "J. Smith" goes on; "Jane Roe. Order…" ends.
                    let word = rest[..i].rsplit(' ').next().unwrap_or_default();
                    word.chars().count() > 1 && rest[i + 1..].chars().next().is_none_or(char::is_whitespace)
                });
        let small_word =
            [" on ", " am ", " via ", " at ", " el ", " le ", " il ", " op ", " from ", " with "]
                .iter()
                .any(|w| rest[i..].starts_with(w))
                || [" - ", " – ", " — "].iter().any(|w| rest[i..].starts_with(w));
        if stop || small_word {
            end = i;
            break;
        }
    }
    let mut name: Vec<&str> = rest[..end].split_whitespace().collect();
    // An email in the middle ends it too.
    if let Some(at) = name.iter().position(|w| w.contains('@')) {
        name.truncate(at);
    }
    let name = name.join(" ");
    let name = name.trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '\'');
    let first = name.chars().next()?;
    let letters = name.chars().filter(|c| c.is_alphabetic()).count();
    (letters >= 2 && name.chars().count() <= 60 && first.is_alphabetic() && !first.is_lowercase())
        .then(|| name.to_string())
}

/// The first email address.
fn email(text: &str) -> Option<String> {
    let local = |c: char| c.is_alphanumeric() || "._%+-".contains(c);
    let domain = |c: char| c.is_alphanumeric() || ".-".contains(c);
    for (at, _) in text.match_indices('@') {
        let start = text[..at]
            .rfind(|c: char| !local(c))
            .map_or(0, |i| i + text[i..].chars().next().map_or(1, char::len_utf8));
        let end = text[at + 1..].find(|c: char| !domain(c)).map_or(text.len(), |i| at + 1 + i);
        let user = text[start..at].trim_start_matches('.');
        let host = text[at + 1..end].trim_end_matches(['.', '-']);
        if !user.is_empty() && host.contains('.') && !host.starts_with('.') {
            return Some(format!("{user}@{host}"));
        }
    }
    None
}

/// The number after the first order label: at least three letters or
/// digits, one of them a digit.
fn transaction(text: &str, folded: &str) -> Option<String> {
    let mut labels: Vec<(usize, &str)> =
        ORDER_LABELS.iter().flat_map(|l| words_at(folded, l).into_iter().map(move |at| (at, *l))).collect();
    labels.sort_by_key(|(at, label)| (*at, std::cmp::Reverse(label.len())));
    labels.into_iter().find_map(|(at, label)| {
        let mut rest = &text[at + label.len()..];
        // "no.", "#", "ID:", "number" and the like.
        loop {
            let trimmed = rest.trim_start_matches(|c: char| c.is_whitespace() || ":#.-–=".contains(c));
            let lower = fold(trimmed);
            let word = ["number", "nummer", "número", "numero", "no", "nr", "id", "n°", "nº"]
                .iter()
                .find(|w| lower.starts_with(*w) && !lower[w.len()..].starts_with(char::is_alphanumeric));
            match word {
                Some(w) => rest = &trimmed[w.len()..],
                None => {
                    rest = trimmed;
                    break;
                }
            }
        }
        token(rest)
    })
}

/// The id at the start of `text`, with at least one digit.
fn token(text: &str) -> Option<String> {
    let text = text.trim();
    let end = text.find(|c: char| !(c.is_alphanumeric() || "-_/:.".contains(c))).unwrap_or(text.len());
    let token = text[..end].trim_end_matches(['.', ':', '-', '/']);
    (token.chars().count() >= 3 && token.chars().any(|c| c.is_ascii_digit())).then(|| token.to_string())
}

/// The first date: 2024-03-01, 01.03.2024 or 01/03/2024, as written.
fn date(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let digits = |from: usize, n: usize| -> Option<u32> {
        let slice = bytes.get(from..from + n)?;
        slice.iter().all(u8::is_ascii_digit).then(|| std::str::from_utf8(slice).ok()?.parse().ok()).flatten()
    };
    for start in 0..bytes.len() {
        // Not inside a version number or a word.
        if !bytes[start].is_ascii_digit()
            || (start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'.'))
        {
            continue;
        }
        let ends_well = |end: usize| bytes.get(end).is_none_or(|b| !b.is_ascii_alphanumeric());
        // 2024-03-01
        if let (Some(year), Some(month), Some(day)) =
            (digits(start, 4), digits(start + 5, 2), digits(start + 8, 2))
            && bytes[start + 4] == b'-'
            && bytes[start + 7] == b'-'
            && ends_well(start + 10)
            && (1990..=2100).contains(&year)
            && (1..=12).contains(&month)
            && (1..=31).contains(&day)
        {
            return Some(text[start..start + 10].to_string());
        }
        // 1.3.2024, 01/03/2024
        for first in [1, 2] {
            for second in [1, 2] {
                let sep1 = start + first;
                let sep2 = sep1 + 1 + second;
                let (Some(a), Some(b), Some(year)) =
                    (digits(start, first), digits(sep1 + 1, second), digits(sep2 + 1, 4))
                else {
                    continue;
                };
                let sep = bytes[sep1];
                if (sep == b'.' || sep == b'/')
                    && bytes[sep2] == sep
                    && ends_well(sep2 + 5)
                    && (1990..=2100).contains(&year)
                    && (1..=31).contains(&a)
                    && (1..=31).contains(&b)
                    && (a <= 12 || b <= 12)
                {
                    return Some(text[start..sep2 + 5].to_string());
                }
            }
        }
    }
    None
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Element name tests that ignore the namespace.
trait LocalName {
    fn has_tag_name_local(&self, name: &str) -> bool;
}

impl LocalName for Node<'_, '_> {
    fn has_tag_name_local(&self, name: &str) -> bool {
        self.is_element() && self.tag_name().name() == name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{epub, package, xhtml};

    const MANIFEST: &str = r#"
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/>"#;
    const SPINE: &str = r#"<spine><itemref idref="c1"/><itemref idref="c2"/></spine>"#;
    const NAV: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Nav</title></head>
<body><nav epub:type="toc"><ol><li><a href="c1.xhtml">One</a></li></ol></nav></body></html>"#;

    /// A book with `metadata` in its package, two chapters and `extra` files.
    fn book(metadata: &str, c1: &str, c2: &str, extra: &[(&str, &[u8])]) -> Book {
        let opf = package("3.0", metadata, MANIFEST, SPINE);
        let c1 = xhtml(c1);
        let c2 = xhtml(c2);
        let mut files: Vec<(&str, &[u8])> = vec![
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", NAV.as_bytes()),
            ("OEBPS/c1.xhtml", c1.as_bytes()),
            ("OEBPS/c2.xhtml", c2.as_bytes()),
        ];
        files.extend_from_slice(extra);
        Book::from_bytes(epub(&files)).unwrap()
    }

    #[test]
    fn plain_books_have_none() {
        // A story that says "licensed to", a publisher's address, a
        // decorative "watermark" class, and a hidden empty anchor.
        let c1 = r#"<p>The pilot was licensed to fly at night, said the captain.</p>
<p>Write to us at info@publisher.example for a catalogue.</p>
<div class="watermark">DRAFT</div><span style="display:none"></span>
<p>The ex libris of the old library showed an owl.</p>"#;
        let rights = "<dc:rights>© 2020 The Author. All rights reserved.</dc:rights>";
        let plain = book(rights, c1, "<p>Chapter two.</p>", &[("META-INF/calibre_bookmarks.txt", b"x")]);
        assert_eq!(plain.watermark(), None);
    }

    #[test]
    fn finds_a_service_file_metas_and_an_ex_libris_page() {
        let metadata = r#"<meta name="booxtream:customer" content="Jane Roe"/>
<meta property="watermark:transaction">TX-998877</meta>"#;
        let exlibris = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ex libris</title></head>
<body><p>Ex libris</p><p>Jane Roe</p><p>jane.roe@example.com · 2024-03-01</p></body></html>"#;
        let info = r#"<?xml version="1.0"?><watermark><buyer>Jane Roe</buyer><email>jane.roe@example.com</email>
<date>2024-03-01</date><transaction>TX-998877</transaction></watermark>"#;
        let book = book(
            metadata,
            "<p>Once upon a time.</p>",
            "<p>The end.</p>",
            &[
                ("META-INF/watermark.xml", info.as_bytes()),
                ("OEBPS/booxtream-exlibris.xhtml", exlibris.as_bytes()),
            ],
        );
        let mark = book.watermark().expect("a watermark");
        assert_eq!(mark.service.as_deref(), Some("BooXtream"));
        assert_eq!(mark.buyer.as_deref(), Some("Jane Roe"));
        assert_eq!(mark.email.as_deref(), Some("jane.roe@example.com"));
        assert_eq!(mark.date.as_deref(), Some("2024-03-01"));
        assert_eq!(mark.transaction.as_deref(), Some("TX-998877"));
        assert!(mark.found_in.contains(&"META-INF/watermark.xml".to_string()), "{:?}", mark.found_in);
        assert!(mark.found_in.contains(&"OEBPS/content.opf".to_string()));
        assert!(mark.found_in.contains(&"OEBPS/booxtream-exlibris.xhtml".to_string()));
    }

    #[test]
    fn finds_rights_and_adobe_metas() {
        let rights =
            "<dc:rights>This e-book is licensed to Jane Roe. Order no. 778899, 2024-03-01.</dc:rights>";
        let opf = package("2.0", rights, MANIFEST, SPINE);
        let adept = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>T</title>
<meta name="Adept.expected.resource" content="urn:uuid:5e3b0a1c-1111-2222-3333-444455556666"/></head>
<body><p>Text.</p></body></html>"#;
        let c2 = xhtml("<p>More.</p>");
        let book = Book::from_bytes(epub(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", NAV.as_bytes()),
            ("OEBPS/c1.xhtml", adept.as_bytes()),
            ("OEBPS/c2.xhtml", c2.as_bytes()),
        ]))
        .unwrap();
        let mark = book.watermark().expect("a watermark");
        assert_eq!(mark.buyer.as_deref(), Some("Jane Roe"));
        assert_eq!(mark.transaction.as_deref(), Some("778899"));
        assert_eq!(mark.date.as_deref(), Some("2024-03-01"));
        assert_eq!(mark.service.as_deref(), Some("Adobe Content Server"));
        assert_eq!(mark.found_in, vec!["OEBPS/content.opf", "OEBPS/c1.xhtml"]);
    }

    #[test]
    fn finds_hidden_elements_comments_and_footers() {
        let c1 = r#"<p>Chapter one.</p>
<div style="margin: 0; opacity: 0.0">Pocket copy</div>
<div style="display: none">Lizenziert für Max Mustermann, max@example.de, Bestellnummer 4711-2023, 12.05.2023</div>"#;
        let c2 = r#"<!-- watermark: transaction 99-AB-1234 -->
<p>Chapter two.</p>
<p class="footer">This e-book is licensed to Max Mustermann (max@example.de).</p>"#;
        let book = book("", c1, c2, &[]);
        let mark = book.watermark().expect("a watermark");
        assert_eq!(mark.buyer.as_deref(), Some("Max Mustermann"));
        assert_eq!(mark.email.as_deref(), Some("max@example.de"));
        assert_eq!(mark.transaction.as_deref(), Some("4711-2023"));
        assert_eq!(mark.date.as_deref(), Some("12.05.2023"));
        assert_eq!(mark.service, None);
        assert_eq!(mark.found_in, vec!["OEBPS/c1.xhtml", "OEBPS/c2.xhtml"]);
    }

    #[test]
    fn reads_the_parts_of_a_mark() {
        let text = "Sold to J. R. Hartley on 3/1/2024 via the shop, order #A-77812.";
        let said = fields(text);
        assert_eq!(said.buyer.as_deref(), Some("J. R. Hartley"));
        assert_eq!(said.transaction.as_deref(), Some("A-77812"));
        assert_eq!(said.date.as_deref(), Some("3/1/2024"));
        assert_eq!(
            email("Contact: <mailto:ana.lópez+libros@correo.example.ar>."),
            Some("ana.lópez+libros@correo.example.ar".into())
        );
        assert_eq!(email("@home and a@b"), None);
        assert_eq!(name_at(" you under these terms"), None);
        assert_eq!(name_at(": Ursula Le Guin, 1969"), Some("Ursula Le Guin".into()));
        assert_eq!(date("version 3.2.2024b and 2024-13-01"), None);
        assert_eq!(transaction("the border 1234", "the border 1234"), None);
        assert_eq!(attribute(r#"<meta name='a' CONTENT = "x y" />"#, "content").as_deref(), Some("x y"));
    }
}
