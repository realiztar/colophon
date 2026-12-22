//! Public OPDS 1 (Atom) and OPDS 2 (JSON) catalogs. Only follow a link
//! after a tap. As in Discover, the browser handles acquisitions.
use url::Url;

#[derive(Debug, PartialEq)]
pub struct Link {
    pub title: String,
    pub url: String,
    pub format: String,
}

fn safe(url: &Url) -> bool {
    url.scheme() == "https" && url.username().is_empty() && url.password().is_none()
}

fn link(base: &Url, title: &str, href: &str, kind: &str, rel: &str) -> Option<Link> {
    if href.is_empty() || href.contains('{') {
        return None;
    }
    let url = base.join(href).ok()?;
    if !safe(&url) {
        return None;
    }
    let format = match kind.split(';').next()?.trim() {
        "application/epub+zip" => "EPUB",
        "application/pdf" => "PDF",
        "application/atom+xml" | "application/opds+json" => "OPDS",
        _ if rel == "next" || rel == "subsection" => "OPDS",
        _ => return None,
    };
    if format != "OPDS"
        && !matches!(rel, "http://opds-spec.org/acquisition" | "http://opds-spec.org/acquisition/open-access")
    {
        return None;
    }
    let title = if title.trim().is_empty() { url.as_str() } else { title.trim() };
    Some(Link { title: title.to_owned(), url: url.into(), format: format.into() })
}

fn parse(base: &Url, text: &str) -> Option<Vec<Link>> {
    let mut links = Vec::new();
    if text.trim_start().starts_with('{') {
        let feed: serde_json::Value = serde_json::from_str(text).ok()?;
        let items = |name: &str| feed[name].as_array().into_iter().flatten();
        let string = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
        let mut add = |v: &serde_json::Value, title: &str, rel: &str| {
            let rel = v["rel"].as_str().or_else(|| v["rel"][0].as_str()).unwrap_or(rel);
            if let Some(item) = link(base, title, &string(&v["href"]), &string(&v["type"]), rel) {
                links.push(item);
            }
        };
        for item in items("navigation") {
            add(item, &string(&item["title"]), "subsection");
        }
        for book in items("publications") {
            for item in book["links"].as_array().into_iter().flatten() {
                add(item, &string(&book["metadata"]["title"]), "");
            }
        }
        for item in items("links").filter(|v| v["rel"] == "next") {
            add(item, &string(&item["title"]), "next");
        }
    } else {
        let doc = roxmltree::Document::parse(text).ok()?;
        let feed = doc.root_element();
        if !feed.has_tag_name("feed") {
            return None;
        }
        for parent in feed.children().filter(|e| e.has_tag_name("entry")).chain([feed]) {
            let title = parent
                .children()
                .find(|n| n.has_tag_name("title"))
                .and_then(|n| n.text())
                .unwrap_or_default();
            for item in parent.children().filter(|n| n.has_tag_name("link")) {
                let rel = item.attribute("rel").unwrap_or_default();
                if parent == feed && rel != "next" {
                    continue;
                }
                let label = if parent == feed { item.attribute("title").unwrap_or_default() } else { title };
                if let Some(row) = link(
                    base,
                    label,
                    item.attribute("href").unwrap_or_default(),
                    item.attribute("type").unwrap_or_default(),
                    rel,
                ) {
                    links.push(row);
                }
            }
        }
    }
    Some(links)
}

pub fn fetch(address: &str) -> Option<Vec<Link>> {
    let base = Url::parse(address.trim()).ok()?;
    if !safe(&base) {
        return None;
    }
    let text = colophon_spike_ui::discover::fetch(base.as_str()).ok()?;
    parse(&base, &text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_both_formats_without_purchases_or_insecure_links() {
        let base = Url::parse("https://example.org/books/feed").unwrap();
        let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><entry><title>Book</title>
        <link type="application/epub+zip" rel="http://opds-spec.org/acquisition/open-access" href="a.epub"/>
        <link type="application/pdf" rel="http://opds-spec.org/acquisition/buy" href="pay"/>
        <link type="application/pdf" rel="http://opds-spec.org/acquisition" href="http://example.org/plain"/>
        </entry></feed>"#;
        let json = r#"{"publications":[{"metadata":{"title":"Book"},"links":[{"href":"a.epub","rel":["http://opds-spec.org/acquisition"],"type":"application/epub+zip"}]}]}"#;
        let rows = parse(&base, atom).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].url, "https://example.org/books/a.epub");
        assert_eq!(rows, parse(&base, json).unwrap());
        assert!(fetch("file:///etc/hosts").is_none());
    }
}
