//! The letter shapes of one game's font, learned on the user's own screen. Tesseract misreads some pixel fonts in a
//! consistent way (Black/White "Ramoth" as "kanoth" in every mode), although the letters are clean and separate after
//! preprocessing. So whenever Tesseract reads a word that is exactly a Pokémon name, the shapes of its letters are
//! stored under the letters of that name; later scans also read by matching shapes against them.
//!
//! Shapes are compared on a small grid, together with their position on the line (so "o" and "O" or "," and "'"
//! differ): relative to the word's top line and baseline. Nothing of the games ships with the application: the shapes
//! come from the user's emulator window and stay on their computer.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::preprocess::shapes;
use super::{GrayImage, Word};

pub const GRID_WIDTH: usize = 8;
pub const GRID_HEIGHT: usize = 12;
/// Share of the grid cells two shapes of one letter may differ in (smoothing and binarization vary).
const MAX_DIFFERENCE: f64 = 0.15;
/// Largest difference of top, bottom and width of two shapes of one letter, in letter heights.
const MAX_METRIC_DIFFERENCE: f64 = 0.2;
/// Shapes differing in at most this many grid cells from a stored one add nothing new.
const SAME_SHAPE: u32 = 3;
/// Kept shapes per letter: the text/background limits and scale factors of the preprocessing all look different.
const MAX_SHAPES_PER_LETTER: usize = 8;
/// A grid cell is set if this share of its pixels is text.
const MIN_COVERAGE: f64 = 0.35;
/// A gap of this many letter heights starts a new word (letters of pixel fonts are one or two pixels apart).
const WORD_GAP: f64 = 0.35;
/// Shapes of one letter overlap horizontally by at least this share of the narrower one (broken strokes).
const MIN_LETTER_OVERLAP: f64 = 0.5;
const MIN_LETTER_HEIGHT: i32 = 4;
pub const UNKNOWN: char = '?';

/// One learned shape: `top` distance of its top from the word's top line, `bottom` distance of its bottom from the
/// baseline (descenders positive), `width`, all in letter heights; `bits` the grid of its bounding box, row by row.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Glyph {
    top: f64,
    bottom: f64,
    width: f64,
    bits: [u64; 2],
}

impl Glyph {
    fn difference(&self, other: &Glyph) -> u32 {
        (self.bits[0] ^ other.bits[0]).count_ones() + (self.bits[1] ^ other.bits[1]).count_ones()
    }

    fn similar_metrics(&self, other: &Glyph) -> bool {
        (self.top - other.top).abs() <= MAX_METRIC_DIFFERENCE
            && (self.bottom - other.bottom).abs() <= MAX_METRIC_DIFFERENCE
            && (self.width - other.width).abs() <= MAX_METRIC_DIFFERENCE
    }
}

/// A letter-sized box of text pixels on a line of a prepared image; bounds inclusive.
#[derive(Debug, Clone, Copy)]
struct Cell {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Cell {
    fn center_x(&self) -> i32 {
        (self.left + self.right) / 2
    }

    fn center_y(&self) -> i32 {
        (self.top + self.bottom) / 2
    }

