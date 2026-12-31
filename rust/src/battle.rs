//! Reading a battle from the screen: which Pokémon the opponents' name boxes show ([`BattleScanner`] with
//! [`NameMatcher`]), which moves the fight menu offers ([`MoveReader`]), and watching the screen in the background
//! until a battle shows up ([`BattleMonitor`]).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use crate::capture::{CaptureRegion, ScreenSource};
use crate::ocr::glyphs::GlyphFont;
use crate::ocr::preprocess::{self, DARK_AND_LIGHT, TextColor};
use crate::ocr::{GrayImage, Rect, RgbImage, TextRecognizer, Word, hp_bars};
use crate::ruleset::{Language, Ruleset};

/// A species (national dex number) in a specific form (0 = base form), as listed in the ruleset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PokemonId {
    pub species: u32,
    pub form: u32,
}

impl PokemonId {
    pub const fn new(species: u32, form: u32) -> PokemonId {
        PokemonId { species, form }
    }

    pub const fn of(species: u32) -> PokemonId {
        PokemonId { species, form: 0 }
    }
}

/// One opponent as read from the screen: `text` is the raw OCR text of the box, shown to the user next to a corrected
/// Pokémon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sighting {
    pub text: String,
    pub pokemon: PokemonId,
}

impl Sighting {
    pub fn new(text: &str, pokemon: PokemonId) -> Sighting {
        Sighting { text: text.to_string(), pokemon }
    }
}

/// The same Pokémon in the same order; the raw text does not count.
pub fn same_pokemon(a: &[Sighting], b: &[Sighting]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.pokemon == y.pokemon)
}

// ---------------------------------------------------------------------------------------------------------------------
// Name matching

/// A match of an OCR reading; `distance` in half letters, see [`ocr_distance`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub pokemon: PokemonId,
    pub distance: u32,
}

/// Letters OCR mixes up in the small game fonts ("SCHISSY" for SCHIGGY, "HEEDLE" for WEEDLE, "Mecuth" for Meowth).
/// Swapping two letters of a group costs half a letter.
const LOOK_ALIKES: [&str; 7] = ["GSC", "OCDQ", "UVWY", "ILTJ", "EF", "HWNM", "BR"];
/// Names from this length on may be found loosely among the preferred species; shorter ones need a strict match.
const MIN_LOOSE_NAME_LENGTH: usize = 5;
/// Half letters by which the closest preferred name must beat the next one to be taken loosely (two look-alikes).
const LOOSE_NAME_MARGIN: u32 = 4;

/// The player's team as their own name boxes show it: the species, and the nicknames of members that have one (the box
/// shows the nickname instead of the species). `nicknames`: nickname as entered → the member it belongs to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preferred {
    pub species: HashSet<u32>,
    pub nicknames: BTreeMap<String, PokemonId>,
}

impl Preferred {
    pub fn none() -> Preferred {
        Preferred::default()
    }

    pub fn of_species(species: impl IntoIterator<Item = u32>) -> Preferred {
        Preferred { species: species.into_iter().collect(), nicknames: BTreeMap::new() }
    }

    fn is_empty(&self) -> bool {
        self.species.is_empty() && self.nicknames.is_empty()
    }
}

/// Finds the species whose name is closest to an OCR reading. There are only a few hundred names, so a small edit
/// distance absorbs typical OCR mistakes ("GENGAP" -> Gengar).
pub struct NameMatcher {
    /// Normalized base name → Pokémon, in species id order (first one wins).
    pokemon_by_name: Vec<(String, PokemonId)>,
    /// Normalized name → name as spelled in the game data.
    name_by_key: Vec<(String, String)>,
}

impl NameMatcher {
    /// `region`: the game's region; a species with a form of that region is matched as that form.
    pub fn new(ruleset: &Ruleset, language: Language, region: Option<&str>) -> NameMatcher {
        let mut pokemon_by_name: Vec<(String, PokemonId)> = Vec::new();
        let mut name_by_key: Vec<(String, String)> = Vec::new();
        let mut seen = HashSet::new();
        // Battle screens show the species name, never the form, so only base names are matched.
        for (&id, species) in &ruleset.species {
            let name = species.name(language);
            let key = normalize(name);
            if seen.insert(key.clone()) {
                pokemon_by_name.push((key.clone(), PokemonId::new(id, species.regional_form(region))));
                name_by_key.push((key, name.to_string()));
            }
        }
        NameMatcher { pokemon_by_name, name_by_key }
    }

    /// The name, spelled as in the game data ("Nidoran♀"), if the text has as many letters as one name and differs
    /// from it in at most `max_distance` half letters (wrong letters only) and no other name is as close.
    pub fn near_name(&self, text: &str, max_distance: u32) -> Option<&str> {
        let candidate = normalize(text);
        let mut best: Option<&(String, String)> = None;
        let mut best_distance = u32::MAX;
        let mut tie = false;
        for entry in &self.name_by_key {
            if entry.0.len() == candidate.len() {
                let distance = ocr_distance(&candidate, &entry.0);
                if distance < best_distance {
                    best = Some(entry);
                    best_distance = distance;
                    tie = false;
                } else if distance == best_distance {
                    tie = true;
                }
            }
        }
        best.filter(|_| best_distance <= max_distance && !tie).map(|(_, name)| name.as_str())
    }

    /// The closest species within [`max_half_distance`] of its name length.
    pub fn match_name(&self, text: &str) -> Option<Match> {
        let candidate = normalize(text);
        if candidate.len() < 3 {
            return None;
        }
        let mut best: Option<Match> = None;
        for (name, pokemon) in &self.pokemon_by_name {
            // At most one letter lost or gained: OCR drops a letter now and then, but a fragment of other text that
            // shares a stretch of letters with a name ("lla de" in "pantalla de", read as GALLADE) is not that name.
            if candidate.len().abs_diff(name.len()) > MAX_LENGTH_DIFFERENCE {
                continue;
            }
            let distance = ocr_distance(&candidate, name);
            if distance <= max_half_distance(name.len()) && best.is_none_or(|b| distance < b.distance) {
                best = Some(Match { pokemon: *pokemon, distance });
            }
        }
        best
    }

    /// Like [`match_name`](Self::match_name), but the names of the preferred species (the player's team, read in their
    /// own name boxes) and the team's nicknames are also found with up to half their letters misread, as long as no
    /// other team member's name is nearly as close. Any other species needs a strict match and wins only if it is
    /// closer (an ally's Pokémon in a multiplayer double battle).
    pub fn match_preferred(&self, text: &str, preferred: &Preferred) -> Option<Match> {
        let strict = self.match_name(text);
        if preferred.is_empty() {
            return strict;
        }
        let loose = self.preferred_match(&normalize(text), preferred);
        match (loose, strict) {
            (Some(l), Some(s)) if l.distance <= s.distance => Some(l),
            (Some(l), None) => Some(l),
            _ => strict,
        }
    }

    fn preferred_match(&self, candidate: &str, preferred: &Preferred) -> Option<Match> {
        if candidate.len() < 3 {
            return None;
        }
        // The names a team member may show: its species name and its nickname.
        let mut names: Vec<(String, PokemonId)> = self
            .pokemon_by_name
            .iter()
            .filter(|(_, p)| preferred.species.contains(&p.species))
            .cloned()
            .collect();
        for (nickname, pokemon) in &preferred.nicknames {
            let key = normalize(nickname);
            if !key.is_empty() && !names.iter().any(|(n, _)| *n == key) {
                names.push((key, *pokemon));
            }
        }
        // Closest name per team member: a member's species name and nickname do not compete with each other.
        let mut closest: Vec<(PokemonId, u32, usize)> = Vec::new(); // member, distance, name length
        for (name, pokemon) in &names {
            let distance = ocr_distance(candidate, name);
            match closest.iter_mut().find(|(p, _, _)| p == pokemon) {
                Some(entry) if distance < entry.1 => *entry = (*pokemon, distance, name.len()),
                Some(_) => {}
                None => closest.push((*pokemon, distance, name.len())),
            }
        }
        let best = *closest.iter().min_by_key(|(_, distance, _)| *distance)?;
        let second = closest.iter().filter(|(p, _, _)| *p != best.0).map(|(_, d, _)| *d).min().unwrap_or(u32::MAX);
        if best.1 > loose_name_distance(best.2) || second.saturating_sub(best.1) < LOOSE_NAME_MARGIN {
            return None;
        }
        Some(Match { pokemon: best.0, distance: best.1 })
    }
}

/// Half letters a preferred name may differ by: half its letters wrong, short names as strictly as ever.
fn loose_name_distance(name_length: usize) -> u32 {
    if name_length < MIN_LOOSE_NAME_LENGTH { 2 * max_distance(name_length) } else { name_length as u32 }
}

