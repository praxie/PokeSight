//! Turns a screenshot into what OCR reads best: only the letters, black on white, at a size Tesseract handles well.
//!
//! Game fonts are pixel fonts with a drop shadow or an outline, and their colour depends on the game: some use dark
//! text on light boxes, others white text on dark boxes. So the caller tries both. Steps:
//! 1. Text pixels: on the text side of a limit between the text colour and the background. This drops the box and
//!    (for light text) the shadow.
//! 2. Letter height: the most common height of the connected shapes, counted per shape and per pixel; if the two
//!    differ, both are tried.
//! 3. Only letter-high shapes are kept; box borders, HP bars and dark backgrounds confuse Tesseract's layout analysis.
//!    Optionally shapes are grouped on a widened mask to rejoin letters split by smoothing.
//! 4. Scaling to letters of about [`TARGET_LETTER_HEIGHT`] px: whole-number pixel replication keeps the pixel shapes
//!    exact, clearly too large captures are shrunk with averaging.
//!
//! The values were tuned on real battle screenshots of every game at emulator sizes 1×-4×, sharp and smoothed.

use std::collections::HashMap;

use super::{GrayImage, RgbImage};

/// `Light` is white text; `LightOrYellow` also takes yellow text, for a game that writes some names in yellow
/// (Platinum Together). Not for every game: yellow sand and sunlit scenes would become text too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextColor {
    Dark,
    Light,
    LightOrYellow,
}

/// The text colours most games are read with.
pub const DARK_AND_LIGHT: [TextColor; 2] = [TextColor::Dark, TextColor::Light];

pub const PADDING: usize = 16;
/// About twice the DS font size; clearly larger or smaller letters were read worse.
pub const TARGET_LETTER_HEIGHT: usize = 18;
/// Where the text/background limit lies between the text colour (0) and the background (1); every limit is tried.
const TEXT_SIDES: [f64; 3] = [0.60, 0.40, 0.25];
/// The tighter limits are only tried on images up to this size (a selected name-box area).
pub const MAX_PIXELS_FOR_TIGHT_LIMITS: usize = 500_000;
/// Cap on enlarged image area: stops noisy 3D overworld specks (4–5 px tall) from blowing up large captures 4–5× into
/// multi-megapixel images before OCR. Real 1×–3× game name boxes stay well below this limit.
const MAX_ENLARGED_PIXELS: usize = 500_000;
const BACKGROUND_PERCENTILE: f64 = 0.25;
/// Light text is white: its colour channels differ by at most this much.
const MAX_LIGHT_TEXT_CHROMA: i32 = 64;
/// Yellow text: red and green differ by at most this much and blue is the lowest channel.
const MAX_YELLOW_RED_GREEN_DIFFERENCE: i32 = 64;
const MIN_LETTER_HEIGHT: usize = 4;
const BAR_MIN_ASPECT: usize = 3;
const MAX_LINE_LETTERS: f64 = 2.5;
const MAX_COLUMN_LETTERS: f64 = 1.6;
const BAR_MIN_FILL: f64 = 0.85;
const MIN_SHRINK: f64 = 0.6;
/// A factor this far above a whole number is also rounded up (1.2 -> 2, but not 1.1).
const ROUND_UP_FROM: f64 = 0.15;
const BLACK: u8 = 0;
const WHITE: u8 = 0xFF;

/// Luminance (0..=255) of every pixel of a capture and its 256-bucket histogram. Computing this once per capture
/// avoids cloning and sorting all pixels on every colour/threshold pass.
pub struct Luminance {
    values: Vec<u8>,
    hist: [usize; 256],
}

impl Luminance {
    pub fn of(source: &RgbImage) -> Luminance {
        let mut values = Vec::with_capacity(source.pixels.len());
        let mut hist = [0usize; 256];
        for &p in &source.pixels {
            let l = luminance(p) as u8;
            values.push(l);
            hist[l as usize] += 1;
        }
        Luminance { values, hist }
    }

    fn percentile(&self, index: usize) -> i32 {
        let mut acc = 0usize;
        for (v, &count) in self.hist.iter().enumerate() {
            acc += count;
            if acc > index {
                return v as i32;
            }
        }
        255
    }

