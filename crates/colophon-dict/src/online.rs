//! Wiktionary and Wikipedia lookups as pure functions: the app fetches the
//! URL and hands the JSON back for parsing.

use std::fmt;

use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::Value;

use crate::markup::{Markup, decode_entities, to_text};

/// One sense of a word on Wiktionary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sense {
    /// Language name as Wiktionary gives it ("English", "Spanish").
    pub language: String,
    pub part_of_speech: String,
    pub definition: String,
    pub examples: Vec<String>,
}

/// A Wikipedia article summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub title: String,
    /// Short description ("Capital of France").
    pub description: Option<String>,
    /// First paragraph, plain text.
    pub extract: String,
    pub page_url: Option<String>,
    /// The title is ambiguous: the extract lists meanings, not an article.
    pub is_disambiguation: bool,
}

/// Wiktionary's REST definition endpoint for a word, on the Wiktionary of
/// `site_lang` ("en" explains words of every language in English).
pub fn wiktionary_url(site_lang: &str, word: &str) -> String {
    format!(
        "https://{}.wiktionary.org/api/rest_v1/page/definition/{}",
        host_label(site_lang),
        encode_title(word)
    )
}

/// Wikipedia's REST summary endpoint for an article title.
pub fn wikipedia_url(lang: &str, title: &str) -> String {
    format!("https://{}.wikipedia.org/api/rest_v1/page/summary/{}", host_label(lang), encode_title(title))
}

/// Parses Wiktionary's definition response: an object keyed by language
/// code, each an array of parts of speech with their definitions. With
/// `want_lang` (a code like "es", or a language name), only that language is
/// kept. Language order is the response's.
pub fn parse_wiktionary(json: &str, want_lang: Option<&str>) -> Vec<Sense> {
    let Ok(Languages(languages)) = serde_json::from_str::<Languages>(json) else {
        return Vec::new();
    };
    let want = want_lang.map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty());
    let mut senses = Vec::new();
    for (code, groups) in languages {
        let Value::Array(groups) = groups else {
            continue;
        };
        for group in groups {
            let language = str_field(&group, "language").unwrap_or_else(|| code.clone());
            if let Some(want) = &want {
                let primary = want.split(['-', '_']).next().unwrap_or(want);
                if code.to_lowercase() != primary && language.to_lowercase() != *want {
                    continue;
                }
            }
            let part_of_speech = str_field(&group, "partOfSpeech").unwrap_or_default();
            let Some(Value::Array(definitions)) = group.get("definitions") else {
                continue;
            };
            for def in definitions {
                let definition =
                    def.get("definition").and_then(Value::as_str).map(html_text).unwrap_or_default();
                if definition.is_empty() {
                    continue;
                }
                let mut examples: Vec<String> =
                    string_array(def.get("examples")).map(|e| html_text(&e)).collect();
                if examples.is_empty()
                    && let Some(Value::Array(parsed)) = def.get("parsedExamples")
                {
                    examples =
                        parsed.iter().filter_map(|p| p.get("example")?.as_str()).map(html_text).collect();
                }
                examples.retain(|e| !e.is_empty());
                senses.push(Sense {
                    language: language.clone(),
                    part_of_speech: part_of_speech.clone(),
                    definition,
                    examples,
                });
            }
        }
    }
    senses
}

/// Parses Wikipedia's summary response. `None` for an error response (page
/// not found) or anything without a title.
pub fn parse_wikipedia(json: &str) -> Option<Summary> {
    let value: Value = serde_json::from_str(json).ok()?;
    let kind = value.get("type").and_then(Value::as_str).unwrap_or_default();
    // Errors carry a problem type URI ("https://mediawiki.org/wiki/HyperSwitch/errors/not_found").
    if kind.contains("://") {
        return None;
    }
    let title = str_field(&value, "title")
        .or_else(|| value.pointer("/titles/normalized").and_then(Value::as_str).map(str::to_owned))
        .map(|t| decode_entities(&t))?;
    if title.trim().is_empty() {
        return None;
    }
    Some(Summary {
        title,
        description: str_field(&value, "description").filter(|d| !d.trim().is_empty()),
        extract: str_field(&value, "extract").unwrap_or_default().trim().to_owned(),
        page_url: value.pointer("/content_urls/desktop/page").and_then(Value::as_str).map(str::to_owned),
        is_disambiguation: kind == "disambiguation",
    })
}

fn str_field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn string_array(value: Option<&Value>) -> impl Iterator<Item = String> + '_ {
    value.and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned))
}

fn html_text(html: &str) -> String {
    to_text(html, Markup::Html)
}

/// A language code safe to use as a host name label.
fn host_label(lang: &str) -> String {
    let label: String =
        lang.trim().to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    if label.is_empty() { "en".to_owned() } else { label }
}

/// A page title for a URL path: spaces become underscores, everything but
/// unreserved characters is percent-encoded (UTF-8).
pub(crate) fn encode_title(title: &str) -> String {
    let mut out = String::new();
    for b in title.trim().replace(' ', "_").bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A JSON object kept in its order (serde_json's map would sort the keys).
struct Languages(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for Languages {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Ordered;
        impl<'de> Visitor<'de> for Ordered {
            type Value = Languages;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object keyed by language code")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Languages, A::Error> {
                let mut out = Vec::new();
                while let Some(entry) = map.next_entry::<String, Value>()? {
                    out.push(entry);
                }
                Ok(Languages(out))
            }
        }
        deserializer.deserialize_map(Ordered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(
            wiktionary_url("en", "ice cream"),
            "https://en.wiktionary.org/api/rest_v1/page/definition/ice_cream"
        );
        assert_eq!(
            wiktionary_url("es", "niño"),
            "https://es.wiktionary.org/api/rest_v1/page/definition/ni%C3%B1o"
        );
        assert_eq!(
            wikipedia_url("EN", "AC/DC (band)"),
            "https://en.wikipedia.org/api/rest_v1/page/summary/AC%2FDC_%28band%29"
        );
        assert_eq!(
            wikipedia_url("evil.com/x?", "A"),
            "https://evilcomx.wikipedia.org/api/rest_v1/page/summary/A"
        );
        assert_eq!(wikipedia_url("", "A"), "https://en.wikipedia.org/api/rest_v1/page/summary/A");
    }
}
