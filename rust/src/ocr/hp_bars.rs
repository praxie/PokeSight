//! Finds the labels of the 3D games that show an opponent's name floating above it (Legends: Arceus, Scarlet/Violet,
//! Legends: Z-A). A 3D scene is far too busy to read as a whole, but every label has a solid HP bar (green, yellow or
//! red) right below the name, which is easy to find: a flat rectangle of one saturated colour. At low HP only a short
//! piece is coloured; the dark empty part of the bar right of it counts for the bar's size.

use super::{Rect, RgbImage};

/// Saturated HP bar colours: minimum difference between the largest and smallest colour channel.
const MIN_CHROMA: i32 = 90;
const MIN_HEIGHT: i32 = 2;
const MAX_HEIGHT: i32 = 24;
const MIN_WIDTH: i32 = 24;
/// Narrowest coloured piece of a bar that is almost empty.
const MIN_FILL_WIDTH: i32 = 4;
/// HP bars are long and flat; grass, effects and sky patches are not.
const MIN_ASPECT: i32 = 6;
/// A bar with its empty part is at most this many times as wide as high; limits the empty part in dark scenes.
const MAX_ASPECT: i32 = 20;
/// The empty part of a bar: dark and even, at most this bright and this far from the pixel left of it.
const MAX_EMPTY_BRIGHTNESS: i32 = 120;
const EMPTY_STEP: i32 = 40;
/// Largest difference of an empty-part pixel from the row's mean colour, per channel.
const EMPTY_TOLERANCE: i32 = 32;
/// Antialiased pixels between the coloured and the empty part.
const FILL_EDGE: i32 = 2;
/// Rounded or slanted bar ends: rows of one bar may start and end this many pixels apart.
const RAGGED_ENDS: i32 = 5;
/// The rounded first and last rows of a bar may be shorter on one side; they still overlap most of the bar.
const MIN_ROW_OVERLAP: f64 = 0.75;
/// Rows checked above and below a bar: two pixels away, past the rounded ends.
const TRACK_DISTANCE: i32 = 2;
const MIN_TRACK_SHARE: f64 = 0.6;
/// Bars this low on the screen belong to your own Pokémon's box.
const OWN_BOX_FROM: f64 = 0.8;
/// Height of the label area above a bar, relative to the bar's width: level line and name line.
const LABEL_HEIGHT: f64 = 0.42;
const LABEL_MARGIN: f64 = 0.25;

/// One opponent's label: `area` above the bar with the level and name line; the name is centred over `bar`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Label {
    pub area: Rect,
    pub bar: Rect,
}

/// The labels above the opponents' HP bars, top to bottom.
pub fn label_areas(image: &RgbImage) -> Vec<Label> {
    let bounds = Rect::new(0, 0, image.width as i32, image.height as i32);
    let mut labels = Vec::new();
    for bar in bars(image) {
        if bar.y as f64 >= image.height as f64 * OWN_BOX_FROM {
            continue;
        }
        let margin = (bar.width as f64 * LABEL_MARGIN) as i32;
        let height = (bar.width as f64 * LABEL_HEIGHT) as i32;
        let area = Rect::new(bar.x - margin, bar.y - height, bar.width + 2 * margin, height).intersection(&bounds);
        if !area.is_empty() {
            labels.push(Label { area, bar });
        }
    }
    labels.sort_by_key(|label| (label.area.y, label.area.x));
    labels
}

/// Flat rectangles of saturated colour: rows of bar-coloured runs stacked with nearly the same extent.
pub(crate) fn bars(image: &RgbImage) -> Vec<Rect> {
    let width = image.width as i32;
    let height = image.height as i32;
    let rgb = &image.pixels;
    let mut open: Vec<Rect> = Vec::new();
    let mut done: Vec<Rect> = Vec::new();
    for y in 0..height {
        let mut next = Vec::new();
        for (start, end) in runs(rgb, width, y) {
            let row = Rect::new(start, y, end - start, 1);
            match open.iter().position(|bar| continues(bar, start, end)) {
                Some(index) => next.push(open.remove(index).union(&row)),
                None => next.push(row),
            }
        }
        done.append(&mut open);
        open = next;
    }
    done.append(&mut open);
    done.into_iter()
        .filter(|fill| fill.height >= MIN_HEIGHT && fill.height <= MAX_HEIGHT)
        .map(|fill| with_empty_part(rgb, width, height, fill))
        .filter(|bar| bar.width >= MIN_WIDTH && bar.width >= bar.height * MIN_ASPECT && in_track(rgb, width, height, bar))
        .collect()
}