    /// Pixels on the text side of `text_side` between the text colour and the background.
    pub fn text_mask(&self, source: &RgbImage, color: TextColor, text_side: f64) -> Vec<bool> {
        let n = self.values.len();
        if n == 0 {
            return Vec::new();
        }
        let dark = color == TextColor::Dark;
        let one_percent = n / 100;
        let background = if dark {
            self.percentile(((n as f64 * (1.0 - BACKGROUND_PERCENTILE)) as usize).min(n - 1))
        } else {
            self.percentile(((n as f64 * BACKGROUND_PERCENTILE) as usize).min(n - 1))
        };
        let limit = if dark {
            let darkest = self.percentile(one_percent);
            darkest + ((background - darkest) as f64 * text_side) as i32
        } else {
            let brightest = self.percentile(n - 1 - one_percent);
            brightest - ((brightest - background) as f64 * text_side) as i32
        };
        let yellow_too = color == TextColor::LightOrYellow;
        if dark {
            self.values.iter().map(|&l| (l as i32) <= limit).collect()
        } else {
            self.values
                .iter()
                .zip(&source.pixels)
                .map(|(&l, &p)| (l as i32) >= limit && light_text_colour(p, yellow_too))
                .collect()
        }
    }
}

/// A connected group of text pixels; bounds inclusive, pixels as indices into the mask.
#[derive(Debug, Clone)]
pub struct Shape {
    pub top: usize,
    pub bottom: usize,
    pub left: usize,
    pub right: usize,
    pub pixels: Vec<usize>,
}

impl Shape {
    pub fn height(&self) -> usize {
        self.bottom - self.top + 1
    }

    pub fn width(&self) -> usize {
        self.right - self.left + 1
    }
}

/// Deduplicated text masks for `color` across `TEXT_SIDES` (only the widest limit when `tight_limits` is false).
pub fn text_masks(source: &RgbImage, lum: &Luminance, color: TextColor, tight_limits: bool) -> Vec<Vec<bool>> {
    let sides: &[f64] = if tight_limits { &TEXT_SIDES } else { &TEXT_SIDES[..1] };
    let mut masks: Vec<Vec<bool>> = Vec::with_capacity(sides.len());
    for &side in sides {
        let text = lum.text_mask(source, color, side);
        if masks.last() != Some(&text) {
            masks.push(text);
        }
    }
    masks
}

/// One image per text/background limit, letter height candidate and scale factor; limits that give the same text
/// pixels as the previous one are skipped.
///
/// `join_strokes`: group pixels on a mask widened by one pixel. Smoothed emulator output splits letters into separate
/// strokes, which this joins again; but it can also join letters to a nearby box border. Callers try both.
pub fn prepare(source: &RgbImage, color: TextColor, join_strokes: bool) -> Vec<GrayImage> {
    let lum = Luminance::of(source);
    let small = source.width * source.height <= MAX_PIXELS_FOR_TIGHT_LIMITS;
    let mut prepared = Vec::new();
    for text in text_masks(source, &lum, color, small) {
        prepared.extend(prepare_mask(source.width, source.height, &text, join_strokes));
    }
    prepared
}

/// Where an x coordinate of a prepared image lies in the source image, as a share of its width (0 = left edge).
pub fn source_share(prepared: &GrayImage, x: i32) -> f64 {
    (x - PADDING as i32) as f64 / (prepared.width as f64 - 2.0 * PADDING as f64).max(1.0)
}

