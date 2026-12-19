//! Downloads the Tesseract language models (tessdata_fast 4.1.0, pinned by checksum) into OUT_DIR, where
//! `src/ocr/tesseract.rs` embeds them. Set POKESIGHT_TESSDATA to a directory that already holds `eng.traineddata`
//! and `deu.traineddata` to build without network access.

use std::path::{Path, PathBuf};

const MODELS: [(&str, &str); 2] = [
    ("eng", "7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2"),
    ("deu", "19d219bbb6672c869d20a9636c6816a81eb9a71796cb93ebe0cb1530e2cdb22d"),
];
const URL: &str = "https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/4.1.0";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=POKESIGHT_TESSDATA");
    if std::env::var_os("CARGO_FEATURE_TESSERACT").is_none() {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("tessdata");
    std::fs::create_dir_all(&out).unwrap();
    let local = std::env::var_os("POKESIGHT_TESSDATA").map(PathBuf::from);
    for (model, expected) in MODELS {
        let target = out.join(format!("{model}.traineddata"));
        if target.exists() && sha256(&target) == expected {
            continue;
        }
        match &local {
            Some(dir) => {
                std::fs::copy(dir.join(format!("{model}.traineddata")), &target)
                    .unwrap_or_else(|e| panic!("POKESIGHT_TESSDATA: cannot copy {model}.traineddata: {e}"));
            }
            None => download(&format!("{URL}/{model}.traineddata"), &target),
        }
        let actual = sha256(&target);
        if actual != expected {
            let _ = std::fs::remove_file(&target);
            panic!("Checksum mismatch for {model}.traineddata: expected {expected}, got {actual}");
        }
    }
}

/// With curl, which Windows 10+, macOS and Linux distributions ship.
fn download(url: &str, target: &Path) {
    let status = std::process::Command::new("curl")
        .args(["--fail", "--location", "--silent", "--show-error", "--retry", "3", "--output"])
        .arg(target)
        .arg(url)
        .status()
        .unwrap_or_else(|e| panic!("curl is needed to download the OCR models (or set POKESIGHT_TESSDATA): {e}"));
    assert!(status.success(), "Downloading {url} failed; set POKESIGHT_TESSDATA to a directory with the models");
}

fn sha256(file: &Path) -> String {
    use sha2::Digest;
    let bytes = std::fs::read(file).unwrap_or_default();
    sha2::Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect()
}
