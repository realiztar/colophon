//! Serves a book's resources to Blitz.
//!
//! Content documents are given `epub://book/<path>` URLs, so relative links in
//! them (stylesheets, images, fonts) resolve to the same scheme and arrive here.
//! Nothing is fetched from the network: a book that references remote resources
//! would otherwise reveal to a third party when and what someone reads.

use std::sync::Arc;

use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request, Url};
use colophon_epub::Book;
use percent_encoding::percent_decode_str;

pub(crate) const SCHEME: &str = "epub";
const HOST: &str = "book";

/// The URL Blitz uses for a resource of the book.
pub(crate) fn url_for(path: &str) -> String {
    let encoded: String = path
        .split('/')
        .map(|segment| percent_encoding::utf8_percent_encode(segment, SEGMENT).to_string())
        .collect::<Vec<_>>()
        .join("/");
    format!("{SCHEME}://{HOST}{encoded}")
}

/// Characters escaped in a path segment (as the WHATWG URL path set, plus `%`).
const SEGMENT: &percent_encoding::AsciiSet = &percent_encoding::CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'`')
    .add(b'{')
    .add(b'}');

/// The decoded container path of a book URL, or `None` for any other URL.
pub(crate) fn path_of(url: &Url) -> Option<String> {
    (url.scheme() == SCHEME && url.host_str() == Some(HOST))
        .then(|| percent_decode_str(url.path()).decode_utf8_lossy().into_owned())
}

/// Synchronous provider: the handler runs before `fetch` returns, so resources
/// are ready on the next `resolve`.
pub(crate) struct EpubNetProvider {
    pub(crate) book: Arc<Book>,
}

impl NetProvider for EpubNetProvider {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url.to_string();
        match path_of(&request.url) {
            Some(path) => match self.book.resource(&path) {
                Ok(bytes) => handler.bytes(url, Bytes::from(bytes)),
                Err(e) => {
                    log::warn!("missing book resource {path}: {e}");
                    handler.error(url, e.to_string());
                }
            },
            None => {
                log::info!("blocked a remote resource: {url}");
                handler.error(url, "remote resources are not loaded".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_round_trip_paths() {
        for path in ["/OEBPS/Text/capítulo 1.xhtml", "/a/100% #1?.css", "/EPUB/img/ñandú.png"] {
            let url = Url::parse(&url_for(path)).unwrap();
            assert_eq!(path_of(&url).as_deref(), Some(path));
        }
    }

    #[test]
    fn relative_links_stay_in_the_book() {
        let base = Url::parse(&url_for("/OEBPS/Text/ch1.xhtml")).unwrap();
        let css = base.join("../Styles/main.css").unwrap();
        assert_eq!(path_of(&css).as_deref(), Some("/OEBPS/Styles/main.css"));
        let escaped = base.join("../../../../x.png").unwrap();
        assert_eq!(path_of(&escaped).as_deref(), Some("/x.png"));
        assert_eq!(path_of(&Url::parse("https://example.org/x.png").unwrap()), None);
    }
}