pub(crate) fn prepare_mask(width: usize, height: usize, text: &[bool], join_strokes: bool) -> Vec<GrayImage> {
    let dilated;
    let grouping: &[bool] = if join_strokes {
        dilated = dilate(text, width, height);
        &dilated
    } else {
        text
    };
    let all = shapes(grouping, width, height);
    let mut heights = Vec::new();
    for h in [letter_height(&all, height), letter_height_by_pixels(&all, height)].into_iter().flatten() {
        if !heights.contains(&h) {
            heights.push(h);
        }
    }
    if heights.is_empty() {
        // Nothing that looks like text: return a tiny blank image (Tesseract & GlyphFont skip it in O(1) without
        // allocating a full-size blank buffer, while fake recognizers in tests still receive one pass).
        let s = 2 * PADDING;
        return vec![GrayImage::new(s, s, vec![WHITE; s * s])];
    }
    let mut prepared = Vec::new();
    for letter in heights {
        // Box borders touching the letters make letter and frame one shape; without the lines they are separate again.
        let without_lines = remove_lines(text, width, height, letter);
        let dilated_clean;
        let grouping: &[bool] = if join_strokes {
            dilated_clean = dilate(&without_lines, width, height);
            &dilated_clean
        } else {
            &without_lines
        };
        let letter_shapes = shapes(grouping, width, height);
        let Some(letters) = keep_letters(&without_lines, &letter_shapes, letter, width, height) else {
            continue;
        };
        for image in scaled(&letters, TARGET_LETTER_HEIGHT as f64 / letter as f64) {
            prepared.push(pad(&image));
        }
    }
    prepared
}

/// Without horizontal runs longer than 2.5 letter heights and vertical runs longer than 1.6 letter heights: no letter
/// or word has those, borders and bars do.
pub fn remove_lines(mask: &[bool], width: usize, height: usize, letter_height: usize) -> Vec<bool> {
    let mut result = mask.to_vec();
    let max_row = (letter_height as f64 * MAX_LINE_LETTERS).round() as usize;
    let max_column = (letter_height as f64 * MAX_COLUMN_LETTERS).round() as usize;
    for y in 0..height {
        let mut start = 0;
        for x in 0..=width {
            if x == width || !mask[y * width + x] {
                if x > start && x - start > max_row {
                    result[y * width + start..y * width + x].fill(false);
                }
                start = x + 1;
            }
        }
    }
    for x in 0..width {
        let mut start = 0;
        for y in 0..=height {
            if y == height || !mask[y * width + x] {
                if y > start && y - start > max_column {
                    for clear in start..y {
                        result[clear * width + x] = false;
                    }
                }
                start = y + 1;
            }
        }
    }
    result
}

fn keep_letters(text: &[bool], shapes: &[Shape], letter: usize, width: usize, height: usize) -> Option<GrayImage> {
    let mut pixels = vec![WHITE; width * height];
    let mut any = false;
    for shape in shapes.iter().filter(|s| is_letter_sized(s, letter)) {
        for &index in &shape.pixels {
            if text[index] {
                pixels[index] = BLACK;
                any = true;
            }
        }
    }
    any.then(|| GrayImage::new(width, height, pixels))
}

/// Every pixel next to a text pixel (3 × 3 neighbourhood) becomes text too.
pub fn dilate(mask: &[bool], width: usize, height: usize) -> Vec<bool> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    // Separable 3×3 dilation: 1D horizontal pass, then 1D vertical pass.
    let mut horiz = vec![false; mask.len()];
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            if mask[row + x] {
                if x > 0 {
                    horiz[row + x - 1] = true;
                }
                horiz[row + x] = true;
                if x + 1 < width {
                    horiz[row + x + 1] = true;
                }
            }
        }
    }
    let mut result = horiz.clone();
    for y in 0..height {
        let row = y * width;
        if y > 0 {
            let prev = (y - 1) * width;
            for x in 0..width {
                result[row + x] |= horiz[prev + x];
            }
        }
        if y + 1 < height {
            let next = (y + 1) * width;
            for x in 0..width {
                result[row + x] |= horiz[next + x];
            }
        }
    }
    result
}

/// Pixels on the text side of a limit between the text colour (darkest or brightest percentile, which ignores a few
/// stray pixels) and the background (25th percentile from the other end). Light text is white (or also yellow), so
/// other brightly coloured pixels are not text.
pub fn text_mask(source: &RgbImage, color: TextColor, text_side: f64) -> Vec<bool> {
    Luminance::of(source).text_mask(source, color, text_side)
}

