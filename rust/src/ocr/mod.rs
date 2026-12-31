//! Reading text from screenshots: the images are prepared for OCR ([`preprocess`]), read by Tesseract
//! ([`tesseract`]) and by the letter shapes learned on the user's screen ([`glyphs`]); the labels of the 3D games are
//! found by their HP bars ([`hp_bars`]).

pub mod glyphs;
pub mod hp_bars;
pub mod preprocess;
#[cfg(feature = "tesseract")]
pub mod tesseract;

pub use preprocess::TextColor;

/// An RGB image, 0xRRGGBB per pixel, row by row: what a screenshot is captured as.
#[derive(Clone, PartialEq, Eq)]
pub struct RgbImage {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

impl std::fmt::Debug for RgbImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RgbImage({}x{})", self.width, self.height)
    }
}

impl RgbImage {
    pub fn new(width: usize, height: usize, pixels: Vec<u32>) -> RgbImage {
        assert_eq!(pixels.len(), width * height, "pixel count");
        RgbImage { width, height, pixels }
    }

    pub fn filled(width: usize, height: usize, rgb: u32) -> RgbImage {
        RgbImage { width, height, pixels: vec![rgb & 0xFF_FFFF; width * height] }
    }

    pub fn get(&self, x: usize, y: usize) -> u32 {
        self.pixels[y * self.width + x]
    }

    pub fn set(&mut self, x: usize, y: usize, rgb: u32) {
        self.pixels[y * self.width + x] = rgb & 0xFF_FFFF;
    }

    /// A copy of a part of the image; the rectangle must lie within it.
    pub fn sub_image(&self, x: usize, y: usize, width: usize, height: usize) -> RgbImage {
        let mut pixels = Vec::with_capacity(width * height);
        for row in y..y + height {
            pixels.extend_from_slice(&self.pixels[row * self.width + x..row * self.width + x + width]);
        }
        RgbImage { width, height, pixels }
    }

    /// From any image the `image` crate reads (PNG screenshots in the tests and the capture preview).
    pub fn from_dynamic(image: &image::DynamicImage) -> RgbImage {
        let rgb = image.to_rgb8();
        let pixels = rgb.pixels().map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect();
        RgbImage { width: rgb.width() as usize, height: rgb.height() as usize, pixels }
    }

    /// RGBA bytes, e.g. for a texture or a PNG file.
    pub fn to_rgba_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.pixels.len() * 4);
        for &p in &self.pixels {
            bytes.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, 0xFF]);
        }
        bytes
    }

    pub fn save_png(&self, path: &std::path::Path) -> Result<(), String> {
        image::save_buffer(path, &self.to_rgba_bytes(), self.width as u32, self.height as u32, image::ExtendedColorType::Rgba8)
            .map_err(|e| e.to_string())
    }
}

/// A grayscale image, one byte per pixel (0 black, 255 white): what the preprocessing produces and OCR reads.
#[derive(Clone, PartialEq, Eq)]
pub struct GrayImage {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for GrayImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "GrayImage({}x{})", self.width, self.height)
    }
}

impl GrayImage {
    pub fn new(width: usize, height: usize, pixels: Vec<u8>) -> GrayImage {
        assert_eq!(pixels.len(), width * height, "pixel count");
        GrayImage { width, height, pixels }
    }
}

/// Minimum black pixels an image needs to hold even a short word; images below this skip OCR.
const MIN_OCR_INK_PIXELS: usize = 8;

/// Crops excess white margins around the dark pixels of a prepared image, keeping `preprocess::PADDING` pixels of
/// white border. Returns `None` if the image has too little ink to contain text, or `Some((cropped, dx, dy))` where
/// `cropped` is `None` when the original image is already tight enough, and `(dx, dy)` maps coordinates in the cropped
/// image back to `image`.
pub(crate) fn crop_to_ink(image: &GrayImage) -> Option<(Option<GrayImage>, i32, i32)> {
    let (w, h) = (image.width, image.height);
    if w == 0 || h == 0 {
        return None;
    }
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0usize, 0usize);
    let mut ink = 0usize;
    for y in 0..h {
        let row = &image.pixels[y * w..(y + 1) * w];
        for (x, &p) in row.iter().enumerate() {
            if p < 128 {
                ink += 1;
                if x < min_x {
                    min_x = x;
                }
                if x > max_x {
                    max_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if y > max_y {
                    max_y = y;
                }
            }
        }
    }
    if ink < MIN_OCR_INK_PIXELS {
        return None;
    }
    let pad = preprocess::PADDING;
    let ink_w = max_x - min_x + 1;
    let ink_h = max_y - min_y + 1;
    let cw = ink_w + 2 * pad;
    let ch = ink_h + 2 * pad;
    // Only allocate and copy when trimming saves at least a quarter of the pixels.
    if cw * ch * 4 >= w * h * 3 {
        return Some((None, 0, 0));
    }
    let mut pixels = vec![0xFFu8; cw * ch];
    for y in 0..ink_h {
        let src = (min_y + y) * w + min_x;
        let dst = (y + pad) * cw + pad;
        pixels[dst..dst + ink_w].copy_from_slice(&image.pixels[src..src + ink_w]);
    }
    Some((Some(GrayImage::new(cw, ch, pixels)), min_x as i32 - pad as i32, min_y as i32 - pad as i32))
}

