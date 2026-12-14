// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

use clru::CLruCache;
use i_slint_common::sharedfontique::HashedBlob;
use i_slint_core::textlayout::sharedparley::{fontique, parley};
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::num::NonZeroUsize;

const FONT_CACHE_CAPACITY: NonZeroUsize = NonZeroUsize::new(64).unwrap();

/// featherplay patch: the glyphs drawn so far that no font had, process-wide: glyph 0
/// (`.notdef`, the box) or a glyph whose font skia couldn't load. featherplay's tests read it
/// to check that text in other scripts finds a fallback font.
pub static NOTDEF_GLYPHS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub struct FontCache {
    font_mgr: skia_safe::FontMgr,
    // Use HashedBlob in key to keep strong reference to font data blob,
    // preventing eviction from fontique's shared cache (see commit 30a03cf).
    // The u64 is a hash of variation settings (0 for base typefaces).
    fonts: CLruCache<(HashedBlob, u32, u64), Option<skia_safe::Typeface>>,
}

impl Default for FontCache {
    fn default() -> Self {
        Self { font_mgr: skia_safe::FontMgr::new(), fonts: CLruCache::new(FONT_CACHE_CAPACITY) }
    }
}

impl FontCache {
    pub fn font_with_variations(
        &mut self,
        font: &parley::FontData,
        synthesis: &fontique::Synthesis,
    ) -> Option<skia_safe::Typeface> {
        let variation_settings = synthesis.variation_settings();

        let mut variations_hash = 0u64;
        if !variation_settings.is_empty() {
            let mut hasher = DefaultHasher::new();
            for &(tag, value) in variation_settings {
                tag.to_be_bytes().hash(&mut hasher);
                value.to_bits().hash(&mut hasher);
            }
            variations_hash = hasher.finish();
        }

        let key = (font.data.clone().into(), font.index, variations_hash);

        if let Some(cached) = self.fonts.get(&key) {
            return cached.clone();
        }

        // featherplay patch: a variation is made from the font's base typeface, loaded once and
        // kept under hash 0. Upstream had the font manager parse the file again for every new
        // weight or other variation: ~5 ms the first time Settings' labels drew in Segoe UI
        // Variable at 500 (measured 2026-11-01).
        let mut typeface = if variation_settings.is_empty() {
            self.load_typeface_internal(font)
        } else {
            let base_key = (font.data.clone().into(), font.index, 0);
            match self.fonts.get(&base_key) {
                Some(base) => base.clone(),
                None => {
                    let base = self.load_typeface_internal(font);
                    self.fonts.put(base_key, base.clone());
                    base
                }
            }
        };

        if !variation_settings.is_empty() {
            typeface = typeface.and_then(|base| {
                let coords: Vec<skia_safe::font_arguments::variation_position::Coordinate> =
                    variation_settings
                        .iter()
                        .map(|&(tag, value)| {
                            skia_safe::font_arguments::variation_position::Coordinate {
                                axis: skia_safe::FourByteTag::new(u32::from_be_bytes(
                                    tag.to_be_bytes(),
                                )),
                                value,
                            }
                        })
                        .collect();
                let position =
                    skia_safe::font_arguments::VariationPosition { coordinates: &coords };
                let args = skia_safe::FontArguments::new().set_variation_design_position(position);
                base.clone_with_arguments(&args).or(Some(base))
            });
        }

        self.fonts.put(key, typeface.clone());
        typeface
    }

    fn load_typeface_internal(&self, font: &parley::FontData) -> Option<skia_safe::Typeface> {
        let typeface = self.font_mgr.new_from_data(
            skia_safe::Data::new_with_owner(font.data.clone()),
            if font.index > 0 { Some(font.index as _) } else { None },
        );

        // Due to  https://issues.skia.org/issues/310510989, fonts from true type collections
        // with an index > 0 fail to load on macOS. As a workaround, we manually extract the font from the
        // collection and load it as a single font.
        #[cfg(target_vendor = "apple")]
        if font.index > 0
            && typeface.is_none()
            && let Some(typeface) = read_fonts::CollectionRef::new(font.data.as_ref())
                .ok()
                .and_then(|ttc| ttc.get(font.index).ok())
                .map(|ttf| write_fonts::FontBuilder::new().copy_missing_tables(ttf).build())
                .and_then(|new_ttf| {
                    self.font_mgr.new_from_data(skia_safe::Data::new_with_owner(new_ttf), None)
                })
        {
            return Some(typeface);
        }

        typeface
    }
}

thread_local! {
    pub static FONT_CACHE: RefCell<FontCache> = RefCell::new(Default::default())
}

/// featherplay patch (change 69): lets go of this thread's typefaces of the font files nothing
/// draws with any more, but those `keep` names (`fontique::Blob::id`); returns how many went.
/// A file is drawn with while anything besides this cache holds it: the shaped text of an
/// element still alive keeps its runs' fonts (the text layout cache, change 27), so a font on
/// screen, or on a page kept, stays and a restore draws it at once (made again, one of a CJK
/// or emoji file cost the first frame back 50-90 ms, measured 2026-12-04). A fallback font of
/// texts since gone (a title in another script, a page left) goes, and with it DirectWrite's
/// and Skia's copy of its tables. The app calls it once its window has shown nothing for a
/// while, keeping its own fonts. Not while drawing.
pub fn release_fonts(keep: &dyn Fn(u64) -> bool) -> usize {
    FONT_CACHE.with(|cache| {
        let Ok(mut cache) = cache.try_borrow_mut() else { return 0 };
        // What this cache holds of each file: a key per entry, and the data of each typeface
        // loaded from it (`load_typeface_internal`; a variation shares its base's).
        let mut held = std::collections::HashMap::<u64, usize>::new();
        for ((blob, _, variations), typeface) in cache.fonts.iter() {
            let n = held.entry(blob.as_ref().id()).or_default();
            *n += 1 + usize::from(*variations == 0 && typeface.is_some());
        }
        let unused: Vec<u64> = cache
            .fonts
            .iter()
            .map(|((blob, _, _), _)| blob.as_ref())
            .filter(|blob| !keep(blob.id()) && blob.strong_count() <= held[&blob.id()])
            .map(|blob| blob.id())
            .collect();
        let before = cache.fonts.len();
        cache.fonts.retain(|(blob, _, _), _| !unused.contains(&blob.as_ref().id()));
        before - cache.fonts.len()
    })
}

/// featherplay patch (change 69): how many typefaces this thread keeps (base fonts and their
/// variations). For tests.
pub fn font_cache_len() -> usize {
    FONT_CACHE.with(|cache| cache.borrow().fonts.len())
}