/// Connected shapes of the mask; diagonal neighbours count, because pixel fonts draw curves as diagonal steps.
pub fn shapes(mask: &[bool], width: usize, height: usize) -> Vec<Shape> {
    let mut seen = vec![false; mask.len()];
    let mut queue: Vec<(usize, usize)> = Vec::new();
    let mut shapes = Vec::new();
    for sy in 0..height {
        let row = sy * width;
        for sx in 0..width {
            let start = row + sx;
            if !mask[start] || seen[start] {
                continue;
            }
            queue.clear();
            queue.push((sx, sy));
            seen[start] = true;
            let (mut top, mut bottom, mut left, mut right) = (sy, sy, sx, sx);
            let mut pixels = Vec::new();
            let mut head = 0;
            while head < queue.len() {
                let (x, y) = queue[head];
                head += 1;
                pixels.push(y * width + x);
                if y < top {
                    top = y;
                }
                if y > bottom {
                    bottom = y;
                }
                if x < left {
                    left = x;
                }
                if x > right {
                    right = x;
                }
                let ny_end = (y + 1).min(height - 1);
                let nx_end = (x + 1).min(width - 1);
                for ny in y.saturating_sub(1)..=ny_end {
                    let nrow = ny * width;
                    for nx in x.saturating_sub(1)..=nx_end {
                        let neighbour = nrow + nx;
                        if mask[neighbour] && !seen[neighbour] {
                            seen[neighbour] = true;
                            queue.push((nx, ny));
                        }
                    }
                }
            }
            shapes.push(Shape { top, bottom, left, right, pixels });
        }
    }
    shapes
}

/// The most common height among shapes that could be letters or words: not tiny (noise), not taller than half the
/// image (box borders), not a thin vertical line. On a tie the taller height wins (capitals).
pub fn letter_height(shapes: &[Shape], image_height: usize) -> Option<usize> {
    most_common_height(shapes, image_height, |_| 1)
}

/// Like [`letter_height`], but each shape counts with its pixels: 3D backgrounds leave many tiny specks of the text
/// colour, which outnumber the letters, but letters have far more pixels.
pub fn letter_height_by_pixels(shapes: &[Shape], image_height: usize) -> Option<usize> {
    most_common_height(shapes, image_height, |s| s.pixels.len())
}

fn most_common_height(shapes: &[Shape], image_height: usize, weight: impl Fn(&Shape) -> usize) -> Option<usize> {
    let mut counts: HashMap<usize, usize> = HashMap::new();
    for shape in shapes {
        let h = shape.height();
        if h >= MIN_LETTER_HEIGHT && h <= image_height / 2 && shape.width() * 4 >= h && shape.pixels.len() >= h && !is_bar(shape) {
            *counts.entry(h).or_default() += weight(shape);
        }
    }
    counts.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0))).map(|(h, _)| h)
}

/// Letters, words, digits and the "Lv" sign are between half and twice the letter height. Small parts (dots), clearly
/// larger shapes (box borders, backgrounds) and solid bars are dropped.
fn is_letter_sized(shape: &Shape, letter: usize) -> bool {
    shape.height() * 2 >= letter && shape.height() <= letter * 2 && !is_bar(shape)
}

/// A solid horizontal bar: HP and EXP bars can be about one letter high. Words never fill most of their bounding box.
fn is_bar(shape: &Shape) -> bool {
    shape.width() >= shape.height() * BAR_MIN_ASPECT
        && shape.pixels.len() as f64 >= (shape.width() * shape.height()) as f64 * BAR_MIN_FILL
}

/// Whole-number pixel replication when enlarging keeps pixel shapes exact; area averaging when shrinking. Between two
/// whole factors both are returned: the pixel fonts up to Gen 4 read best with the nearest factor, the narrow and
/// outlined fonts since Gen 5 with the next larger one.
fn scaled(image: &GrayImage, scale: f64) -> Vec<GrayImage> {
    if scale < MIN_SHRINK {
        return vec![shrink(image, scale)];
    }
    let area = (image.width * image.height).max(1);
    let max_factor = ((MAX_ENLARGED_PIXELS / area) as f64).sqrt().floor().max(1.0) as usize;
    let mut factors = Vec::new();
    for factor in [scale.round() as usize, (scale - ROUND_UP_FROM).ceil() as usize] {
        let factor = factor.clamp(1, max_factor);
        if !factors.contains(&factor) {
            factors.push(factor);
        }
    }
    factors.into_iter().map(|f| enlarge(image, f)).collect()
}