/// One recognized word and its bounding box (inclusive) in the image that was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub text: String,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Word {
    pub fn new(text: &str, left: i32, top: i32, right: i32, bottom: i32) -> Word {
        Word { text: text.to_string(), left, top, right, bottom }
    }

    pub fn center_y(&self) -> i32 {
        (self.top + self.bottom) / 2
    }
}

/// Reads the words in an image (Adapter around the OCR engine). Not thread-safe: one engine per thread.
pub trait TextRecognizer: Send {
    /// `image`: grayscale, as produced by [`preprocess::prepare`].
    fn read(&mut self, image: &GrayImage) -> Result<Vec<Word>, String>;
}

/// Opens the OCR engine for a language; an error if the engine or its model cannot be loaded.
pub fn open_recognizer(language: crate::ruleset::Language) -> Result<Box<dyn TextRecognizer>, String> {
    #[cfg(feature = "tesseract")]
    {
        Ok(Box::new(tesseract::TesseractRecognizer::new(language)?))
    }
    #[cfg(not(feature = "tesseract"))]
    {
        let _ = language;
        Ok(Box::new(NoRecognizer))
    }
}

/// Without Tesseract nothing is read by it: names are read only with the learned letter shapes.
#[cfg(not(feature = "tesseract"))]
struct NoRecognizer;

#[cfg(not(feature = "tesseract"))]
impl TextRecognizer for NoRecognizer {
    fn read(&mut self, _image: &GrayImage) -> Result<Vec<Word>, String> {
        Ok(Vec::new())
    }
}

/// An axis-aligned rectangle in pixels (like `java.awt.Rectangle`): `x`, `y` top left, `width` × `height`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect { x, y, width, height }
    }

    pub fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    pub fn right(&self) -> i32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.height
    }

    /// The smallest rectangle containing both.
    pub fn union(&self, other: &Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect::new(x, y, self.right().max(other.right()) - x, self.bottom().max(other.bottom()) - y)
    }

    /// The common part; empty (zero or negative size) if they do not overlap.
    pub fn intersection(&self, other: &Rect) -> Rect {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        Rect::new(x, y, self.right().min(other.right()) - x, self.bottom().min(other.bottom()) - y)
    }

    pub fn intersects(&self, other: &Rect) -> bool {
        !self.intersection(other).is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_to_ink_skips_blank_images_and_trims_margins_preserving_coordinates() {
        let blank = GrayImage::new(100, 100, vec![0xFF; 100 * 100]);
        assert!(crop_to_ink(&blank).is_none());

        let mut pixels = vec![0xFF; 400 * 200];
        // Draw a 20×10 black block at (300, 150).
        for y in 150..160 {
            for x in 300..320 {
                pixels[y * 400 + x] = 0;
            }
        }
        let img = GrayImage::new(400, 200, pixels);
        let (cropped, dx, dy) = crop_to_ink(&img).expect("ink present");
        let cropped = cropped.expect("should trim excess whitespace");
        assert_eq!(cropped.width, 20 + 2 * preprocess::PADDING);
        assert_eq!(cropped.height, 10 + 2 * preprocess::PADDING);
        // Top-left ink pixel is at (PADDING, PADDING) in cropped and maps back to (300, 150).
        assert_eq!(preprocess::PADDING as i32 + dx, 300);
        assert_eq!(preprocess::PADDING as i32 + dy, 150);
        assert_eq!(cropped.pixels[preprocess::PADDING * cropped.width + preprocess::PADDING], 0);
    }
}
