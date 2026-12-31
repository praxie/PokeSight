//! Screenshots of parts of the desktop: where the emulator shows the battle screen.

use std::cell::RefCell;
use std::fmt;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::ocr::RgbImage;

/// A rectangle on the desktop in screen pixels, e.g. where the emulator shows the battle screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "RawRegion")]
pub struct CaptureRegion {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Deserialize)]
struct RawRegion {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

impl TryFrom<RawRegion> for CaptureRegion {
    type Error = String;

    fn try_from(raw: RawRegion) -> Result<CaptureRegion, String> {
        CaptureRegion::new(raw.x, raw.y, raw.width, raw.height)
    }
}

impl CaptureRegion {
    pub const MIN_SIZE: i32 = 32;

    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Result<CaptureRegion, String> {
        if width < Self::MIN_SIZE || height < Self::MIN_SIZE {
            return Err(format!("Capture region must be at least {0} x {0} pixels", Self::MIN_SIZE));
        }
        Ok(CaptureRegion { x, y, width, height })
    }

    /// Reads `x,y,width,height`; `None` if invalid.
    pub fn parse(text: &str) -> Option<CaptureRegion> {
        let parts: Vec<i32> = text.split(',').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
        match parts[..] {
            [x, y, w, h] => CaptureRegion::new(x, y, w, h).ok(),
            _ => None,
        }
    }
}

impl fmt::Display for CaptureRegion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} × {} at ({}, {})", self.width, self.height, self.x, self.y)
    }
}

/// Takes a screenshot of a part of the desktop.
pub trait ScreenSource: Send {
    fn capture(&mut self, region: &CaptureRegion) -> Result<RgbImage, String>;
}

/// Desktop areas that must not be read: PokeSight's own window, which shows Pokémon names itself. Shared between the
/// interface, which keeps it up to date, and the scanner thread.
pub type Masks = std::sync::Arc<std::sync::Mutex<Vec<CaptureRegion>>>;

/// A screen source that blacks out the masked areas of every capture, so the scanner never reads PokeSight's own
/// cards (with no area selected the whole screen is read, PokeSight included).
pub struct MaskedScreen {
    inner: Box<dyn ScreenSource>,
    masks: Masks,
}

impl MaskedScreen {
    pub fn new(inner: Box<dyn ScreenSource>, masks: Masks) -> MaskedScreen {
        MaskedScreen { inner, masks }
    }
}

impl ScreenSource for MaskedScreen {
    fn capture(&mut self, region: &CaptureRegion) -> Result<RgbImage, String> {
        let mut image = self.inner.capture(region)?;
        let masks = self.masks.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for mask in masks {
            let left = mask.x.max(region.x) - region.x;
            let top = mask.y.max(region.y) - region.y;
            let right = (mask.x + mask.width).min(region.x + region.width) - region.x;
            let bottom = (mask.y + mask.height).min(region.y + region.height) - region.y;
            for y in top.max(0)..bottom.min(image.height as i32) {
                for x in left.max(0)..right.min(image.width as i32) {
                    image.set(x as usize, y as usize, 0);
                }
            }
        }
        Ok(image)
    }
}

/// One monitor's place on the desktop and its screenshot, for the area selector.
pub struct MonitorShot {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub image: RgbImage,
}

/// How often [`DesktopScreen`] re-enumerates monitors (in case one is plugged in or moved).
const MONITOR_CACHE_TTL: Duration = Duration::from_secs(30);

type MonitorEntry = (xcap::Monitor, (i32, i32, i32, i32));
type CachedMonitors = (Vec<MonitorEntry>, Option<Instant>);

// `xcap::Monitor` holds a platform handle (`HMONITOR` on Windows) that is `!Send`, so the cache lives per thread
// (the battle monitor does all captures on one worker thread).
thread_local! {
    static MONITOR_CACHE: RefCell<CachedMonitors> = const { RefCell::new((Vec::new(), None)) };
}

/// Screenshots with the platform's screen capture (xcap): works with any emulator.
#[derive(Default)]
pub struct DesktopScreen;

impl DesktopScreen {
    /// Every monitor with its screenshot.
    pub fn all_monitors() -> Result<Vec<MonitorShot>, String> {
        let mut shots = Vec::new();
        for monitor in xcap::Monitor::all().map_err(|e| e.to_string())? {
            let (x, y, w, h) = bounds(&monitor)?;
            let image = monitor.capture_image().map_err(|e| e.to_string())?;
            shots.push(MonitorShot { x, y, width: w, height: h, image: from_rgba(&image) });
        }
        Ok(shots)
    }

    fn refresh_monitors(cache: &mut CachedMonitors) -> Result<(), String> {
        let mut list = Vec::new();
        for monitor in xcap::Monitor::all().map_err(|e| e.to_string())? {
            let b = bounds(&monitor)?;
            list.push((monitor, b));
        }
        cache.0 = list;
        cache.1 = Some(Instant::now());
        Ok(())
    }

