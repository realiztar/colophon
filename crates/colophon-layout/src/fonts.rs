//! Fonts the reader brings: TrueType or OpenType files, as they are or
//! wrapped in WOFF or WOFF2, added to a [`FontContext`] so that a layout
//! finds them by their family's name, the way it finds the system's.

use std::sync::Arc;

use blitz_dom::FontContext;
use parley::fontique::{Blob, FamilyId, FontStyle, FontWeight, FontWidth};

/// Why a file could not be added as a font.
#[derive(Debug, thiserror::Error)]
pub enum FontError {
    #[error("the WOFF or WOFF2 file is damaged")]
    Woff,
    #[error("the file holds no font")]
    NotAFont,
}

/// The fonts one file added, to take them away again.
#[derive(Debug, Clone)]
pub struct AddedFonts {
    /// The families the file holds, by name, in the order found.
    pub families: Vec<String>,
    faces: Vec<(FamilyId, FontWidth, FontStyle, FontWeight)>,
    blob: Blob<u8>,
}

impl AddedFonts {
    /// The file's data as TrueType or OpenType, to hand to another font
    /// collection (the one the app's own text is drawn with) without a copy.
    pub fn blob(&self) -> Blob<u8> {
        self.blob.clone()
    }
}

/// The font in `data` as TrueType or OpenType: WOFF and WOFF2 files are
/// unwrapped, and anything else is left as it is.
pub fn unwrap_font(data: Vec<u8>) -> Result<Vec<u8>, FontError> {
    match data.get(..4) {
        Some(b"wOFF") => wuff::decompress_woff1(&data).map_err(|_| FontError::Woff),
        Some(b"wOF2") => wuff::decompress_woff2(&data).map_err(|_| FontError::Woff),
        _ => Ok(data),
    }
}

/// Adds the fonts in `data` to `fonts`, and to every clone of it when its
/// collection is shared.
pub fn add_font(fonts: &mut FontContext, data: Vec<u8>) -> Result<AddedFonts, FontError> {
    let blob = Blob::new(Arc::new(unwrap_font(data)?));
    let found = fonts.collection.register_fonts(blob.clone(), None);
    let mut added = AddedFonts { families: Vec::new(), faces: Vec::new(), blob };
    for (family, faces) in found {
        for face in faces {
            added.faces.push((family, face.width(), face.style(), face.weight()));
        }
        if let Some(name) = fonts.collection.family_name(family)
            && !added.families.iter().any(|known| known == name)
        {
            added.families.push(name.to_string());
        }
    }
    if added.faces.is_empty() {
        return Err(FontError::NotAFont);
    }
    Ok(added)
}

/// Takes away from `fonts` what [`add_font`] added. The system's fonts stay.
pub fn remove_fonts(fonts: &mut FontContext, added: &AddedFonts) {
    for &(family, width, style, weight) in &added.faces {
        fonts.collection.unregister_font(family, width, style, weight);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ATKINSON: &[u8] = include_bytes!("../../../assets/fonts/reading/AtkinsonHyperlegible-Regular.ttf");

    #[test]
    fn adds_and_removes_a_font() {
        let mut fonts = crate::font_context();
        let mut other = fonts.clone();
        let added = add_font(&mut fonts, ATKINSON.to_vec()).expect("a font");
        assert_eq!(added.families, ["Atkinson Hyperlegible"]);
        // A clone of a shared collection sees it too.
        let family = other.collection.family_by_name("Atkinson Hyperlegible").expect("family");
        assert_eq!(family.fonts().len(), 1);
        remove_fonts(&mut fonts, &added);
        let left = other.collection.family_by_name("Atkinson Hyperlegible").map_or(0, |f| f.fonts().len());
        assert_eq!(left, 0);
    }

    #[test]
    fn refuses_what_is_not_a_font() {
        let mut fonts = crate::font_context();
        assert!(matches!(add_font(&mut fonts, b"not a font at all".to_vec()), Err(FontError::NotAFont)));
        assert!(matches!(add_font(&mut fonts, b"wOF2 broken".to_vec()), Err(FontError::Woff)));
    }
}