fn enlarge(image: &GrayImage, factor: usize) -> GrayImage {
    if factor == 1 {
        return image.clone();
    }
    let (w, h) = (image.width * factor, image.height * factor);
    let mut pixels = vec![WHITE; w * h];
    for y in 0..h {
        let source_row = (y / factor) * image.width;
        for x in 0..w {
            pixels[y * w + x] = image.pixels[source_row + x / factor];
        }
    }
    GrayImage::new(w, h, pixels)
}

/// Area averaging: every target pixel is the mean of the source area it covers (with fractional coverage at the
/// edges), then thresholded back to black and white.
fn shrink(image: &GrayImage, scale: f64) -> GrayImage {
    let w = ((image.width as f64 * scale).round() as usize).max(1);
    let h = ((image.height as f64 * scale).round() as usize).max(1);
    let sx = image.width as f64 / w as f64;
    let sy = image.height as f64 / h as f64;
    let mut pixels = vec![WHITE; w * h];
    for ty in 0..h {
        let (y0, y1) = (ty as f64 * sy, (ty + 1) as f64 * sy);
        for tx in 0..w {
            let (x0, x1) = (tx as f64 * sx, (tx + 1) as f64 * sx);
            let mut sum = 0.0;
            let mut area = 0.0;
            let mut y = y0.floor() as usize;
            while (y as f64) < y1 && y < image.height {
                let cover_y = (y1.min(y as f64 + 1.0) - y0.max(y as f64)).max(0.0);
                let mut x = x0.floor() as usize;
                while (x as f64) < x1 && x < image.width {
                    let cover_x = (x1.min(x as f64 + 1.0) - x0.max(x as f64)).max(0.0);
                    let weight = cover_x * cover_y;
                    sum += image.pixels[y * image.width + x] as f64 * weight;
                    area += weight;
                    x += 1;
                }
                y += 1;
            }
            let mean = if area > 0.0 { sum / area } else { 255.0 };
            pixels[ty * w + tx] = if mean < 128.0 { BLACK } else { WHITE };
        }
    }
    GrayImage::new(w, h, pixels)
}

fn pad(image: &GrayImage) -> GrayImage {
    let w = image.width + 2 * PADDING;
    let h = image.height + 2 * PADDING;
    let mut pixels = vec![WHITE; w * h];
    for y in 0..image.height {
        let target = (y + PADDING) * w + PADDING;
        pixels[target..target + image.width].copy_from_slice(&image.pixels[y * image.width..(y + 1) * image.width]);
    }
    GrayImage::new(w, h, pixels)
}

/// Whether a pixel has a colour light text can have: grey to white or, if allowed, yellow.
fn light_text_colour(rgb: u32, yellow_too: bool) -> bool {
    let (r, g, b) = channels(rgb);
    let chroma = r.max(g).max(b) - r.min(g).min(b);
    let yellow = yellow_too && (r - g).abs() <= MAX_YELLOW_RED_GREEN_DIFFERENCE && b <= r.min(g);
    chroma <= MAX_LIGHT_TEXT_CHROMA || yellow
}

pub(crate) fn channels(rgb: u32) -> (i32, i32, i32) {
    (((rgb >> 16) & 0xFF) as i32, ((rgb >> 8) & 0xFF) as i32, (rgb & 0xFF) as i32)
}