    fn capture_cached(monitors: &[MonitorEntry], region: &CaptureRegion) -> Result<RgbImage, String> {
        let mut result: Option<RgbImage> = None;
        let mut any = false;
        for (monitor, (mx, my, mw, mh)) in monitors {
            let (mx, my, mw, mh) = (*mx, *my, *mw, *mh);
            let left = region.x.max(mx);
            let top = region.y.max(my);
            let right = (region.x + region.width).min(mx + mw);
            let bottom = (region.y + region.height).min(my + mh);
            if right <= left || bottom <= top {
                continue;
            }
            let part = monitor
                .capture_region((left - mx) as u32, (top - my) as u32, (right - left) as u32, (bottom - top) as u32)
                .map_err(|e| e.to_string())?;
            let (pw, ph) = ((right - left) as usize, (bottom - top) as usize);
            // Common fast path: the whole capture lies on one monitor at 1:1 scale, so skip the extra copy.
            if !any
                && left == region.x
                && top == region.y
                && pw == region.width as usize
                && ph == region.height as usize
                && part.width() as usize == pw
                && part.height() as usize == ph
            {
                return Ok(from_rgba(&part));
            }
            let buf = result.get_or_insert_with(|| RgbImage::filled(region.width as usize, region.height as usize, 0));
            let raw = part.as_raw();
            let (part_w, part_h) = (part.width() as usize, part.height() as usize);
            let dst_x0 = (left - region.x) as usize;
            let dst_y0 = (top - region.y) as usize;
            if part_w == pw && part_h == ph {
                for y in 0..ph {
                    let src_row = y * part_w * 4;
                    let dst_row = (dst_y0 + y) * buf.width + dst_x0;
                    for x in 0..pw {
                        let p = &raw[src_row + x * 4..src_row + x * 4 + 3];
                        buf.pixels[dst_row + x] = (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32;
                    }
                }
            } else {
                for y in 0..ph {
                    let sy = (y * part_h / ph).min(part_h - 1);
                    let src_row = sy * part_w * 4;
                    let dst_row = (dst_y0 + y) * buf.width + dst_x0;
                    for x in 0..pw {
                        let sx = (x * part_w / pw).min(part_w - 1);
                        let p = &raw[src_row + sx * 4..src_row + sx * 4 + 3];
                        buf.pixels[dst_row + x] = (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32;
                    }
                }
            }
            any = true;
        }
        if any {
            Ok(result.unwrap())
        } else {
            Err(format!("The area {region} is not on any screen"))
        }
    }
}

fn bounds(monitor: &xcap::Monitor) -> Result<(i32, i32, i32, i32), String> {
    let e = |e: xcap::XCapError| e.to_string();
    Ok((monitor.x().map_err(e)?, monitor.y().map_err(e)?, monitor.width().map_err(e)? as i32, monitor.height().map_err(e)? as i32))
}

fn from_rgba(image: &image::RgbaImage) -> RgbImage {
    let pixels = image
        .as_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32)
        .collect();
    RgbImage::new(image.width() as usize, image.height() as usize, pixels)
}

/// The primary monitor, read when no area is selected; `None` if no monitor is found.
pub fn primary_screen() -> Option<CaptureRegion> {
    let monitors = xcap::Monitor::all().ok()?;
    let monitor = monitors.iter().find(|m| m.is_primary().unwrap_or(false)).or(monitors.first())?;
    let (x, y, w, h) = bounds(monitor).ok()?;
    CaptureRegion::new(x, y, w, h).ok()
}

impl ScreenSource for DesktopScreen {
    /// The part of the region on each monitor, put together; parts outside every monitor stay black. With display
    /// scaling the monitor's screenshot can have more pixels than its desktop size: it is mapped back.
    fn capture(&mut self, region: &CaptureRegion) -> Result<RgbImage, String> {
        MONITOR_CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            if cache.1.is_none_or(|t| t.elapsed() >= MONITOR_CACHE_TTL) {
                Self::refresh_monitors(&mut cache)?;
            }
            match Self::capture_cached(&cache.0, region) {
                Ok(img) => Ok(img),
                Err(_) => {
                    // Monitors may have been reconfigured: refresh once and retry.
                    Self::refresh_monitors(&mut cache)?;
                    Self::capture_cached(&cache.0, region)
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_parse_and_print() {
        assert_eq!(CaptureRegion::parse("10, 20, 300, 200"), Some(CaptureRegion::new(10, 20, 300, 200).unwrap()));
        assert_eq!(CaptureRegion::parse("10,20,3,200"), None);
        assert_eq!(CaptureRegion::parse("a,b,c,d"), None);
        assert_eq!(CaptureRegion::new(1, 2, 300, 200).unwrap().to_string(), "300 × 200 at (1, 2)");
    }

    #[test]
    fn tiny_regions_are_rejected_when_read() {
        assert!(serde_yaml::from_str::<CaptureRegion>("{x: 0, y: 0, width: 10, height: 10}").is_err());
        assert!(serde_yaml::from_str::<CaptureRegion>("{x: 0, y: 0, width: 100, height: 40}").is_ok());
    }

    struct White;
    impl ScreenSource for White {
        fn capture(&mut self, region: &CaptureRegion) -> Result<RgbImage, String> {
            Ok(RgbImage::filled(region.width as usize, region.height as usize, 0xFFFFFF))
        }
    }

    #[test]
    fn masked_areas_are_blacked_out() {
        let masks: Masks = Default::default();
        masks.lock().unwrap().push(CaptureRegion::new(150, 100, 40, 40).unwrap());
        let mut screen = MaskedScreen::new(Box::new(White), masks);
        let image = screen.capture(&CaptureRegion::new(100, 100, 64, 64).unwrap()).unwrap();
        assert_eq!(image.get(49, 0), 0xFFFFFF);
        assert_eq!(image.get(50, 0), 0);
        assert_eq!(image.get(63, 39), 0);
        assert_eq!(image.get(63, 40), 0xFFFFFF);
    }
}
