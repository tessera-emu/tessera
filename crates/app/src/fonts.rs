//! The fonts Tessera's design uses, built into the app and registered with
//! Slint at start, so every skin can name them on every platform (Android
//! has no files to import them from). All three are under the SIL Open
//! Font License; see `crates/app/fonts/`.

use slint::fontique_012::fontique;
use std::sync::Arc;

/// Each font file and the family it should register as.
const FONTS: &[(&str, &[u8])] = &[
    (
        "Chakra Petch",
        include_bytes!("../fonts/ChakraPetch-SemiBold.ttf"),
    ),
    (
        "Chakra Petch",
        include_bytes!("../fonts/ChakraPetch-Bold.ttf"),
    ),
    ("Inter", include_bytes!("../fonts/Inter-Variable.ttf")),
    (
        "Space Grotesk",
        include_bytes!("../fonts/SpaceGrotesk-Variable.ttf"),
    ),
];

/// Register the built-in fonts with Slint. Call once the platform is up and
/// before a skin is created.
pub fn register() {
    let mut collection = slint::fontique_012::shared_collection();
    for (family, data) in FONTS {
        let registered = collection.register_fonts(fontique::Blob::new(Arc::new(*data)), None);
        let names: Vec<_> = registered
            .iter()
            .filter_map(|(id, _)| collection.family_name(*id).map(str::to_owned))
            .collect();
        if !names.iter().any(|n| n == family) {
            log::warn!("fonts: {family} registered as {names:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each file holds a font of the family the design names.
    #[test]
    fn the_fonts_are_the_families_the_skin_names() {
        for (family, data) in FONTS {
            let mut collection = fontique::Collection::new(fontique::CollectionOptions {
                system_fonts: false,
                ..Default::default()
            });
            let registered = collection.register_fonts(fontique::Blob::new(Arc::new(*data)), None);
            let names: Vec<_> = registered
                .iter()
                .filter_map(|(id, _)| collection.family_name(*id).map(str::to_owned))
                .collect();
            assert!(names.iter().any(|n| n == family), "{family}: {names:?}");
        }
    }
}