/// A run in the next row belongs to the bar if both ends line up, or one end does and it covers most of the bar.
fn continues(bar: &Rect, start: i32, end: i32) -> bool {
    let same_start = (bar.x - start).abs() <= RAGGED_ENDS;
    let same_end = (bar.right() - end).abs() <= RAGGED_ENDS;
    let overlap = bar.right().min(end) - bar.x.max(start);
    same_start && same_end
        || (same_start || same_end) && overlap as f64 >= MIN_ROW_OVERLAP * bar.width.max(end - start) as f64
}

/// The coloured part of a bar and the dark, even empty part right of it, if most rows of the fill go on into it (the
/// lighter edge rows may not). It ends before [`MAX_ASPECT`] (at a frame or a brighter background) and differs from
/// the pixels above and below it: a full bar in front of a dark wall has no empty part.
fn with_empty_part(rgb: &[u32], width: i32, height: i32, fill: Rect) -> Rect {
    let start = fill.right() + FILL_EDGE;
    let limit = width.min(fill.x + fill.height * MAX_ASPECT);
    let mut ends = Vec::new();
    for y in fill.y..fill.bottom() {
        let mut row_end = start;
        while row_end < limit && is_empty_part(px(rgb, width, row_end, y), px(rgb, width, row_end - 1, y), row_end == start) {
            row_end += 1;
        }
        if row_end - start >= MIN_FILL_WIDTH {
            ends.push(row_end);
        }
    }
    if (ends.len() as f64) < fill.height as f64 * MIN_TRACK_SHARE {
        return fill; // a full bar, or something else right of the fill
    }
    ends.sort_unstable();
    let end = ends[ends.len() / 2];
    let bar = end < limit && is_even(rgb, width, &fill, start, end) && stands_out(rgb, width, height, &fill, start, end);
    if bar { Rect::new(fill.x, fill.y, end - fill.x, fill.height) } else { fill }
}

/// The empty part is a band about as high as the fill: from its middle row up and down, within the fill's height,
/// comes a row of mostly another colour (frame or scene). A dark, even wall behind a full bar goes on further.
fn stands_out(rgb: &[u32], width: i32, height: i32, fill: &Rect, start: i32, end: i32) -> bool {
    let middle = fill.y + fill.height / 2;
    let empty = mean_colour(rgb, width, start, end, middle);
    different_row_within(rgb, width, height, middle - 1, -1, fill.height, start, end, empty)
        && different_row_within(rgb, width, height, middle + 1, 1, fill.height, start, end, empty)
}

#[allow(clippy::too_many_arguments)]
fn different_row_within(rgb: &[u32], width: i32, height: i32, first: i32, step: i32, rows: i32, start: i32, end: i32, colour: u32) -> bool {
    let mut y = first;
    let mut row = 0;
    while row < rows && y >= 0 && y < height {
        let different = (start..end).filter(|&x| differs_by(px(rgb, width, x, y), colour) > EMPTY_TOLERANCE).count();
        if different as f64 >= (end - start) as f64 * MIN_TRACK_SHARE {
            return true;
        }
        y += step;
        row += 1;
    }
    false
}

fn mean_colour(rgb: &[u32], width: i32, start: i32, end: i32, y: i32) -> u32 {
    let (mut r, mut g, mut b) = (0u64, 0u64, 0u64);
    for x in start..end {
        let p = px(rgb, width, x, y);
        r += ((p >> 16) & 0xFF) as u64;
        g += ((p >> 8) & 0xFF) as u64;
        b += (p & 0xFF) as u64;
    }
    let n = (end - start).max(1) as u64;
    ((r / n) as u32) << 16 | ((g / n) as u32) << 8 | (b / n) as u32
}

/// An empty bar part has one colour per row, unlike sparkles or leaves on a dark background.
fn is_even(rgb: &[u32], width: i32, fill: &Rect, start: i32, end: i32) -> bool {
    let mut even = 0;
    for y in fill.y..fill.bottom() {
        let mean = mean_colour(rgb, width, start, end, y);
        even += (start..end).filter(|&x| differs_by(px(rgb, width, x, y), mean) <= EMPTY_TOLERANCE).count();
    }
    even as f64 >= ((end - start) * fill.height) as f64 * MIN_TRACK_SHARE
}