fn luminance(rgb: u32) -> i32 {
    let (r, g, b) = channels(rgb);
    (r * 299 + g * 587 + b * 114) / 1000
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Dark 3 × 5 pixel "letters" on a light box, like a Gen 3 name box.
    pub fn name_box(letters: usize, scale: usize) -> RgbImage {
        let width = (8 + letters * 4) * scale;
        let height = 16 * scale;
        let mut image = RgbImage::filled(width, height, 0xF8F8F8);
        for letter in 0..letters {
            for y in 0..5 * scale {
                for x in 0..3 * scale {
                    let on = x / scale != 1 || y / scale == 0 || y / scale == 2; // an "E"-like shape
                    if on {
                        image.set((4 + letter * 4) * scale + x, 5 * scale + y, 0x202020);
                    }
                }
            }
        }
        image
    }

    #[test]
    fn dark_text_becomes_black_letters_at_the_target_height() {
        let prepared = prepare(&name_box(4, 1), TextColor::Dark, false);
        assert!(!prepared.is_empty());
        let first = &prepared[0];
        let black_rows: Vec<usize> =
            (0..first.height).filter(|&y| (0..first.width).any(|x| first.pixels[y * first.width + x] == BLACK)).collect();
        let letter_height = black_rows.last().unwrap() - black_rows.first().unwrap() + 1;
        assert!((15..=25).contains(&letter_height), "letter height {letter_height}");
        assert_eq!(first.pixels[0], WHITE, "padded with white");
    }

    #[test]
    fn light_text_is_not_found_in_a_dark_text_image() {
        let prepared = prepare(&name_box(3, 2), TextColor::Light, false);
        // Only the light box is "light text": far too large for letters, so nothing (or a blank image) remains.
        assert!(prepared.iter().all(|image| image.pixels.iter().filter(|&&p| p == BLACK).count() < image.pixels.len() / 4));
    }

    #[test]
    fn remove_lines_drops_borders_but_keeps_letters() {
        let (w, h) = (40, 10);
        let mut mask = vec![false; w * h];
        mask[..w].fill(true); // a border along the top
        for y in 3..8 {
            mask[y * w + 5] = true; // a letter stroke 5 high
        }
        let result = remove_lines(&mask, w, h, 5);
        assert!(result[..w].iter().all(|&p| !p));
        assert!((3..8).all(|y| result[y * w + 5]));
    }

    #[test]
    fn shapes_join_diagonal_neighbours() {
        let (w, h) = (4, 4);
        let mut mask = vec![false; w * h];
        mask[0] = true;
        mask[w + 1] = true;
        mask[2 * w + 2] = true;
        mask[3 * w] = true;
        let found = shapes(&mask, w, h);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].pixels.len(), 3);
    }

    #[test]
    fn shrinking_averages_areas() {
        let image = GrayImage::new(4, 4, vec![0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255]);
        let small = shrink(&image, 0.5);
        assert_eq!((small.width, small.height), (2, 2));
        assert_eq!(small.pixels, vec![0, 255, 0, 255]);
    }

    #[test]
    fn source_share_maps_back_to_the_source_width() {
        let prepared = GrayImage::new(2 * PADDING + 100, 50, vec![WHITE; (2 * PADDING + 100) * 50]);
        assert_eq!(source_share(&prepared, PADDING as i32), 0.0);
        assert_eq!(source_share(&prepared, PADDING as i32 + 50), 0.5);
    }

    #[test]
    fn dilate_expands_a_pixel_to_its_3x3_neighbourhood() {
        let mut mask = vec![false; 5 * 5];
        mask[2 * 5 + 2] = true;
        let out = dilate(&mask, 5, 5);
        for y in 0..5 {
            for x in 0..5 {
                let expected = (1..=3).contains(&x) && (1..=3).contains(&y);
                assert_eq!(out[y * 5 + x], expected, "at ({x}, {y})");
            }
        }
    }

    #[test]
    fn noisy_large_captures_are_not_enlarged_past_the_pixel_cap() {
        // A large 500×200 region with 4 px tall specks would otherwise enlarge 5× to 2500×1000.
        let mut img = RgbImage::filled(500, 200, 0xF0F0F0);
        for i in 0..10 {
            let x0 = 20 + i * 20;
            for y in 20..24 {
                for x in x0..x0 + 4 {
                    img.set(x, y, 0x101010);
                }
            }
        }
        let prepared = prepare(&img, TextColor::Dark, false);
        assert!(!prepared.is_empty());
        for p in &prepared {
            let inner_pixels = (p.width - 2 * PADDING) * (p.height - 2 * PADDING);
            assert!(inner_pixels <= MAX_ENLARGED_PIXELS, "unexpected size {}x{}", p.width, p.height);
        }
    }
}
