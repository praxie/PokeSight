//! OCR with Tesseract. The language models are embedded in the executable (see `build.rs`) and written to a
//! temporary directory because Tesseract only loads models from files. Not thread-safe: one engine per thread.

use std::ffi::{CStr, CString};
use std::os::raw::c_int;
use std::ptr;

use tesseract_sys::*;

use super::{GrayImage, TextRecognizer, Word};
use crate::ruleset::Language;

const ENG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/tessdata/eng.traineddata"));
const DEU: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/tessdata/deu.traineddata"));
const SPA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/tessdata/spa.traineddata"));

pub struct TesseractRecognizer {
    api: *mut TessBaseAPI,
    /// Deleted when the recognizer is dropped.
    _data: tempfile::TempDir,
}

// The engine is only used by the thread that owns the recognizer; moving it between threads is fine.
unsafe impl Send for TesseractRecognizer {}

impl TesseractRecognizer {
    pub fn new(language: Language) -> Result<TesseractRecognizer, String> {
        let (model, bytes) = match language {
            Language::En => ("eng", ENG),
            Language::De => ("deu", DEU),
            Language::Es => ("spa", SPA),
        };
        let data = tempfile::Builder::new().prefix("pokesight-tessdata").tempdir().map_err(|e| e.to_string())?;
        std::fs::write(data.path().join(format!("{model}.traineddata")), bytes).map_err(|e| e.to_string())?;
        let path = CString::new(data.path().to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        let model_name = CString::new(model).unwrap();
        // SAFETY: plain C API calls on a handle we own; strings outlive the calls.
        unsafe {
            let api = TessBaseAPICreate();
            if api.is_null() {
                return Err("Tesseract could not be started".into());
            }
            let recognizer = TesseractRecognizer { api, _data: data };
            if TessBaseAPIInit3(api, path.as_ptr(), model_name.as_ptr()) != 0 {
                return Err(format!("Tesseract could not load the OCR model {model}"));
            }
            // Automatic layout analysis copes with one name box as well as a whole screen. Sparse-text mode found
            // nothing on rendered name boxes, and a character whitelist made Tesseract drop the spaces between words.
            TessBaseAPISetPageSegMode(api, TessPageSegMode_PSM_AUTO);
            recognizer.set("user_defined_dpi", "300");
            // Tesseract's diagnostics ("Empty page!!" on every blank read) go to this file instead of the console.
            recognizer.set("debug_file", if cfg!(windows) { "NUL" } else { "/dev/null" });
            Ok(recognizer)
        }
    }

    fn set(&self, name: &str, value: &str) {
        let name = CString::new(name).unwrap();
        let value = CString::new(value).unwrap();
        // SAFETY: valid handle and NUL-terminated strings.
        unsafe {
            TessBaseAPISetVariable(self.api, name.as_ptr(), value.as_ptr());
        }
    }
}

impl TextRecognizer for TesseractRecognizer {
    fn read(&mut self, image: &GrayImage) -> Result<Vec<Word>, String> {
        let Some((cropped, dx, dy)) = super::crop_to_ink(image) else {
            return Ok(Vec::new());
        };
        let target = cropped.as_ref().unwrap_or(image);
        let mut words = Vec::new();
        // SAFETY: the image buffer lives until Clear(); every returned text and iterator is freed.
        unsafe {
            TessBaseAPISetImage(
                self.api,
                target.pixels.as_ptr(),
                target.width as c_int,
                target.height as c_int,
                1,
                target.width as c_int,
            );
            if TessBaseAPIRecognize(self.api, ptr::null_mut()) != 0 {
                TessBaseAPIClear(self.api);
                return Err("Tesseract failed to recognize the image".into());
            }
            let iterator = TessBaseAPIGetIterator(self.api);
            if !iterator.is_null() {
                let level = TessPageIteratorLevel_RIL_WORD;
                loop {
                    let text = TessResultIteratorGetUTF8Text(iterator, level);
                    if !text.is_null() {
                        let value = CStr::from_ptr(text).to_string_lossy().trim().to_string();
                        TessDeleteText(text);
                        let (mut left, mut top, mut right, mut bottom) = (0, 0, 0, 0);
                        let page = TessResultIteratorGetPageIterator(iterator);
                        TessPageIteratorBoundingBox(page, level, &mut left, &mut top, &mut right, &mut bottom);
                        if !value.is_empty() {
                            words.push(Word {
                                text: value,
                                left: left + dx,
                                top: top + dy,
                                right: right + dx,
                                bottom: bottom + dy,
                            });
                        }
                    }
                    if TessResultIteratorNext(iterator, level) == 0 {
                        break;
                    }
                }
                TessResultIteratorDelete(iterator);
            }
            TessBaseAPIClear(self.api);
        }
        Ok(words)
    }
}

impl Drop for TesseractRecognizer {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and freed exactly once.
        unsafe {
            TessBaseAPIEnd(self.api);
            TessBaseAPIDelete(self.api);
        }
    }
}
