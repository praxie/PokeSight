//! A game's Pokémon sprites, downloaded on first use into a local folder (`<root>/<game id>/<name>.png`). The sprites
//! are © Nintendo / Game Freak / The Pokémon Company, so neither the repository nor the release contains them. A base
//! form's sprite is its dex number unless the ruleset names it; alternate forms name their sprite in the ruleset.

use std::collections::BTreeSet;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::battle::PokemonId;
use crate::game::GameDefinition;
use crate::ruleset::{NO_SPRITE, Ruleset};

/// Placeholder in a game's `spriteUrl` for the sprite name.
pub const NAME_PLACEHOLDER: &str = "{name}";
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
const PARALLEL_DOWNLOADS: usize = 6;
pub const USER_AGENT: &str = "PokeSight (https://github.com/AlexanderLorbach/PokeSight)";

/// Loads the bytes behind a URL; an error if the server does not deliver them.
pub type Fetcher = dyn Fn(&str) -> Result<Vec<u8>, String> + Sync;

pub struct SpriteCache {
    directory: PathBuf,
    url_template: String,
    /// The downloads are sprite sheets: only their first frame is stored (see [`first_frame`]).
    sheets: bool,
}

/// PokeAPI "10004", hg-engine "rattata_alolan", pokeemerald "rattata/alola/front", DPE "frontspr/gFrontSprite019Rattata".
pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .split('/')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
}

impl SpriteCache {
    pub fn new(directory: PathBuf, url_template: &str, sheets: bool) -> Result<SpriteCache, String> {
        if !url_template.contains(NAME_PLACEHOLDER) {
            return Err(format!("Sprite URL must contain {NAME_PLACEHOLDER}: {url_template}"));
        }
        Ok(SpriteCache { directory, url_template: url_template.to_string(), sheets })
    }

    /// The game's sprite cache under `%LOCALAPPDATA%\PokeSight\sprites`; `None` if the game has no sprites.
    pub fn for_game(game: &GameDefinition) -> Option<SpriteCache> {
        let url = game.sprite_url.as_deref()?;
        SpriteCache::new(crate::settings::local_data_dir().join("sprites").join(&game.id), url, game.sprite_sheets).ok()
    }

    /// Names of all sprites the ruleset needs: every species' dex number (or its own sprite name) plus the sprites of
    /// alternate forms; species without a sprite need none.
    pub fn sprite_names(ruleset: &Ruleset) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        let mut seen = BTreeSet::new();
        let mut add = |name: String| {
            if name != NO_SPRITE && seen.insert(name.clone()) {
                names.push(name);
            }
        };
        for (id, species) in &ruleset.species {
            add(species.base.sprite.clone().unwrap_or_else(|| id.to_string()));
            for form in species.forms.values() {
                if let Some(sprite) = &form.sprite {
                    add(sprite.clone());
                }
            }
        }
        names
    }

    /// The sprite name of a Pokémon; `None` if it has none.
    pub fn sprite_name(ruleset: &Ruleset, pokemon: PokemonId) -> Option<String> {
        let name = match ruleset.find_species(pokemon.species) {
            Some(species) => match &species.form(pokemon.form).sprite {
                Some(sprite) => sprite.clone(),
                None if pokemon.form == 0 || species.form(pokemon.form) == &species.base => pokemon.species.to_string(),
                None => pokemon.species.to_string(),
            },
            None => pokemon.species.to_string(),
        };
        (name != NO_SPRITE).then_some(name)
    }

    /// The sprite's file, if it has been downloaded.
    pub fn file(&self, name: &str) -> Option<PathBuf> {
        if !is_valid_name(name) {
            return None;
        }
        let file = self.target(name);
        file.is_file().then_some(file)
    }

    /// The cache file of a valid name: one folder, "/" becomes "." (not allowed in names, so names stay unique).
    fn target(&self, name: &str) -> PathBuf {
        self.directory.join(format!("{}.png", name.replace('/', ".")))
    }

    /// Downloads the sprites that are not cached yet. Failures (offline, server errors) are logged and skipped, so the
    /// next call tries again. Blocks until all downloads are done; returns the number of newly downloaded sprites.
    pub fn download_missing(&self, names: &[String], fetcher: &Fetcher) -> usize {
        let mut missing: Vec<&String> = names.iter().filter(|n| self.file(n).is_none()).collect();
        missing.dedup();
        if missing.is_empty() {
            return 0;
        }
        if let Err(e) = std::fs::create_dir_all(&self.directory) {
            log::warn!("Cannot create the sprite folder {}: {e}", self.directory.display());
            return 0;
        }
        let queue = Mutex::new(missing.clone());
        let downloaded = AtomicUsize::new(0);
        let failed = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..PARALLEL_DOWNLOADS.min(missing.len()) {
                scope.spawn(|| {
                    loop {
                        let Some(name) = queue.lock().unwrap_or_else(|e| e.into_inner()).pop() else {
                            break;
                        };
                        match self.download(name, fetcher) {
                            Ok(()) => downloaded.fetch_add(1, Ordering::Relaxed),
                            Err(e) => {
                                log::debug!("Sprite {name} not downloaded: {e}");
                                failed.fetch_add(1, Ordering::Relaxed)
                            }
                        };
                    }
                });
            }
        });
        let failed = failed.load(Ordering::Relaxed);
        if failed > 0 {
            log::warn!(
                "{failed} of {} sprites could not be downloaded from {}; they are retried on the next start",
                missing.len(),
                self.url_template
            );
        }
        downloaded.load(Ordering::Relaxed)
    }

    fn download(&self, name: &str, fetcher: &Fetcher) -> Result<(), String> {
        if !is_valid_name(name) {
            return Err(format!("Invalid sprite name: {name}"));
        }
        let mut bytes = fetcher(&self.url_template.replace(NAME_PLACEHOLDER, name))?;
        if !bytes.starts_with(&PNG_SIGNATURE) {
            return Err(format!("Sprite {name} is not a PNG image"));
        }
        if self.sheets {
            bytes = first_frame(&bytes)?;
        }
        crate::settings::write_atomically(&self.target(name), &bytes).map_err(|e| e.to_string())
    }
}

