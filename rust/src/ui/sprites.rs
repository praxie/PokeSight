//! The game's Pokémon sprites as textures, read from the [`SpriteCache`]. Sprites that are not downloaded yet are
//! simply missing; [`SpriteLibrary::download_missing`] fetches them in the background.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::{ColorImage, TextureHandle, TextureOptions};

use crate::battle::PokemonId;
use crate::ruleset::Ruleset;
use crate::sprite::{SpriteCache, http_fetch, load_enlarged};

pub struct SpriteLibrary {
    cache: Option<Arc<SpriteCache>>,
    ruleset: Arc<Ruleset>,
    /// Only sprites that were found, so later downloads show up.
    textures: HashMap<String, TextureHandle>,
    downloaded: Arc<AtomicBool>,
}

impl SpriteLibrary {
    pub fn new(cache: Option<SpriteCache>, ruleset: Arc<Ruleset>) -> SpriteLibrary {
        SpriteLibrary { cache: cache.map(Arc::new), ruleset, textures: HashMap::new(), downloaded: Arc::new(AtomicBool::new(false)) }
    }

    pub fn texture(&mut self, ctx: &egui::Context, pokemon: PokemonId) -> Option<TextureHandle> {
        let cache = self.cache.as_ref()?;
        let name = SpriteCache::sprite_name(&self.ruleset, pokemon)?;
        if let Some(texture) = self.textures.get(&name) {
            return Some(texture.clone());
        }
        let (width, height, pixels) = load_enlarged(&cache.file(&name)?)?;
        let rgba: Vec<u8> = pixels
            .iter()
            .flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8])
            .collect();
        let image = ColorImage::from_rgba_unmultiplied([width, height], &rgba);
        let texture = ctx.load_texture(format!("sprite-{name}"), image, TextureOptions::LINEAR);
        self.textures.insert(name, texture.clone());
        Some(texture)
    }

    /// Downloads the missing sprites on a background thread and repaints once new ones are there.
    pub fn download_missing(&self, ctx: &egui::Context) {
        let Some(cache) = self.cache.clone() else {
            return;
        };
        let names = SpriteCache::sprite_names(&self.ruleset);
        let ctx = ctx.clone();
        let downloaded = self.downloaded.clone();
        let _ = std::thread::Builder::new().name("sprite-download".into()).spawn(move || {
            if cache.download_missing(&names, &http_fetch) > 0 {
                downloaded.store(true, Ordering::Relaxed);
                ctx.request_repaint();
            }
        });
    }
}

/// Shows a sprite scaled into a square, or an empty square of that size.
pub fn sprite(ui: &mut egui::Ui, texture: Option<&TextureHandle>, size: f32) -> egui::Response {
    match texture {
        Some(texture) => ui.add(egui::Image::new(texture).fit_to_exact_size(egui::vec2(size, size))),
        None => ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover()).1,
    }
}