fn is_empty_part(pixel: u32, left: u32, first: bool) -> bool {
    !is_bar_colour(pixel)
        && brightness(pixel) <= MAX_EMPTY_BRIGHTNESS
        && (first || (brightness(pixel) - brightness(left)).abs() <= EMPTY_STEP)
}

/// HP bars run in a frame or track: the rows right above and below are mostly not bar-coloured, unlike a strip of
/// grass. Translucent frames take on the colour behind them, so only bar colours count against it.
fn in_track(rgb: &[u32], width: i32, height: i32, bar: &Rect) -> bool {
    for y in [bar.y - TRACK_DISTANCE, bar.bottom() - 1 + TRACK_DISTANCE] {
        if y < 0 || y >= height {
            return false;
        }
        let track = (bar.x..bar.right()).filter(|&x| !is_bar_colour(px(rgb, width, x, y))).count();
        if (track as f64) < bar.width as f64 * MIN_TRACK_SHARE {
            return false;
        }
    }
    true
}

/// Runs of pixels in one row that have a saturated colour of similar hue: (start, end exclusive).
fn runs(rgb: &[u32], width: i32, y: i32) -> Vec<(i32, i32)> {
    let mut runs = Vec::new();
    let mut start = -1;
    let mut start_color = 0;
    for x in 0..=width {
        let pixel = if x < width { px(rgb, width, x, y) } else { 0 };
        let bar = x < width && is_bar_colour(pixel) && (start < 0 || similar(pixel, start_color));
        if bar {
            start_color = pixel; // compared with the previous pixel: bars have a gradient
        }
        if bar && start < 0 {
            start = x;
            start_color = pixel;
        } else if !bar && start >= 0 {
            if x - start >= MIN_FILL_WIDTH {
                runs.push((start, x));
            }
            start = if x < width && is_bar_colour(pixel) { x } else { -1 };
            start_color = pixel;
        }
    }
    runs
}

fn px(rgb: &[u32], width: i32, x: i32, y: i32) -> u32 {
    rgb[(y * width + x) as usize]
}

/// Green, yellow, orange or red with high saturation: red or green is the strongest channel, not blue.
fn is_bar_colour(pixel: u32) -> bool {
    let (r, g, b) = super::preprocess::channels(pixel);
    chroma(pixel) >= MIN_CHROMA && b < r.max(g)
}

fn brightness(pixel: u32) -> i32 {
    let (r, g, b) = super::preprocess::channels(pixel);
    r.max(g).max(b)
}

fn chroma(pixel: u32) -> i32 {
    let (r, g, b) = super::preprocess::channels(pixel);
    r.max(g).max(b) - r.min(g).min(b)
}

fn similar(a: u32, b: u32) -> bool {
    differs_by(a, b) < 60
}

/// Largest difference of the two colours in one channel.
fn differs_by(a: u32, b: u32) -> i32 {
    let (ar, ag, ab) = super::preprocess::channels(a);
    let (br, bg, bb) = super::preprocess::channels(b);
    (ar - br).abs().max((ag - bg).abs()).max((ab - bb).abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene_with_bar(fill_width: usize, total_width: usize) -> RgbImage {
        let mut image = RgbImage::filled(400, 300, 0x6080A0); // a bluish scene
        // A frame (light grey track) around the bar.
        for y in 96..112 {
            for x in 96..100 + total_width + 4 {
                image.set(x, y, 0xD0D0D0);
            }
        }
        for y in 100..108 {
            for x in 100..100 + total_width {
                image.set(x, y, if x < 100 + fill_width { 0x30D050 } else { 0x303030 });
            }
        }
        image
    }

    #[test]
    fn finds_a_full_bar_and_the_label_above_it() {
        let image = scene_with_bar(120, 120);
        let found = bars(&image);
        assert_eq!(found, vec![Rect::new(100, 100, 120, 8)]);
        let labels = label_areas(&image);
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].area, Rect::new(70, 50, 180, 50));
    }

    #[test]
    fn an_almost_empty_bar_counts_with_its_empty_part() {
        let image = scene_with_bar(10, 120);
        assert_eq!(bars(&image), vec![Rect::new(100, 100, 120, 8)]);
    }

    #[test]
    fn bars_low_on_the_screen_are_your_own() {
        let mut image = RgbImage::filled(400, 300, 0x6080A0);
        for y in 260..268 {
            for x in 100..220 {
                image.set(x, y, 0x30D050);
            }
        }
        assert_eq!(bars(&image).len(), 1);
        assert!(label_areas(&image).is_empty());
    }
}