/// Downloads over HTTPS with a 20 second timeout.
pub fn http_fetch(url: &str) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(USER_AGENT)
        .build()
        .into();
    let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
    response.body_mut().with_config().limit(10 * 1024 * 1024).read_to_vec().map_err(|e| e.to_string())
}

/// The first frame of a sprite sheet as a PNG: the sheet holds square frames side by side (hg-engine: 160x80 = two
/// 80x80 frames) or stacked (pokeemerald: 64x128, or a single 64x64 frame) in a palette whose colour 0 is the
/// background, which becomes transparent.
pub fn first_frame(sheet_png: &[u8]) -> Result<Vec<u8>, String> {
    let mut decoder = png::Decoder::new(Cursor::new(sheet_png));
    decoder.set_transformations(png::Transformations::IDENTITY);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let info = reader.info();
    if info.color_type != png::ColorType::Indexed {
        return Err("Not an indexed-colour sprite sheet".into());
    }
    let palette = info.palette.as_ref().ok_or("Sprite sheet without palette")?.to_vec();
    let bits = info.bit_depth as usize;
    let (width, height) = (info.width as usize, info.height as usize);
    let mut buffer = vec![0; reader.output_buffer_size().ok_or("Sprite sheet too large")?];
    let frame = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
    let line = frame.line_size;
    let size = width.min(height); // the top left frame
    let mut rgba = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for x in 0..size {
            let bit = x * bits;
            let byte = buffer[y * line + bit / 8];
            let index = ((byte >> (8 - bits - bit % 8)) & ((1u16 << bits) - 1) as u8) as usize;
            if index == 0 || index * 3 + 2 >= palette.len() {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                rgba.extend_from_slice(&[palette[index * 3], palette[index * 3 + 1], palette[index * 3 + 2], 0xFF]);
            }
        }
    }
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image_rgba(&rgba, size as u32, size as u32)
        .map_err(|e| e.to_string())?;
    Ok(png)
}

trait WriteRgba {
    fn write_image_rgba(self, rgba: &[u8], width: u32, height: u32) -> image::ImageResult<()>;
}

impl<W: std::io::Write> WriteRgba for image::codecs::png::PngEncoder<W> {
    fn write_image_rgba(self, rgba: &[u8], width: u32, height: u32) -> image::ImageResult<()> {
        use image::ImageEncoder;
        self.write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
    }
}