/// Upper-case letters only, without accents: "Mr. Mime" -> "MRMIME", "Nidoran♀" -> "NIDORAN". Digits that OCR
/// typically confuses with letters are mapped back to them.
pub fn normalize(text: &str) -> String {
    text.nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .flat_map(char::to_uppercase)
        .map(|c| match c {
            '0' => 'O',
            '1' => 'I',
            '5' => 'S',
            '8' => 'B',
            other => other,
        })
        .filter(char::is_ascii_uppercase)
        .collect()
}

/// Letters a read name may have more or fewer than the species name it matches.
const MAX_LENGTH_DIFFERENCE: usize = 1;

/// Short names (< 4) must match exactly; 4-letter names allow at most one look-alike; longer names 1 or 2 letters.
pub fn max_half_distance(name_length: usize) -> u32 {
    match name_length {
        0..=3 => 0,
        4 => 1,
        5..=6 => 2,
        _ => 4,
    }
}

/// Short names must match exactly, longer ones may have one or two misread letters.
fn max_distance(name_length: usize) -> u32 {
    match name_length {
        0..=3 => 0,
        4..=6 => 1,
        _ => 2,
    }
}

/// Edit distance in half letters: a missing, extra or wrong letter costs 2, a look-alike letter 1 (see
/// [`LOOK_ALIKES`]). Works on the ASCII strings [`normalize`] produces.
pub fn ocr_distance(a: &str, b: &str) -> u32 {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut previous: Vec<u32> = (0..=b.len() as u32).map(|j| 2 * j).collect();
    let mut current = vec![0u32; b.len() + 1];
    for i in 1..=a.len() {
        current[0] = 2 * i as u32;
        for j in 1..=b.len() {
            let substitution = previous[j - 1] + substitution_cost(a[i - 1], b[j - 1]);
            current[j] = substitution.min(previous[j].min(current[j - 1]) + 2);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

fn substitution_cost(a: u8, b: u8) -> u32 {
    if a == b {
        0
    } else if LOOK_ALIKES.iter().any(|g| g.as_bytes().contains(&a) && g.as_bytes().contains(&b)) {
        1
    } else {
        2
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Battle scanner

/// Images larger than this (more than a selected name area ever is) are read in tiles; see
/// [`BattleScanner::scan_tiles`].
const MAX_UNTILED_PIXELS: usize = 600_000;
/// Tiles a whole screen is cut into across and down; neighbouring tiles overlap by half a tile.
const TILES_ACROSS: usize = 3;
const TILES_DOWN: usize = 4;
/// Luminance range below which a tile holds no text (an empty desktop, PokeSight's blacked-out window).
const MIN_TILE_CONTRAST: i32 = 40;

/// Where the tiles of one side start: every half tile, the last one flush with the edge.
fn tile_starts(length: usize, tile: usize) -> Vec<usize> {
    if length <= tile {
        return vec![0];
    }
    let step = (tile / 2).max(1);
    let mut starts: Vec<usize> = (0..=length - tile).step_by(step).collect();
    if *starts.last().unwrap() != length - tile {
        starts.push(length - tile);
    }
    starts
}

/// Nearly one colour: nothing to read.
fn is_plain(image: &RgbImage) -> bool {
    let luminance = |p: u32| ((p >> 16 & 0xFF) * 299 + (p >> 8 & 0xFF) * 587 + (p & 0xFF) * 114) as i32 / 1000;
    let (mut low, mut high) = (i32::MAX, i32::MIN);
    for &p in image.pixels.iter().step_by(3) {
        let l = luminance(p);
        low = low.min(l);
        high = high.max(l);
    }
    high - low < MIN_TILE_CONTRAST
}

/// Fast FNV-1a hash of a prepared grayscale image, used to deduplicate identical variants before running OCR.
fn hash_gray(image: &GrayImage) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for v in [image.width as u64, image.height as u64] {
        h ^= v;
        h = h.wrapping_mul(0x100000001b3);
    }
    for &b in &image.pixels {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// True when two captures of the same size did not meaningfully change: at most a tiny handful of sampled pixels
/// differ by more than 16 in any RGB channel. Static screens and unchanged turns return true in microseconds, while
/// even a 2-letter name change (e.g. "Mew" → "Muk") exceeds the limit and triggers a fresh OCR pass.
fn images_similar(a: &RgbImage, b: &RgbImage) -> bool {
    if a.width != b.width || a.height != b.height {
        return false;
    }
    let total = a.pixels.len();
    if total == 0 {
        return true;
    }
    let step = if total > 200_000 { 4 } else { 2 };
    let samples = total.div_ceil(step);
    let max_changed = (samples / 2000).clamp(4, 32);
    let mut changed = 0usize;
    for i in (0..total).step_by(step) {
        let pa = a.pixels[i];
        let pb = b.pixels[i];
        if pa == pb {
            continue;
        }
        let dr = ((pa >> 16) as i32 & 0xFF) - ((pb >> 16) as i32 & 0xFF);
        let dg = ((pa >> 8) as i32 & 0xFF) - ((pb >> 8) as i32 & 0xFF);
        let db = (pa as i32 & 0xFF) - (pb as i32 & 0xFF);
        if dr.abs() > 16 || dg.abs() > 16 || db.abs() > 16 {
            changed += 1;
            if changed > max_changed {
                return false;
            }
        }
    }
    true
}

/// Share of upper-case letters a word needs to count as a name in games that write names in capitals.
const MIN_CAPITALS: f64 = 0.75;
/// Characters OCR reads for a capital I at the start of a mixed-case name ("lgglybuff").
const CAPITAL_I_LOOK_ALIKES: &str = "l|1";
/// A floating name stands over its HP bar: its box centre lies within the bar's width.
const MAX_NAME_OFFSET: f64 = 0.5;
/// Words this close to a name (half letters: one look-alike letter, "RAMOTN") teach their letter shapes too.
const LEARN_DISTANCE: u32 = 1;
/// Gap between two words, in letter heights, from which they belong to different name boxes.
const MIN_BOX_GAP_LETTERS: i32 = 5;
/// Variants that must read a Pokémon for it to be added to the reading most variants agree on (see [`best`]).
const MIN_SUPPORT_OF_ADDED_NAME: usize = 2;
/// Minimum variants that must agree on every Pokémon in a reading when multiple variants are scanned.
const MIN_READING_SUPPORT: usize = 2;

/// How a game shows its names, from its definition.
#[derive(Debug, Clone, PartialEq)]
pub struct ScannerOptions {
    /// The game writes names in capitals; words in mixed case are then not taken for names.
    pub capital_names: bool,
    /// Each opponent's name floats above it in the 3D scene; only the labels above HP bars are read then.
    pub floating_names: bool,
    /// Candidate words must start with a capital letter.
    pub require_capital_start: bool,
    /// The colours of the game's names, each tried.
    pub text_colors: Vec<TextColor>,
}

impl Default for ScannerOptions {
    fn default() -> ScannerOptions {
        ScannerOptions {
            capital_names: false,
            floating_names: false,
            require_capital_start: false,
            text_colors: DARK_AND_LIGHT.to_vec(),
        }
    }
}

impl ScannerOptions {
    pub fn for_game(game: &crate::game::GameDefinition) -> ScannerOptions {
        ScannerOptions {
            capital_names: game.capital_names,
            floating_names: game.floating_names,
            require_capital_start: game.floating_names || game.require_capital_start,
            text_colors: game.name_colors(),
        }
    }
}

type TileKey = (usize, usize, usize, usize);
type CachedReading = (RgbImage, Vec<Sighting>);

/// Reads the opponents' name boxes from a screenshot (a selected area or the whole screen).
pub struct BattleScanner {
    recognizer: Box<dyn TextRecognizer>,
    matcher: Arc<NameMatcher>,
    options: ScannerOptions,
    /// The game's letter shapes: learned from names Tesseract reads exactly, and used for a second reading of every
    /// image; `None` to read with Tesseract only.
    glyphs: Option<Arc<GlyphFont>>,
    /// Colour and stroke-joining mode that last succeeded: tried first so steady-state scans exit early.
    last_color: Option<TextColor>,
    last_join: bool,
    /// Cached readings per whole-screen tile (when no area is selected) so static desktop tiles are not re-OCRed.
    tile_cache: HashMap<TileKey, CachedReading>,
}

type Accept<'a> = dyn Fn(&[Word], &GrayImage) -> bool + 'a;

impl BattleScanner {
    pub fn new(
        recognizer: Box<dyn TextRecognizer>,
        matcher: Arc<NameMatcher>,
        options: ScannerOptions,
        glyphs: Option<Arc<GlyphFont>>,
    ) -> BattleScanner {
        assert!(!options.text_colors.is_empty(), "At least one text colour is required");
        BattleScanner {
            recognizer,
            matcher,
            options,
            glyphs,
            last_color: None,
            last_join: false,
            tile_cache: HashMap::new(),
        }
    }

    /// Drops cached whole-screen tile readings (e.g. on manual scan or reset).
    pub fn clear_cache(&mut self) {
        self.tile_cache.clear();
    }

    /// One entry per name box whose text matches a Pokémon, top to bottom. The text colour depends on the game, the
    /// right letter grouping on the emulator's smoothing and the letter height on the font, so every combination is
    /// read and the reading with the most recognized names wins.
    ///
    /// `preferred`: names found more loosely (see [`NameMatcher::match_preferred`]): the player's team and its
    /// nicknames, when reading their own name boxes; none for the opponents.
    pub fn scan(&mut self, image: &RgbImage, preferred: &Preferred) -> Result<Vec<Sighting>, String> {
        if image.width * image.height > MAX_UNTILED_PIXELS {
            return self.scan_tiles(image, preferred);
        }
        let tight = image.width * image.height <= preprocess::MAX_PIXELS_FOR_TIGHT_LIMITS;
        self.scan_area(image, preferred, tight)
    }

    /// A whole screen in overlapping tiles: the text thresholds come from the colours of the image read, and a whole
    /// desktop (other windows, PokeSight's own blacked-out window) has little to do with the colours of the game's
    /// name box. Each name lies whole in some tile, because neighbouring tiles overlap by half. Tiles of one colour
    /// and tiles unchanged since the last scan are skipped.
    fn scan_tiles(&mut self, image: &RgbImage, preferred: &Preferred) -> Result<Vec<Sighting>, String> {
        let tile_width = (image.width / TILES_ACROSS).max(1);
        let tile_height = (image.height / TILES_DOWN).max(1);
        let use_cache = preferred.is_empty();
        let mut sightings: Vec<Sighting> = Vec::new();
        for top in tile_starts(image.height, tile_height) {
            for left in tile_starts(image.width, tile_width) {
                let width = tile_width.min(image.width - left);
                let height = tile_height.min(image.height - top);
                let tile = image.sub_image(left, top, width, height);
                if is_plain(&tile) {
                    if use_cache {
                        self.tile_cache.remove(&(left, top, width, height));
                    }
                    continue;
                }
                let key = (left, top, width, height);
                let found = if use_cache
                    && let Some((prev, cached)) = self.tile_cache.get(&key)
                    && images_similar(prev, &tile)
                {
                    cached.clone()
                } else {
                    // Whole-screen tiles only try the widest text/background limit (as intended for full-screen scans).
                    let result = self.scan_area(&tile, preferred, false)?;
                    if use_cache {
                        self.tile_cache.insert(key, (tile, result.clone()));
                    }
                    result
                };
                for sighting in found {
                    if !sightings.iter().any(|s| s.pokemon == sighting.pokemon) {
                        sightings.push(sighting);
                    }
                }
            }
        }
        Ok(sightings)
    }

    fn scan_area(&mut self, image: &RgbImage, preferred: &Preferred, tight_limits: bool) -> Result<Vec<Sighting>, String> {
        if !self.options.floating_names {
            return self.scan_boxes(image, &|_, _| true, preferred, tight_limits);
        }
        let mut sightings = Vec::new();
        let mut read: Vec<Rect> = Vec::new();
        for label in hp_bars::label_areas(image) {
            let area = label.area;
            if read.iter().any(|r| r.intersects(&area)) {
                continue; // one bar found twice (e.g. its rounded ends as separate rows): one opponent
            }
            let bar_centre = (label.bar.x as f64 + label.bar.width as f64 / 2.0 - area.x as f64) / area.width as f64;
            let max_offset = MAX_NAME_OFFSET * label.bar.width as f64 / area.width as f64;
            let centred = move |words: &[Word], prepared: &GrayImage| {
                let centre = (words[0].left + words[words.len() - 1].right) / 2;
                (preprocess::source_share(prepared, centre) - bar_centre).abs() <= max_offset
            };
            let part = image.sub_image(area.x as usize, area.y as usize, area.width as usize, area.height as usize);
            let part_tight = part.width * part.height <= preprocess::MAX_PIXELS_FOR_TIGHT_LIMITS;
            // The name is the line right above the bar; anything higher up in the area is the scene behind the label.
            if let Some(sighting) = self.scan_boxes(&part, &centred, preferred, part_tight)?.pop() {
                sightings.push(sighting);
                read.push(area);
            }
        }
        Ok(sightings)
    }

    fn ordered_colors(&self) -> Vec<TextColor> {
        let mut colors = self.options.text_colors.clone();
        if let Some(last) = self.last_color
            && let Some(pos) = colors.iter().position(|&c| c == last)
            && pos > 0
        {
            colors.swap(0, pos);
        }
        colors
    }

    fn scan_boxes(
        &mut self,
        image: &RgbImage,
        accept: &Accept<'_>,
        preferred: &Preferred,
        tight_limits: bool,
    ) -> Result<Vec<Sighting>, String> {
        let lum = preprocess::Luminance::of(image);
        let glyphs = self.glyphs.clone();
        let has_glyphs = glyphs.as_ref().is_some_and(|g| !g.is_empty());
        // Reuse OCR results when two preprocessing variants produce the exact same prepared GrayImage.
        let mut variant_cache: Vec<(u64, GrayImage, Vec<Vec<Sighting>>)> = Vec::new();
        let mut all_readings: Vec<Vec<Sighting>> = Vec::new();

        for color in self.ordered_colors() {
            let masks = preprocess::text_masks(image, &lum, color, tight_limits);
            let mut color_readings: Vec<Vec<Sighting>> = Vec::new();

            for join_strokes in [self.last_join, !self.last_join] {
                let mut join_readings: Vec<Vec<Sighting>> = Vec::new();
                for text in &masks {
                    for prepared in preprocess::prepare_mask(image.width, image.height, text, join_strokes) {
                        let hash = hash_gray(&prepared);
                        if let Some((_, _, cached)) = variant_cache.iter().find(|(h, img, _)| *h == hash && *img == prepared) {
                            join_readings.extend(cached.iter().cloned());
                            continue;
                        }
                        let mut produced: Vec<Vec<Sighting>> = Vec::new();
                        // Try learned letter shapes first (pure Rust, ~100× faster than Tesseract): when they read
                        // every word cleanly with zero unknown glyphs and match a name, Tesseract is unnecessary.
                        let mut glyph_clean_hit = false;
                        let mut glyph_readings_opt = None;
                        if has_glyphs && let Some(g) = &glyphs {
                            let glyph_words = g.read(&prepared);
                            let glyph_sightings = self.sightings(&glyph_words, &prepared, accept, preferred);
                            let has_unknown = glyph_words
                                .iter()
                                .any(|w| w.text.contains(crate::ocr::glyphs::UNKNOWN) && w.text.chars().count() >= 3);
                            if !glyph_sightings.is_empty() && !has_unknown {
                                produced.push(glyph_sightings);
                                glyph_clean_hit = true;
                            } else {
                                glyph_readings_opt = Some(glyph_sightings);
                            }
                        }
                        if !glyph_clean_hit {
                            let words = self.recognizer.read(&prepared)?;
                            produced.push(self.sightings(&words, &prepared, accept, preferred));
                            if let Some(glyph_sightings) = glyph_readings_opt {
                                produced.push(glyph_sightings);
                            }
                            if let Some(g) = &glyphs {
                                self.learn(g, &words, &prepared);
                            }
                        }
                        join_readings.extend(produced.iter().cloned());
                        variant_cache.push((hash, prepared, produced));
                    }
                }
                color_readings.extend(join_readings.iter().cloned());
                // Early exit: this colour + stroke mode already reached multi-variant consensus.
                if join_readings.len() >= MIN_READING_SUPPORT {
                    let found = best(&join_readings);
                    if !found.is_empty() {
                        self.last_color = Some(color);
                        self.last_join = join_strokes;
                        return Ok(found);
                    }
                }
            }
            // Early exit: this colour already reached multi-variant consensus across both stroke modes.
            if color_readings.len() >= MIN_READING_SUPPORT {
                let found = best(&color_readings);
                if !found.is_empty() {
                    self.last_color = Some(color);
                    return Ok(found);
                }
            }
            all_readings.extend(color_readings);
        }
        Ok(best(&all_readings))
    }

    fn sightings(&self, words: &[Word], prepared: &GrayImage, accept: &Accept<'_>, preferred: &Preferred) -> Vec<Sighting> {
        let mut sightings = Vec::new();
        for line in lines(words) {
            for b in boxes(&line) {
                if accept(&b, prepared) {
                    sightings.extend(self.to_sighting(&b, preferred));
                }
            }
        }
        sightings
    }

    /// Words that are (nearly) a name teach their letter shapes, in the game's letter case.
    fn learn(&self, glyphs: &GlyphFont, words: &[Word], prepared: &GrayImage) {
        for word in words {
            if let Some(name) = self.matcher.near_name(&word.text, LEARN_DISTANCE) {
                let name = if self.options.capital_names { name.to_uppercase() } else { name.to_string() };
                glyphs.learn(prepared, word, &name);
            }
        }
    }

    /// The Pokémon in one name box, if any of its words (or adjacent words) matches a name. Levels, HP and gender
    /// signs in the box are not read: they never match a name.
    pub fn to_sighting(&self, line: &[Word], preferred: &Preferred) -> Option<Sighting> {
        let tokens: Vec<&str> = line
            .iter()
            .map(|w| w.text.as_str())
            .filter(|t| !self.options.capital_names || is_mostly_capitals(t))
            .collect();
        let text = line.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        let capital_start = self.options.floating_names || self.options.require_capital_start;
        candidates(&tokens, |t| !capital_start || starts_with_capital(t))
            .iter()
            .filter_map(|c| self.matcher.match_preferred(c, preferred))
            .min_by_key(|m| m.distance)
            .map(|m| Sighting { text, pokemon: m.pokemon })
    }
}

pub fn is_mostly_capitals(word: &str) -> bool {
    let letters = word.chars().filter(|c| c.is_alphabetic()).count();
    let capitals = word.chars().filter(|c| c.is_uppercase()).count();
    letters > 0 && capitals as f64 >= letters as f64 * MIN_CAPITALS
}

pub fn starts_with_capital(word: &str) -> bool {
    word.chars().next().is_some_and(|c| c.is_uppercase() || CAPITAL_I_LOOK_ALIKES.contains(c))
}

/// Single words, adjacent pairs ("MR." "MIME") and the whole line, in case OCR adds or splits words; each starting
/// with a word a name can start with.
fn candidates(tokens: &[&str], name_start: impl Fn(&str) -> bool) -> Vec<String> {
    let mut candidates = Vec::new();
    for i in 0..tokens.len() {
        if name_start(tokens[i]) {
            candidates.push(tokens[i].to_string());
            if i + 1 < tokens.len() {
                candidates.push(format!("{}{}", tokens[i], tokens[i + 1]));
            }
        }
    }
    if tokens.len() == 3 && name_start(tokens[0]) {
        candidates.push(tokens.concat());
    }
    candidates
}

fn support(readings: &[Vec<Sighting>]) -> HashMap<PokemonId, usize> {
    let mut support = HashMap::new();
    for reading in readings {
        let mut seen = HashSet::new();
        for s in reading {
            if seen.insert(s.pokemon) {
                *support.entry(s.pokemon).or_insert(0) += 1;
            }
        }
    }
    support
}

/// The reading to trust among those of all image variants: one with recognized names, then the one most variants
/// agree on (a misreading is usually specific to one variant), then the most recognized names and boxes.
pub fn best(readings: &[Vec<Sighting>]) -> Vec<Sighting> {
    let support = support(readings);
    let require_support = readings.len() >= MIN_READING_SUPPORT;
    let key = |reading: &[Sighting]| {
        let agreeing = readings.iter().filter(|other| same_pokemon(other, reading)).count();
        (!reading.is_empty() as u8, agreeing, reading.len())
    };
    let mut best: &[Sighting] = &[];
    let mut best_key = key(best);
    for reading in readings {
        if require_support
            && !reading.is_empty()
            && !reading.iter().all(|s| support.get(&s.pokemon).copied().unwrap_or(0) >= MIN_READING_SUPPORT)
        {
            continue;
        }
        let k = key(reading);
        if k > best_key {
            best = reading;
            best_key = k;
        }
    }
    with_missed_names(best, readings, &support, key)
}

/// A reading that has the best one's Pokémon in the same order plus others, each read by at least
/// [`MIN_SUPPORT_OF_ADDED_NAME`] variants: with two name boxes, a box that only some variants read is not lost because
/// more variants read the other box alone.
fn with_missed_names<K: Ord>(
    best: &[Sighting],
    readings: &[Vec<Sighting>],
    support: &HashMap<PokemonId, usize>,
    key: impl Fn(&[Sighting]) -> K,
) -> Vec<Sighting> {
    if best.is_empty() {
        return Vec::new();
    }
    let best_pokemon: Vec<PokemonId> = best.iter().map(|s| s.pokemon).collect();
    let mut result: &[Sighting] = best;
    for reading in readings {
        let pokemon: Vec<PokemonId> = reading.iter().map(|s| s.pokemon).collect();
        let adds_supported_names = pokemon.len() > best_pokemon.len()
            && is_subsequence(&best_pokemon, &pokemon)
            && pokemon
                .iter()
                .filter(|p| !best_pokemon.contains(p))
                .all(|p| support.get(p).copied().unwrap_or(0) >= MIN_SUPPORT_OF_ADDED_NAME);
        if adds_supported_names
            && (reading.len() > result.len() || reading.len() == result.len() && key(reading) > key(result))
        {
            result = reading;
        }
    }
    result.to_vec()
}

fn is_subsequence(part: &[PokemonId], whole: &[PokemonId]) -> bool {
    let mut found = 0;
    for p in whole {
        if found < part.len() && part[found] == *p {
            found += 1;
        }
    }
    found == part.len()
}

/// Groups words into text lines: a word belongs to a line if its vertical center lies within that line.
pub fn lines(words: &[Word]) -> Vec<Vec<Word>> {
    let mut sorted = words.to_vec();
    sorted.sort_by_key(|w| w.top);
    let mut lines: Vec<Vec<Word>> = Vec::new();
    let (mut line_top, mut line_bottom) = (0, -1);
    for word in sorted {
        if lines.is_empty() || word.center_y() > line_bottom || word.center_y() < line_top {
            line_top = word.top;
            line_bottom = word.bottom;
            lines.push(Vec::new());
        }
        lines.last_mut().unwrap().push(word);
    }
    for line in &mut lines {
        line.sort_by_key(|w| w.left);
    }
    lines
}

/// Splits a text line into name boxes: since Gen 5 the boxes of double battles, triple battles and hordes stand side
/// by side. Within a box the widest gap (name to gender and level sign) is about four letters; between boxes it is
/// wider.
pub fn boxes(line: &[Word]) -> Vec<Vec<Word>> {
    if line.is_empty() {
        return Vec::new();
    }
    let mut heights: Vec<i32> = line.iter().map(|w| w.bottom - w.top).collect();
    heights.sort_unstable();
    let letter_height = heights[heights.len() / 2].max(1);
    let mut boxes: Vec<Vec<Word>> = Vec::new();
    for word in line {
        let new_box = match boxes.last().and_then(|b| b.last()) {
            None => true,
            Some(last) => word.left - last.right > letter_height * MIN_BOX_GAP_LETTERS,
        };
        if new_box {
            boxes.push(Vec::new());
        }
        boxes.last_mut().unwrap().push(word.clone());
    }
    boxes
}

// ---------------------------------------------------------------------------------------------------------------------
// Move reader

const MAX_MOVES: usize = 4;
/// Move names have up to three words ("Thunder Punch", "Hi Jump Kick").
const MAX_WORDS: usize = 3;
/// The caption before the selected move's type in Gen 1-3 ("TYPE/NORMAL", German "TYP/NORMAL").
const TYPE_CAPTIONS: [&str; 2] = ["TYPE", "TYP"];
/// Shortest abbreviation of a type name that counts as its label ("FIGHT", "ELECTR", "PSYCHC" in Black/White).
const MIN_TYPE_ABBREVIATION: usize = 4;
/// Letters a move name needs for the loose match, see [`loose_move_distance`].
const MIN_LOOSE_MOVE_LENGTH: usize = 10;
/// Half letters by which a loose match must be closer than any other move: two letters.
const LOOSE_MOVE_MARGIN: u32 = 4;
/// Words with fewer letters are icon noise between a type label and its PP ("Or]", "eh", "+").
const MIN_WORD_LETTERS: usize = 3;

/// Reads the moves of your active Pokémon from the game's move selection (the fight menu): up to four move names, in
/// a list (Gen 1-3) or a 2 x 2 grid (since Gen 4). Only damaging moves with a fixed power are known to the ruleset, so
/// status moves are skipped.
///
/// Since Gen 4 every move shows its type as a label next to its PP ("PSYCHIC PP 20/20" under "Psybeam"); Gen 1-3 show
/// the selected move's type after "TYPE/". Such labels are not moves.
pub struct MoveReader {
    /// Normalized move name → move id, in move id order (first one wins).
    moves_by_name: Vec<(String, u32)>,
    type_names: Vec<String>,
    pp_counter: Regex,
}

/// A move name found in words `start` (inclusive) to `end` (exclusive).
#[derive(Debug, Clone, Copy)]
struct MoveMatch {
    move_id: u32,
    start: usize,
    end: usize,
}

impl MoveReader {
    pub fn new(ruleset: &Ruleset, language: Language) -> MoveReader {
        // Older games abbreviate or join words ("ThunderPunch", "DoubleSlap"); without spaces they match again.
        let mut moves_by_name: Vec<(String, u32)> = Vec::new();
        let mut seen = HashSet::new();
        for (&id, m) in &ruleset.moves {
            let key = normalize(m.name(language));
            if seen.insert(key.clone()) {
                moves_by_name.push((key, id));
            }
        }
        let type_names = ruleset
            .type_chart
            .types()
            .iter()
            .map(|&t| normalize(&ruleset.type_chart.name(t, language)))
            .collect();
        MoveReader { moves_by_name, type_names, pp_counter: Regex::new("[0-9OoIlSs]{1,2}/[0-9OoIlSs]{1,2}").unwrap() }
    }

    /// Move ids in reading order (left to right, top to bottom), without duplicates; every text colour is tried.
    pub fn read(&self, recognizer: &mut dyn TextRecognizer, image: &RgbImage) -> Result<Vec<u32>, String> {
        let mut best = Vec::new();
        for color in DARK_AND_LIGHT {
            for join_strokes in [false, true] {
                for prepared in preprocess::prepare(image, color, join_strokes) {
                    let moves = self.moves(&recognizer.read(&prepared)?);
                    if moves.len() > best.len() {
                        best = moves;
                    }
                }
            }
        }
        Ok(best)
    }

    fn moves(&self, words: &[Word]) -> Vec<u32> {
        let mut moves = Vec::new();
        for line in lines(words) {
            for b in boxes(&line) {
                for segment in self.without_type_labels(&b, &line) {
                    for id in self.match_all(&segment) {
                        if !moves.contains(&id) && moves.len() < MAX_MOVES {
                            moves.push(id);
                        }
                    }
                }
            }
        }
        moves
    }

    /// The words of a box split at its type labels, which are left out.
    fn without_type_labels(&self, b: &[Word], line: &[Word]) -> Vec<Vec<String>> {
        let mut segments = Vec::new();
        let mut segment = Vec::new();
        for word in b {
            let index = line.iter().position(|w| w == word).unwrap_or(0);
            if self.is_type_label(line, index) {
                segments.push(std::mem::take(&mut segment));
            } else {
                segment.push(word.text.clone());
            }
        }
        segments.push(segment);
        segments
    }

    /// A type name next to a PP counter in its line (skipping OCR noise of icons in between), or after "TYPE/".
    fn is_type_label(&self, line: &[Word], index: usize) -> bool {
        if !self.is_type_name(&line[index].text) {
            return false;
        }
        let before = self.neighbour(line, index, -1);
        let after = self.neighbour(line, index, 1);
        before.is_some_and(|w| self.is_pp_counter(w))
            || after.is_some_and(|w| self.is_pp_counter(w))
            || before.is_some_and(|w| TYPE_CAPTIONS.contains(&normalize(&w.text).as_str()))
    }

    /// The nearest word in this direction that is a PP counter or has [`MIN_WORD_LETTERS`] letters or more.
    fn neighbour<'a>(&self, line: &'a [Word], index: usize, step: isize) -> Option<&'a Word> {
        let mut i = index as isize + step;
        while i >= 0 && (i as usize) < line.len() {
            let word = &line[i as usize];
            if self.is_pp_counter(word) || normalize(&word.text).len() >= MIN_WORD_LETTERS {
                return Some(word);
            }
            i += step;
        }
        None
    }

    fn is_pp_counter(&self, word: &Word) -> bool {
        normalize(&word.text) == "PP" || self.pp_counter.is_match(&word.text)
    }

    fn is_type_name(&self, text: &str) -> bool {
        let candidate = normalize(text);
        candidate.len() >= 3
            && self.type_names.iter().any(|t| {
                ocr_distance(&candidate, t) <= move_max_distance(t.len())
                    || (candidate.len() >= MIN_TYPE_ABBREVIATION && t.starts_with(&candidate))
            })
    }

    /// Every move in these adjacent words, in reading order: the best match first, then the words left and right of
    /// it. Since Gen 4 two moves can stand in one box ("Flamethrower Earthquake" in HeartGold/SoulSilver).
    pub fn match_all(&self, words: &[String]) -> Vec<u32> {
        let Some(best) = self.best_match(words) else {
            return Vec::new();
        };
        let mut moves = self.match_all(&words[..best.start]);
        moves.push(best.move_id);
        moves.extend(self.match_all(&words[best.end..]));
        moves
    }

    /// The best match among runs of up to [`MAX_WORDS`] adjacent words: "PP 35/35" next to a name is ignored.
    pub fn match_words(&self, words: &[String]) -> Option<u32> {
        self.best_match(words).map(|m| m.move_id)
    }

    fn best_match(&self, words: &[String]) -> Option<MoveMatch> {
        let mut best = None;
        let mut best_distance = u32::MAX;
        let mut best_length = 0;
        for start in 0..words.len() {
            let mut text = String::new();
            for end in start..words.len().min(start + MAX_WORDS) {
                text.push_str(&words[end]);
                let candidate = normalize(&text);
                if candidate.len() < 3 {
                    continue;
                }
                let Some((name, id)) = self.find(&candidate) else {
                    continue;
                };
                let distance = ocr_distance(&candidate, name);
                // On a tie the longer name wins: "Thunder Punch" is not "Thunder" with an extra word.
                if distance < best_distance || (distance == best_distance && name.len() > best_length) {
                    best = Some(MoveMatch { move_id: id, start, end: end + 1 });
                    best_distance = distance;
                    best_length = name.len();
                }
            }
        }
        best
    }

    /// The move this text names: the closest name within [`move_max_distance`], the longer one on a tie. Without one, a
    /// long name may be further off if no other move comes close ([`loose_move_distance`]): pixel fonts are misread by
    /// several letters ("Dreaming Kiss" for Draining Kiss).
    fn find(&self, candidate: &str) -> Option<(&str, u32)> {
        let mut strict: Option<&(String, u32)> = None;
        let mut strict_distance = u32::MAX;
        let mut closest: Option<&(String, u32)> = None;
        let mut closest_distance = u32::MAX;
        let mut second_distance = u32::MAX;
        for entry in &self.moves_by_name {
            let distance = ocr_distance(candidate, &entry.0);
            let length = entry.0.len();
            if distance <= move_max_distance(length)
                && (distance < strict_distance || (distance == strict_distance && length > strict.unwrap().0.len()))
            {
                strict = Some(entry);
                strict_distance = distance;
            }
            if distance < closest_distance {
                second_distance = closest_distance;
                closest = Some(entry);
                closest_distance = distance;
            } else if distance < second_distance {
                second_distance = distance;
            }
        }
        if let Some((name, id)) = strict {
            return Some((name, *id));
        }
        let (name, id) = closest?;
        let loose = closest_distance <= loose_move_distance(name.len())
            && second_distance.saturating_sub(closest_distance) >= LOOSE_MOVE_MARGIN;
        loose.then_some((name.as_str(), *id))
    }
}

/// In half letters: a quarter of the letters of a name of [`MIN_LOOSE_MOVE_LENGTH`] letters or more may be misread,
/// none beyond [`move_max_distance`] for shorter names.
fn loose_move_distance(name_length: usize) -> u32 {
    if name_length < MIN_LOOSE_MOVE_LENGTH { move_max_distance(name_length) } else { name_length as u32 / 2 }
}

/// In half letters: one wrong letter at most, none for short names. Stricter than for Pokémon names, because a wrong
/// move would end up in your team; the type labels next to the moves ("POISON") would otherwise match moves.
fn move_max_distance(name_length: usize) -> u32 {
    match name_length {
        0..=3 => 0,
        4..=5 => 1,
        _ => 2,
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Battle monitor

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Waiting,
    InBattle,
    Error,
}

/// What the monitor tells the screen; `active`: the player's Pokémon read in their own name boxes, left to right.
#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    pub state: State,
    pub message: String,
    pub foes: Vec<Sighting>,
    pub active: Vec<PokemonId>,
}

impl Update {
    fn new(state: State, message: &str, foes: Vec<Sighting>, active: Vec<PokemonId>) -> Update {
        Update { state, message: message.to_string(), foes, active }
    }

    fn waiting() -> Update {
        Update::new(State::Waiting, "Waiting for a battle", Vec::new(), Vec::new())
    }

    /// Same state, message and Pokémon; differences in the raw OCR text do not count.
    fn same_as(&self, other: &Update) -> bool {
        self.state == other.state
            && self.message == other.message
            && same_pokemon(&self.foes, &other.foes)
            && self.active == other.active
    }
}

pub const RECENT_READINGS: usize = 4;
pub const STABLE_READINGS: usize = 3;
pub const OWN_RECENT_READINGS: usize = 3;
pub const OWN_STABLE_READINGS: usize = 2;
/// A double battle has two of the player's Pokémon on the field.
pub const MAX_ACTIVE: usize = 2;
/// Learned letter shapes are written this often while scanning, and when the monitor stops.
const GLYPH_SAVE_INTERVAL: Duration = Duration::from_secs(60);

/// The scanning logic of the monitor, without the thread: tests drive it directly.
///
/// Auto-detection: a battle starts (or its opponents change) when the same Pokémon are read in at least
/// [`STABLE_READINGS`] of the last [`RECENT_READINGS`] scans. Once detected, the opponents stay on screen across menus,
/// bag, switching and empty scans until another Pokémon is clearly read [`STABLE_READINGS`] times or the user resets.
/// A manual scan shows whatever it finds and stays until auto-detection sees a new battle or the user resets.
///
/// If areas of the player's own name boxes are selected, each Pokémon read there in [`OWN_STABLE_READINGS`] of the
/// last [`OWN_RECENT_READINGS`] scans is one of the player's active ones.
pub struct MonitorCore {
    screen: Box<dyn ScreenSource>,
    regions: Vec<CaptureRegion>,
    own_regions: Vec<CaptureRegion>,
    scanner: BattleScanner,
    listener: Box<dyn FnMut(&Update) + Send>,
    current: Update,
    recent_readings: VecDeque<Vec<Sighting>>,
    recent_own: VecDeque<Vec<PokemonId>>,
    active: Vec<PokemonId>,
    team: Preferred,
    last_captures: Arc<Mutex<Vec<RgbImage>>>,
    /// Last scanned image and reading per opponent region, so static frames skip OCR.
    region_cache: Vec<Option<(RgbImage, Vec<Sighting>)>>,
    /// Last scanned image and reading per own region.
    own_cache: Vec<Option<(RgbImage, Vec<Sighting>)>>,
}

impl MonitorCore {
    pub fn new(
        screen: Box<dyn ScreenSource>,
        regions: Vec<CaptureRegion>,
        own_regions: Vec<CaptureRegion>,
        scanner: BattleScanner,
        listener: Box<dyn FnMut(&Update) + Send>,
    ) -> MonitorCore {
        assert!(!regions.is_empty(), "At least one capture region is required");
        let region_cache = vec![None; regions.len()];
        let own_cache = vec![None; own_regions.len()];
        MonitorCore {
            screen,
            regions,
            own_regions,
            scanner,
            listener,
            current: Update::waiting(),
            recent_readings: VecDeque::new(),
            recent_own: VecDeque::new(),
            active: Vec::new(),
            team: Preferred::none(),
            last_captures: Arc::new(Mutex::new(Vec::new())),
            region_cache,
            own_cache,
        }
    }

    pub fn current(&self) -> &Update {
        &self.current
    }

    pub fn set_team(&mut self, team: Preferred) {
        if self.team != team {
            self.team = team;
            self.own_cache.fill(None);
        }
    }

    fn clear_caches(&mut self) {
        self.region_cache.fill(None);
        self.own_cache.fill(None);
        self.scanner.clear_cache();
    }

    /// One auto-detection step.
    pub fn poll(&mut self) {
        let sightings = match self.read(false) {
            Ok(sightings) => sightings,
            Err(e) => return self.failed("Reading the screen failed", &e),
        };
        let recognized = !sightings.is_empty();
        self.recent_readings.push_back(sightings.clone());
        if self.recent_readings.len() > RECENT_READINGS {
            self.recent_readings.pop_front();
        }
        let agreeing = self.recent_readings.iter().filter(|r| same_pokemon(r, &sightings)).count();
        let active = self.active.clone();
        let current = self.current.clone();
        if recognized {
            if agreeing >= STABLE_READINGS {
                self.publish(Update::new(State::InBattle, "In battle", sightings, active));
            } else if current.state == State::InBattle {
                self.publish(Update::new(current.state, &current.message, current.foes, active));
            }
        } else if current.state == State::Error {
            self.publish(if current.foes.is_empty() {
                Update::waiting()
            } else {
                Update::new(State::InBattle, "In battle", current.foes, active)
            });
        } else if current.state == State::InBattle {
            self.publish(Update::new(current.state, &current.message, current.foes, active));
        }
    }

    /// Reads the screen now and shows the result even if auto-detection would not count it as a battle.
    pub fn manual_scan(&mut self) {
        self.clear_caches();
        match self.read(true) {
            Ok(sightings) if sightings.is_empty() => {
                let current = self.current.clone();
                let active = self.active.clone();
                self.publish(Update::new(
                    current.state,
                    "Scan found no Pokémon name - use Add to pick one",
                    current.foes,
                    active,
                ));
            }
            Ok(sightings) => {
                let active = self.active.clone();
                self.publish(Update::new(State::InBattle, "Scanned manually", sightings, active));
            }
            Err(e) => self.failed("Reading the screen failed", &e),
        }
    }

    /// Forgets the current battle and goes back to waiting for the next one.
    pub fn reset(&mut self) {
        self.recent_readings.clear();
        self.active.clear();
        self.recent_own.clear();
        self.clear_caches();
        self.publish(Update::waiting());
    }

    fn failed(&mut self, what: &str, error: &str) {
        log::error!("{what}: {error}");
        let current = self.current.clone();
        self.publish(Update::new(State::Error, &format!("{what}: {error}"), current.foes, current.active));
    }

    /// Scans every region and keeps the reading with the most recognized names (first region on a tie); the player's
    /// own areas the same way. Regions whose image did not meaningfully change since the last scan reuse their previous
    /// reading instead of running OCR again.
    fn read(&mut self, force: bool) -> Result<Vec<Sighting>, String> {
        let mut captures = Vec::with_capacity(self.regions.len() + self.own_regions.len());
        let mut readings = Vec::with_capacity(self.regions.len());
        for i in 0..self.regions.len() {
            let region = self.regions[i];
            let image = self.screen.capture(&region)?;
            let found = if !force
                && let Some((prev, cached)) = &self.region_cache[i]
                && images_similar(prev, &image)
            {
                cached.clone()
            } else {
                let scanned = self.scanner.scan(&image, &Preferred::none())?;
                self.region_cache[i] = Some((image.clone(), scanned.clone()));
                scanned
            };
            readings.push(found);
            captures.push(image);
        }
        let foes = most_names(readings);
        // Only spend OCR on the player's own name boxes when a team is configured and a battle is active (or forced).
        let in_battle = self.current.state == State::InBattle || !foes.is_empty();
        let scan_own = !self.own_regions.is_empty() && !self.team.is_empty() && (in_battle || force);
        let need_own_preview = !self.own_regions.is_empty()
            && (force || self.last_captures.lock().unwrap_or_else(|e| e.into_inner()).len() < self.regions.len() + self.own_regions.len());
        if scan_own {
            let mut own_readings = Vec::with_capacity(self.own_regions.len());
            let team = self.team.clone();
            for i in 0..self.own_regions.len() {
                let region = self.own_regions[i];
                let image = self.screen.capture(&region)?;
                let found = if !force
                    && let Some((prev, cached)) = &self.own_cache[i]
                    && images_similar(prev, &image)
                {
                    cached.clone()
                } else {
                    let scanned = self.scanner.scan(&image, &team)?;
                    self.own_cache[i] = Some((image.clone(), scanned.clone()));
                    scanned
                };
                own_readings.push(found);
                captures.push(image);
            }
            let mut own: Vec<PokemonId> = Vec::new();
            for s in most_names(own_readings) {
                if !own.contains(&s.pokemon) && own.len() < MAX_ACTIVE {
                    own.push(s.pokemon);
                }
            }
            self.read_own(own);
        } else if need_own_preview {
            for &region in &self.own_regions {
                if let Ok(image) = self.screen.capture(&region) {
                    captures.push(image);
                }
            }
        } else if !self.own_regions.is_empty() {
            // Keep the last preview captures for own_regions without re-capturing every tick while idle.
            let prev = self.last_captures.lock().unwrap_or_else(|e| e.into_inner());
            if prev.len() > self.regions.len() {
                captures.extend_from_slice(&prev[self.regions.len()..]);
            }
        }
        *self.last_captures.lock().unwrap_or_else(|e| e.into_inner()) = captures;
        Ok(foes)
    }

    /// Each Pokémon in two of the last three own readings is an active one; single misreads are not. They are ordered
    /// by their mean position in the readings (upper box first). Without any, the active ones stay (a menu may cover
    /// the boxes).
    fn read_own(&mut self, reading: Vec<PokemonId>) {
        self.recent_own.push_back(reading);
        if self.recent_own.len() > OWN_RECENT_READINGS {
            self.recent_own.pop_front();
        }
        let mut count: Vec<(PokemonId, usize, usize)> = Vec::new(); // pokemon, count, position sum; newest first
        for recent in self.recent_own.iter().rev() {
            for (i, p) in recent.iter().enumerate() {
                match count.iter_mut().find(|(q, _, _)| q == p) {
                    Some(entry) => {
                        entry.1 += 1;
                        entry.2 += i;
                    }
                    None => count.push((*p, 1, i)),
                }
            }
        }
        let mut stable: Vec<(PokemonId, f64)> = count
            .into_iter()
            .filter(|(_, n, _)| *n >= OWN_STABLE_READINGS)
            .map(|(p, n, sum)| (p, sum as f64 / n as f64))
            .collect();
        stable.sort_by(|a, b| a.1.total_cmp(&b.1)); // stable sort: ties keep the newest order
        let stable: Vec<PokemonId> = stable.into_iter().take(MAX_ACTIVE).map(|(p, _)| p).collect();
        if !stable.is_empty() {
            self.active = stable;
        }
    }

    fn publish(&mut self, update: Update) {
        if !update.same_as(&self.current) {
            self.current = update;
            (self.listener)(&self.current);
        }
    }
}

/// The reading with the most recognized names; the first one on a tie.
fn most_names(readings: Vec<Vec<Sighting>>) -> Vec<Sighting> {
    let mut best: Option<Vec<Sighting>> = None;
    for reading in readings {
        if best.as_ref().is_none_or(|b| reading.len() > b.len()) {
            best = Some(reading);
        }
    }
    best.unwrap_or_default()
}

enum Command {
    ScanNow,
    Reset,
    SetTeam(Preferred),
    Stop,
}

/// Scans the selected screen areas in the background and notifies the listener whenever the battle situation changes
/// (Observer). All scanning runs on one worker thread, which is also the thread the listener is called on.
pub struct BattleMonitor {
    commands: Sender<Command>,
    worker: Option<JoinHandle<()>>,
    last_captures: Arc<Mutex<Vec<RgbImage>>>,
}

impl BattleMonitor {
    /// Starts scanning every `interval`; `glyphs`: the learned letter shapes and where to save them.
    pub fn start(mut core: MonitorCore, interval: Duration, glyphs: Option<(Arc<GlyphFont>, PathBuf)>) -> BattleMonitor {
        let (commands, receiver) = mpsc::channel();
        let last_captures = core.last_captures.clone();
        let worker = std::thread::Builder::new()
            .name("battle-monitor".into())
            .spawn(move || {
                let current = core.current.clone();
                (core.listener)(&current);
                let save = |glyphs: &Option<(Arc<GlyphFont>, PathBuf)>| {
                    if let Some((font, file)) = glyphs
                        && let Err(e) = font.save(file) {
                            log::warn!("Cannot save learned letters to {}: {e}", file.display());
                        }
                };
                let mut next_poll = Instant::now();
                let mut next_save = Instant::now() + GLYPH_SAVE_INTERVAL;
                loop {
                    let wait = next_poll.saturating_duration_since(Instant::now());
                    match receiver.recv_timeout(wait) {
                        Ok(Command::ScanNow) => core.manual_scan(),
                        Ok(Command::Reset) => core.reset(),
                        Ok(Command::SetTeam(team)) => core.set_team(team),
                        Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {
                            core.poll();
                            next_poll = Instant::now() + interval; // fixed delay after each scan
                        }
                    }
                    if Instant::now() >= next_save {
                        save(&glyphs);
                        next_save = Instant::now() + GLYPH_SAVE_INTERVAL;
                    }
                }
                save(&glyphs);
            })
            .expect("cannot start the battle monitor thread");
        BattleMonitor { commands, worker: Some(worker), last_captures }
    }

    /// Reads the screen now and shows the result even if auto-detection would not count it as a battle.
    pub fn scan_now(&self) {
        let _ = self.commands.send(Command::ScanNow);
    }

    /// Forgets the current battle and goes back to waiting for the next one.
    pub fn reset(&self) {
        let _ = self.commands.send(Command::Reset);
    }

    /// The player's team and its nicknames: in the own name boxes they are found despite more misread letters.
    pub fn set_team(&self, team: Preferred) {
        let _ = self.commands.send(Command::SetTeam(team));
    }

    /// The screenshots of the last scan, one per region, for the capture preview.
    pub fn last_captures(&self) -> Vec<RgbImage> {
        self.last_captures.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Drop for BattleMonitor {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
        if let Some(worker) = self.worker.take() {
            // A scan in progress finishes first; the OCR engine must not be in use any more after this.
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ruleset::tests::species;
    use crate::ruleset::{PokemonType, TypeChart};
    use std::collections::BTreeMap;

    fn ruleset(names: &[(u32, &str)]) -> Ruleset {
        let mut all = BTreeMap::new();
        for &(id, name) in names {
            all.insert(id, species(name, &[PokemonType::Normal], [50; 6]));
        }
        Ruleset {
            id: "test".into(),
            type_chart: TypeChart::new(
                [(PokemonType::Normal, crate::ruleset::tests::names("Normal"))].into_iter().collect(),
                BTreeMap::new(),
            )
            .unwrap(),
            species: all,
            moves: BTreeMap::new(),
        }
    }

    fn matcher() -> NameMatcher {
        NameMatcher::new(
            &ruleset(&[(94, "Gengar"), (52, "Meowth"), (13, "Weedle"), (122, "Mr. Mime"), (29, "Nidoran♀"), (63, "Abra"), (445, "Garchomp")]),
            Language::En,
            None,
        )
    }

    #[test]
    fn normalize_keeps_capital_letters_only() {
        assert_eq!(normalize("Mr. Mime"), "MRMIME");
        assert_eq!(normalize("Nidoran♀"), "NIDORAN");
        assert_eq!(normalize("Flabébé"), "FLABEBE");
        assert_eq!(normalize("G3NG0R"), "GNGOR");
        assert_eq!(normalize("5HELL8"), "SHELLB");
    }

    #[test]
    fn ocr_distance_counts_look_alikes_as_half_letters() {
        assert_eq!(ocr_distance("GENGAR", "GENGAR"), 0);
        assert_eq!(ocr_distance("GENGAP", "GENGAR"), 2);
        assert_eq!(ocr_distance("HEEDLE", "WEEDLE"), 1);
        assert_eq!(ocr_distance("GENGA", "GENGAR"), 2);
    }

    #[test]
    fn matches_misread_names() {
        let m = matcher();
        assert_eq!(m.match_name("GENGAP").unwrap().pokemon, PokemonId::of(94));
        assert_eq!(m.match_name("Mecuth").unwrap().pokemon, PokemonId::of(52));
        assert_eq!(m.match_name("MR. MIME").unwrap().pokemon, PokemonId::of(122));
        assert!(m.match_name("Abro").is_none(), "4 letters allow a look-alike only");
        assert!(m.match_name("Lv").is_none());
    }

    #[test]
    fn near_name_keeps_the_game_spelling() {
        let m = matcher();
        assert_eq!(m.near_name("NIDORAN", 0), Some("Nidoran♀"));
        assert_eq!(m.near_name("HEEDLE", 1), Some("Weedle"));
        assert_eq!(m.near_name("XEEDLE", 1), None);
    }

    #[test]
    fn preferred_names_match_loosely() {
        let m = matcher();
        assert!(m.match_name("GXRCHXXP").is_none());
        let team = Preferred::of_species([445, 94]);
        assert_eq!(m.match_preferred("GXRCHXXP", &team).unwrap().pokemon, PokemonId::of(445));
        let mut nicknames = BTreeMap::new();
        nicknames.insert("Chompy".to_string(), PokemonId::of(445));
        let team = Preferred { species: HashSet::new(), nicknames };
        assert_eq!(m.match_preferred("CHOMPY", &team).unwrap().pokemon, PokemonId::of(445));
    }

    fn scanner(capital_names: bool) -> BattleScanner {
        struct Nothing;
        impl TextRecognizer for Nothing {
            fn read(&mut self, _: &GrayImage) -> Result<Vec<Word>, String> {
                Ok(Vec::new())
            }
        }
        BattleScanner::new(
            Box::new(Nothing),
            Arc::new(matcher()),
            ScannerOptions { capital_names, ..ScannerOptions::default() },
            None,
        )
    }

    #[test]
    fn a_box_with_level_and_gender_is_read() {
        let s = scanner(true);
        let line = vec![Word::new("GENGAR", 0, 0, 60, 10), Word::new("♂", 64, 0, 70, 10), Word::new("Lv32", 80, 0, 110, 10)];
        assert_eq!(s.to_sighting(&line, &Preferred::none()).unwrap(), Sighting::new("GENGAR ♂ Lv32", PokemonId::of(94)));
        let mixed = vec![Word::new("Gengar", 0, 0, 60, 10)];
        assert!(s.to_sighting(&mixed, &Preferred::none()).is_none(), "capital names only");
        let pair = vec![Word::new("MR.", 0, 0, 20, 10), Word::new("MIME", 24, 0, 60, 10)];
        assert_eq!(s.to_sighting(&pair, &Preferred::none()).unwrap().pokemon, PokemonId::of(122));
    }

    #[test]
    fn lines_and_boxes_split_double_battles() {
        let words = vec![
            Word::new("GENGAR", 0, 0, 60, 10),
            Word::new("Lv32", 70, 1, 100, 11),
            Word::new("MEOWTH", 200, 0, 260, 10),
            Word::new("ABRA", 0, 40, 40, 50),
        ];
        let lines = lines(&words);
        assert_eq!(lines.len(), 2);
        let boxes = boxes(&lines[0]);
        assert_eq!(boxes.len(), 2);
        assert_eq!(boxes[0].len(), 2);
    }

    fn reading(ids: &[u32]) -> Vec<Sighting> {
        ids.iter().map(|&id| Sighting::new("x", PokemonId::of(id))).collect()
    }

    #[test]
    fn the_reading_most_variants_agree_on_wins() {
        let readings = vec![reading(&[1, 2]), reading(&[3]), reading(&[3]), reading(&[]), reading(&[1])];
        // [1, 2]: 2 is read only once, so the reading lacks support; [3] is agreed on twice.
        assert_eq!(best(&readings), reading(&[3]));
    }

    #[test]
    fn a_missed_name_is_added_if_supported() {
        let readings = vec![reading(&[1]), reading(&[1]), reading(&[1]), reading(&[1, 2]), reading(&[1, 2])];
        assert_eq!(best(&readings), reading(&[1, 2]));
    }

    struct FixedScreen;
    impl ScreenSource for FixedScreen {
        fn capture(&mut self, region: &CaptureRegion) -> Result<RgbImage, String> {
            Ok(RgbImage::filled(region.width as usize, region.height as usize, 0xFFFFFF))
        }
    }

    /// A recognizer that reads one script entry per image; each scan reads 2 colours × 2 joins × prepared images.
    struct Script(Arc<Mutex<Vec<Word>>>);
    impl TextRecognizer for Script {
        fn read(&mut self, _: &GrayImage) -> Result<Vec<Word>, String> {
            Ok(self.0.lock().unwrap().clone())
        }
    }

    #[test]
    fn a_battle_is_detected_after_stable_readings_and_kept_on_empty_scans() {
        let words = Arc::new(Mutex::new(vec![Word::new("GENGAR", 0, 0, 60, 10)]));
        let updates = Arc::new(Mutex::new(Vec::new()));
        let sink = updates.clone();
        let scanner = BattleScanner::new(
            Box::new(Script(words.clone())),
            Arc::new(matcher()),
            ScannerOptions::default(),
            None,
        );
        let mut core = MonitorCore::new(
            Box::new(FixedScreen),
            vec![CaptureRegion::new(0, 0, 64, 64).unwrap()],
            Vec::new(),
            scanner,
            Box::new(move |u: &Update| sink.lock().unwrap().push(u.clone())),
        );
        core.poll();
        core.poll();
        assert_eq!(core.current().state, State::Waiting);
        core.poll();
        assert_eq!(core.current().state, State::InBattle);
        assert_eq!(core.current().foes[0].pokemon, PokemonId::of(94));
        words.lock().unwrap().clear();
        core.poll();
        assert_eq!(core.current().state, State::InBattle, "kept across empty scans");
        core.manual_scan();
        assert_eq!(core.current().message, "Scan found no Pokémon name - use Add to pick one");
        core.reset();
        assert_eq!(core.current().state, State::Waiting);
        assert_eq!(updates.lock().unwrap().len(), 3);
    }

    #[test]
    fn fragments_of_other_text_are_not_names() {
        let matcher = NameMatcher::new(&ruleset(&[(475, "Gallade")]), Language::En, None);
        assert_eq!(matcher.match_name("lla de").map(|m| m.pokemon.species), None);
        assert_eq!(matcher.match_name("GALADE").map(|m| m.pokemon.species), Some(475));
        assert_eq!(matcher.match_name("GALLADE").map(|m| m.pokemon.species), Some(475));
    }

    #[test]
    fn tiles_overlap_by_half_and_reach_the_edge() {
        assert_eq!(tile_starts(100, 40), vec![0, 20, 40, 60]);
        assert_eq!(tile_starts(30, 40), vec![0]);
        assert_eq!(tile_starts(90, 40), vec![0, 20, 40, 50]);
    }

    #[test]
    fn plain_tiles_are_skipped() {
        assert!(is_plain(&RgbImage::filled(50, 20, 0)));
        let mut image = RgbImage::filled(50, 20, 0xFFFFFF);
        image.set(3, 0, 0);
        assert!(!is_plain(&image));
    }

    #[test]
    fn unchanged_frames_skip_ocr_and_manual_scan_forces_rescan() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct CountingRecognizer {
            calls: Arc<AtomicUsize>,
            words: Arc<Mutex<Vec<Word>>>,
        }
        impl TextRecognizer for CountingRecognizer {
            fn read(&mut self, _: &GrayImage) -> Result<Vec<Word>, String> {
                self.calls.fetch_add(1, Ordering::Relaxed);
                Ok(self.words.lock().unwrap().clone())
            }
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let words = Arc::new(Mutex::new(vec![Word::new("GENGAR", 0, 0, 60, 10)]));
        let scanner = BattleScanner::new(
            Box::new(CountingRecognizer { calls: calls.clone(), words }),
            Arc::new(matcher()),
            ScannerOptions::default(),
            None,
        );
        let mut core = MonitorCore::new(
            Box::new(FixedScreen),
            vec![CaptureRegion::new(0, 0, 64, 64).unwrap()],
            vec![CaptureRegion::new(0, 64, 64, 64).unwrap()],
            scanner,
            Box::new(|_| {}),
        );
        // Poll 1: opponent region is scanned; own_region is skipped because team is empty.
        core.poll();
        let after_first = calls.load(Ordering::Relaxed);
        assert!(after_first > 0);
        // Polls 2 & 3 on identical pixels reuse the cached reading without calling the recognizer again.
        core.poll();
        core.poll();
        assert_eq!(calls.load(Ordering::Relaxed), after_first, "static frame must not re-run OCR");
        assert_eq!(core.current().state, State::InBattle);
        // Manual scan clears caches and runs OCR again.
        core.manual_scan();
        assert!(calls.load(Ordering::Relaxed) > after_first, "manual scan must force a fresh OCR pass");
    }

    #[test]
    fn scanner_early_exits_after_matching_color_and_deduplicates_variants() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct CountingRecognizer {
            calls: Arc<AtomicUsize>,
        }
        impl TextRecognizer for CountingRecognizer {
            fn read(&mut self, _: &GrayImage) -> Result<Vec<Word>, String> {
                self.calls.fetch_add(1, Ordering::Relaxed);
                Ok(vec![Word::new("GENGAR", 0, 0, 60, 10)])
            }
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let mut scanner = BattleScanner::new(
            Box::new(CountingRecognizer { calls: calls.clone() }),
            Arc::new(matcher()),
            ScannerOptions::default(),
            None,
        );
        // A clean dark-on-light box: Dark text produces variants that match immediately, skipping Light completely.
        let img = crate::ocr::preprocess::tests::name_box(6, 1);
        let found = scanner.scan(&img, &Preferred::none()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].pokemon, PokemonId::of(94));
        // Without early exit & dedup, 2 colors × 2 joins × variants would invoke OCR many more times.
        assert!(calls.load(Ordering::Relaxed) <= 3, "expected early exit, got {} OCR calls", calls.load(Ordering::Relaxed));
    }

    #[test]
    fn images_similar_detects_small_name_changes() {
        let a = RgbImage::filled(200, 100, 0x202020);
        let mut b = a.clone();
        assert!(images_similar(&a, &b));
        // Changing a 14×10 block (like two letters of a Pokémon name) must invalidate similarity.
        for y in 20..30 {
            for x in 40..54 {
                b.set(x, y, 0xFFFFFF);
            }
        }
        assert!(!images_similar(&a, &b));
    }
}
