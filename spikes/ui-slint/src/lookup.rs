//! Looking up the words selected: the dictionaries installed on the
//! computer first, then Wiktionary and Wikipedia when the reader asks.

use slint::{ComponentHandle, ModelRc};

use crate::ui::{App, Marking};

/// Opens the lookup sheet on `tab` (0 the dictionary, 1 Wikipedia) for
/// `text`.
pub fn look_up(app: &App, tab: i32, text: &str) {
    let marking = app.global::<Marking>();
    let word: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    marking.set_lookup_word(word.as_str().into());
    marking.set_lookup_tab(tab);
    marking.set_lookup_results(ModelRc::default());
    marking.set_lookup_busy(false);
    marking.set_lookup_empty("".into());
    marking.set_lookup_open(true);
}