    fn union(&self, other: &Cell) -> Cell {
        Cell {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

#[derive(Default)]
struct Shapes {
    /// Letters in the order they were first learned, each with its shapes (oldest first).
    letters: Vec<(char, Vec<Glyph>)>,
    changed: bool,
}

impl Shapes {
    fn add(&mut self, letter: char, glyph: Glyph) {
        let index = match self.letters.iter().position(|(l, _)| *l == letter) {
            Some(index) => index,
            None => {
                self.letters.push((letter, Vec::new()));
                self.letters.len() - 1
            }
        };
        let shapes = &mut self.letters[index].1;
        if shapes.iter().any(|known| known.difference(&glyph) <= SAME_SHAPE && known.similar_metrics(&glyph)) {
            return;
        }
        if shapes.len() == MAX_SHAPES_PER_LETTER {
            shapes.remove(0); // the oldest: the emulator window may have been resized since
        }
        shapes.push(glyph);
        self.changed = true;
    }

    fn classify(&self, shape: &Glyph) -> char {
        let mut best = UNKNOWN;
        let mut best_difference = ((GRID_WIDTH * GRID_HEIGHT) as f64 * MAX_DIFFERENCE) as u32;
        for (letter, glyphs) in &self.letters {
            for known in glyphs {
                let difference = known.difference(shape);
                if difference <= best_difference
                    && known.similar_metrics(shape)
                    && (difference < best_difference || best == UNKNOWN)
                {
                    best = *letter;
                    best_difference = difference;
                }
            }
        }
        best
    }
}

/// Thread-safe: the scanner learns and reads on its thread, the session saves on closing.
#[derive(Default)]
pub struct GlyphFont {
    shapes: Mutex<Shapes>,
}

impl GlyphFont {
    pub fn new() -> GlyphFont {
        GlyphFont::default()
    }

    /// `%LOCALAPPDATA%\PokeSight\glyphs\<game id>.txt`: learned data like the sprite cache, not a setting.
    pub fn default_file(game_id: &str) -> PathBuf {
        crate::settings::local_data_dir().join("glyphs").join(format!("{game_id}.txt"))
    }

    /// The shapes stored in the file; an empty font if there is none yet or it cannot be read (it is relearned).
    pub fn load(file: &Path) -> GlyphFont {
        let Ok(text) = std::fs::read_to_string(file) else {
            return GlyphFont::new();
        };
        let mut shapes = Shapes::default();
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            match parse(line) {
                Some((letter, glyph)) => match shapes.letters.iter_mut().find(|(l, _)| *l == letter) {
                    Some((_, glyphs)) => glyphs.push(glyph),
                    None => shapes.letters.push((letter, vec![glyph])),
                },
                None => {
                    log::warn!("Ignoring unreadable letter shapes {}", file.display());
                    return GlyphFont::new();
                }
            }
        }
        GlyphFont { shapes: Mutex::new(shapes) }
    }

    /// Writes the shapes atomically if anything was learned since loading.
    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let mut shapes = self.lock();
        if !shapes.changed {
            return Ok(());
        }
        let mut text = String::new();
        for (letter, glyphs) in &shapes.letters {
            for g in glyphs {
                text.push_str(&format!(
                    "{:04X} {:.3} {:.3} {:.3} {:016X} {:016X}\n",
                    *letter as u32, g.top, g.bottom, g.width, g.bits[0], g.bits[1]
                ));
            }
        }
        crate::settings::write_atomically(file, text.as_bytes())?;
        shapes.changed = false;
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.lock().letters.is_empty()
    }

    /// Adds the shapes of another font.
    pub fn add_all(&self, other: &GlyphFont) {
        let copy: Vec<(char, Vec<Glyph>)> = other.lock().letters.clone();
        let mut shapes = self.lock();
        for (letter, glyphs) in copy {
            for glyph in glyphs {
                shapes.add(letter, glyph);
            }
        }
    }

    /// Learns the letters of a word that OCR read as `text`: only if the word has exactly one letter shape per
    /// character (letters that touch or broke apart are not learned). Returns whether the letters were learned.
    pub fn learn(&self, prepared: &GrayImage, word: &Word, text: &str) -> bool {
        let letters: Vec<char> = text.chars().collect();
        if letters.is_empty() || letters.iter().any(|c| c.is_whitespace()) {
            return false;
        }
        // Only run connected-components on the word's bounding box (with a small margin) instead of the whole image.
        let margin = 4i32;
        let x0 = (word.left - margin).clamp(0, prepared.width as i32) as usize;
        let y0 = (word.top - margin).clamp(0, prepared.height as i32) as usize;
        let x1 = (word.right + 1 + margin).clamp(0, prepared.width as i32) as usize;
        let y1 = (word.bottom + 1 + margin).clamp(0, prepared.height as i32) as usize;
        if x1 <= x0 || y1 <= y0 {
            return false;
        }
        let (sub_w, sub_h) = (x1 - x0, y1 - y0);
        let mut sub_mask = Vec::with_capacity(sub_w * sub_h);
        for y in y0..y1 {
            let row = &prepared.pixels[y * prepared.width + x0..y * prepared.width + x1];
            sub_mask.extend(row.iter().map(|&p| p < 128));
        }
        let mut cells = Vec::new();
        for line in lines(&sub_mask, sub_w, sub_h) {
            for cell in line {
                let cx = cell.center_x() + x0 as i32;
                let cy = cell.center_y() + y0 as i32;
                if cx >= word.left && cx <= word.right && cy >= word.top && cy <= word.bottom {
                    cells.push(cell);
                }
            }
        }
        if cells.len() != letters.len() {
            return false;
        }
        let glyphs = glyphs(&sub_mask, sub_w, &cells);
        if glyphs.is_empty() {
            return false;
        }
        let mut shapes = self.lock();
        for (letter, glyph) in letters.into_iter().zip(glyphs) {
            shapes.add(letter, glyph);
        }
        true
    }

    /// The words of a prepared image, read by their letter shapes. Unknown shapes become [`UNKNOWN`], which name
    /// matching ignores (one missing letter).
    pub fn read(&self, prepared: &GrayImage) -> Vec<Word> {
        let shapes = self.lock();
        if shapes.letters.is_empty() {
            return Vec::new();
        }
        let Some((cropped, dx, dy)) = super::crop_to_ink(prepared) else {
            return Vec::new();
        };
        let target = cropped.as_ref().unwrap_or(prepared);
        let mask = mask(target);
        let mut words = Vec::new();
        for line in lines(&mask, target.width, target.height) {
            for word in split_words(&line) {
                let glyphs = glyphs(&mask, target.width, &word);
                if glyphs.is_empty() {
                    continue;
                }
                let text: String = glyphs.iter().map(|g| shapes.classify(g)).collect();
                if text.chars().any(|c| c != UNKNOWN) {
                    let b = word.iter().skip(1).fold(word[0], |a, c| a.union(c));
                    words.push(Word {
                        text,
                        left: b.left + dx,
                        top: b.top + dy,
                        right: b.right + dx,
                        bottom: b.bottom + dy,
                    });
                }
            }
        }
        words
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shapes> {
        self.shapes.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn parse(line: &str) -> Option<(char, Glyph)> {
    let fields: Vec<&str> = line.trim().split(' ').collect();
    if fields.len() != 6 {
        return None;
    }
    let letter = char::from_u32(u32::from_str_radix(fields[0], 16).ok()?)?;
    Some((
        letter,
        Glyph {
            top: fields[1].parse().ok()?,
            bottom: fields[2].parse().ok()?,
            width: fields[3].parse().ok()?,
            bits: [u64::from_str_radix(fields[4], 16).ok()?, u64::from_str_radix(fields[5], 16).ok()?],
        },
    ))
}

fn mask(prepared: &GrayImage) -> Vec<bool> {
    prepared.pixels.iter().map(|&p| p < 128).collect() // prepared images are black text on white
}

/// Letter cells grouped into text lines, left to right: a shape belongs to a line if its centre lies within it.
fn lines(mask: &[bool], width: usize, height: usize) -> Vec<Vec<Cell>> {
    let mut cells: Vec<Cell> = shapes(mask, width, height)
        .iter()
        .map(|s| Cell { left: s.left as i32, top: s.top as i32, right: s.right as i32, bottom: s.bottom as i32 })
        .collect();
    cells.sort_by_key(|c| c.top);
    let mut lines: Vec<Vec<Cell>> = Vec::new();
    let mut extent: Option<Cell> = None;
    for cell in cells {
        let new_line = match extent {
            None => true,
            Some(e) => cell.center_y() > e.bottom || cell.center_y() < e.top,
        };
        if new_line {
            lines.push(Vec::new());
            extent = Some(cell);
        }
        lines.last_mut().unwrap().push(cell);
    }
    lines.into_iter().map(letters).collect()
}

/// Shapes of one line that overlap horizontally are one letter (strokes split by smoothing).
fn letters(mut line: Vec<Cell>) -> Vec<Cell> {
    line.sort_by_key(|c| c.left);
    let mut letters: Vec<Cell> = Vec::new();
    for shape in line {
        if let Some(last) = letters.last_mut() {
            let overlap = last.right.min(shape.right) - last.left.max(shape.left) + 1;
            let narrower = (last.right - last.left).min(shape.right - shape.left) + 1;
            if overlap as f64 >= narrower as f64 * MIN_LETTER_OVERLAP {
                *last = last.union(&shape);
                continue;
            }
        }
        letters.push(shape);
    }
    letters
}

/// Splits a line at gaps wider than [`WORD_GAP`] letter heights.
fn split_words(line: &[Cell]) -> Vec<Vec<Cell>> {
    let letter_height = if line.is_empty() {
        0
    } else {
        (line.iter().map(|c| (c.bottom - c.top + 1) as f64).sum::<f64>() / line.len() as f64) as i32
    };
    let mut words: Vec<Vec<Cell>> = Vec::new();
    let mut previous: Option<Cell> = None;
    for &cell in line {
        if previous.is_none_or(|p| (cell.left - p.right - 1) as f64 > letter_height as f64 * WORD_GAP) {
            words.push(Vec::new());
        }
        words.last_mut().unwrap().push(cell);
        previous = Some(cell);
    }
    words
}

/// The shapes of a word's letters, positioned relative to the word's top line (highest letter top) and baseline
/// (most common letter bottom); empty if the word is too small to compare.
fn glyphs(mask: &[bool], width: usize, word: &[Cell]) -> Vec<Glyph> {
    let Some(top) = word.iter().map(|c| c.top).min() else {
        return Vec::new();
    };
    let baseline = baseline(word);
    let height = (baseline - top + 1) as f64;
    if height < MIN_LETTER_HEIGHT as f64 {
        return Vec::new();
    }
    word.iter()
        .map(|cell| Glyph {
            top: (cell.top - top) as f64 / height,
            bottom: (cell.bottom - baseline) as f64 / height,
            width: (cell.right - cell.left + 1) as f64 / height,
            bits: grid(mask, width, cell),
        })
        .collect()
}

fn baseline(word: &[Cell]) -> i32 {
    let mut counts: HashMap<i32, usize> = HashMap::new();
    for cell in word {
        *counts.entry(cell.bottom).or_default() += 1;
    }
    counts.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0))).map(|(bottom, _)| bottom).unwrap_or(0)
}

/// The cell scaled to the grid: a grid cell is set if enough of its pixels are text.
fn grid(mask: &[bool], width: usize, cell: &Cell) -> [u64; 2] {
    let mut bits = [0u64; 2];
    let cell_width = (cell.right - cell.left + 1) as usize;
    let cell_height = (cell.bottom - cell.top + 1) as usize;
    let (left, top) = (cell.left as usize, cell.top as usize);
    for gy in 0..GRID_HEIGHT {
        let y0 = top + gy * cell_height / GRID_HEIGHT;
        let y1 = (y0 + 1).max(top + (gy + 1) * cell_height / GRID_HEIGHT);
        for gx in 0..GRID_WIDTH {
            let x0 = left + gx * cell_width / GRID_WIDTH;
            let x1 = (x0 + 1).max(left + (gx + 1) * cell_width / GRID_WIDTH);
            let mut text = 0;
            for y in y0..y1 {
                for x in x0..x1 {
                    if mask[y * width + x] {
                        text += 1;
                    }
                }
            }
            if text as f64 >= ((x1 - x0) * (y1 - y0)) as f64 * MIN_COVERAGE {
                let bit = gy * GRID_WIDTH + gx;
                bits[bit / 64] |= 1 << (bit % 64);
            }
        }
    }
    bits
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws simple block letters: 'I' a bar, 'O' a ring, 'L' an L; 10 px high, 2 px apart.
    fn word_image(text: &str) -> (GrayImage, Word) {
        let (letter_w, letter_h, gap, pad) = (6, 10, 2, 8);
        let width = pad * 2 + text.len() * (letter_w + gap);
        let height = pad * 2 + letter_h;
        let mut pixels = vec![255u8; width * height];
        for (i, c) in text.chars().enumerate() {
            let x0 = pad + i * (letter_w + gap);
            for y in 0..letter_h {
                for x in 0..letter_w {
                    let on = match c {
                        'I' => x == 2 || x == 3 || y == 0 || y == letter_h - 1,
                        'O' => x == 0 || x == letter_w - 1 || y == 0 || y == letter_h - 1,
                        'L' => x == 0 || y == letter_h - 1,
                        _ => false,
                    };
                    if on {
                        pixels[(pad + y) * width + x0 + x] = 0;
                    }
                }
            }
        }
        let word = Word::new(text, pad as i32, pad as i32, (width - pad) as i32, (pad + letter_h) as i32);
        (GrayImage::new(width, height, pixels), word)
    }

    #[test]
    fn learned_letters_are_read_again() {
        let font = GlyphFont::new();
        let (image, word) = word_image("OIL");
        assert!(font.learn(&image, &word, "OIL"));
        let (other, _) = word_image("LOO");
        let words = font.read(&other);
        assert_eq!(words.len(), 1);
        assert_eq!(words[0].text, "LOO");
    }

    #[test]
    fn a_word_with_another_letter_count_is_not_learned() {
        let font = GlyphFont::new();
        let (image, word) = word_image("OIL");
        assert!(!font.learn(&image, &word, "OILS"));
        assert!(font.is_empty());
    }

    #[test]
    fn shapes_survive_saving_and_loading() {
        let font = GlyphFont::new();
        let (image, word) = word_image("OIL");
        font.learn(&image, &word, "OIL");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("glyphs").join("test.txt");
        font.save(&file).unwrap();
        let loaded = GlyphFont::load(&file);
        assert_eq!(loaded.read(&image)[0].text, "OIL");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("004F "), "{text}");
    }
}