/// A sprite as RGBA pixels, enlarged 4x with Scale2x (twice); views then scale it smoothly. Scaling the original pixel
/// art by an uneven factor would make some pixels wider than others and the diagonals jagged.
pub fn load_enlarged(file: &Path) -> Option<(usize, usize, Vec<u32>)> {
    let image = image::open(file).map_err(|e| log::warn!("Cannot read sprite {}: {e}", file.display())).ok()?.to_rgba8();
    let (mut width, mut height) = (image.width() as usize, image.height() as usize);
    let mut pixels: Vec<u32> =
        image.pixels().map(|p| (p[3] as u32) << 24 | (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect();
    for _ in 0..2 {
        pixels = scale2x(&pixels, width, height);
        width *= 2;
        height *= 2;
    }
    Some((width, height, pixels))
}

/// Scale2x (EPX): doubles pixel art, turning stair-step diagonals into smooth slopes without blurring. ARGB pixels.
pub fn scale2x(argb: &[u32], width: usize, height: usize) -> Vec<u32> {
    assert_eq!(argb.len(), width * height, "pixel count");
    let pixel = |x: isize, y: isize| {
        let value = argb[y.clamp(0, height as isize - 1) as usize * width + x.clamp(0, width as isize - 1) as usize];
        if value >> 24 == 0 { 0 } else { value } // all fully transparent pixels count as the same colour
    };
    let out_width = width * 2;
    let mut result = vec![0; argb.len() * 4];
    for y in 0..height as isize {
        for x in 0..width as isize {
            let p = pixel(x, y);
            let a = pixel(x, y - 1);
            let b = pixel(x + 1, y);
            let c = pixel(x - 1, y);
            let d = pixel(x, y + 1);
            let top = y as usize * 2 * out_width + x as usize * 2;
            let bottom = top + out_width;
            result[top] = if c == a && c != d && a != b { a } else { p };
            result[top + 1] = if a == b && a != c && b != d { b } else { p };
            result[bottom] = if d == c && d != b && c != a { c } else { p };
            result[bottom + 1] = if b == d && b != a && d != c { d } else { p };
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sprite_names_are_checked() {
        assert!(is_valid_name("10004"));
        assert!(is_valid_name("rattata/alola/front"));
        assert!(!is_valid_name("../evil"));
        assert!(!is_valid_name("a//b"));
        assert!(!is_valid_name(""));
    }

    #[test]
    fn downloads_are_cached_and_checked() {
        let dir = tempfile::tempdir().unwrap();
        let cache = SpriteCache::new(dir.path().to_path_buf(), "https://example.org/{name}.png", false).unwrap();
        let png = {
            let mut bytes = Vec::new();
            image::codecs::png::PngEncoder::new(&mut bytes).write_image_rgba(&[255, 0, 0, 255], 1, 1).unwrap();
            bytes
        };
        let fetch = move |url: &str| -> Result<Vec<u8>, String> {
            if url.ends_with("/1.png") || url.ends_with("/a/b.png") { Ok(png.clone()) } else { Ok(b"<html>".to_vec()) }
        };
        let names = vec!["1".to_string(), "2".to_string(), "a/b".to_string()];
        assert_eq!(cache.download_missing(&names, &fetch), 2);
        assert!(cache.file("1").is_some());
        assert!(cache.file("2").is_none(), "not a PNG");
        assert!(dir.path().join("a.b.png").is_file());
        assert_eq!(cache.download_missing(&names, &fetch), 0, "only the failed one is tried again");
    }

    #[test]
    fn the_first_frame_of_a_sheet_gets_a_transparent_background() {
        // A 4x2 sheet with two 2x2 frames; palette 0 = background.
        let mut sheet = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut sheet, 4, 2);
            encoder.set_color(png::ColorType::Indexed);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_palette(vec![0, 255, 0, 255, 0, 0]);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[0, 1, 1, 1, 1, 0, 1, 1]).unwrap();
        }
        let frame = image::load_from_memory(&first_frame(&sheet).unwrap()).unwrap().to_rgba8();
        assert_eq!((frame.width(), frame.height()), (2, 2));
        assert_eq!(frame.get_pixel(0, 0).0, [0, 0, 0, 0]);
        assert_eq!(frame.get_pixel(1, 0).0, [255, 0, 0, 255]);
    }

    #[test]
    fn scale2x_smooths_diagonals() {
        let (o, x) = (0xFF000000u32, 0xFFFFFFFFu32);
        let image = [x, o, o, x];
        let doubled = scale2x(&image, 2, 2);
        assert_eq!(doubled.len(), 16);
        assert_eq!(doubled[0], x);
    }
}
