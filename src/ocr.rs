//! Text recognition in photos with PaddleOCR (PP-OCRv6) models, run on this
//! computer through ONNX Runtime. Only in builds with the `ocr` feature.
//! The models download once, when the user agrees; photos never leave the
//! machine.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use oar_ocr::prelude::{OAROCRBuilder, PpOcrV6Size};

use crate::settings::OcrModel;

#[cfg(windows)]
const RUNTIME_FILE: &str = "onnxruntime.dll";
#[cfg(target_os = "macos")]
const RUNTIME_FILE: &str = "libonnxruntime.dylib";
#[cfg(all(unix, not(target_os = "macos")))]
const RUNTIME_FILE: &str = "libonnxruntime.so";

/// The dictionary shared by the Small and Medium models.
const SHARED_DICTIONARY: &str = "ppocrv6_dict.txt";

static RUNTIME_LOADED: AtomicBool = AtomicBool::new(false);

/// Where the models are kept: the app's data folder.
pub fn models_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_default()
        .join("openscribble")
        .join("models")
}

/// Points the OCR library at our models folder. Must run first thing in
/// `main`, while the program still has a single thread.
pub fn use_app_folder_for_models() {
    if std::env::var_os("OAR_HOME").is_none() {
        // SAFETY: called at the start of `main`, before any thread exists.
        unsafe { std::env::set_var("OAR_HOME", models_dir()) };
    }
}

fn models_home() -> PathBuf {
    std::env::var_os("OAR_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(models_dir)
}

fn files(model: OcrModel) -> [&'static str; 3] {
    match model {
        OcrModel::Tiny => [
            "pp-ocrv6_tiny_det.onnx",
            "pp-ocrv6_tiny_rec.onnx",
            "ppocrv6_tiny_dict.txt",
        ],
        OcrModel::Small => [
            "pp-ocrv6_small_det.onnx",
            "pp-ocrv6_small_rec.onnx",
            SHARED_DICTIONARY,
        ],
        OcrModel::Medium => [
            "pp-ocrv6_medium_det.onnx",
            "pp-ocrv6_medium_rec.onnx",
            SHARED_DICTIONARY,
        ],
    }
}

fn preset(model: OcrModel) -> OAROCRBuilder {
    OAROCRBuilder::pp_ocrv6(match model {
        OcrModel::Tiny => PpOcrV6Size::Tiny,
        OcrModel::Small => PpOcrV6Size::Small,
        OcrModel::Medium => PpOcrV6Size::Medium,
    })
}

/// True once the model's files have been downloaded.
pub fn models_ready(model: OcrModel) -> bool {
    let home = models_home();
    files(model).iter().all(|name| home.join(name).exists())
}

/// Downloads the model (from ModelScope, checked against known SHA-256 hashes).
pub fn download(model: OcrModel) -> Result<(), String> {
    load_runtime()?;
    preset(model)
        .build()
        .map(drop)
        .map_err(|error| error.to_string())
}

/// Deletes a downloaded model to free the space.
pub fn delete(model: OcrModel) -> io::Result<()> {
    let home = models_home();
    for name in files(model) {
        let shared = name == SHARED_DICTIONARY
            && OcrModel::ALL
                .iter()
                .any(|&other| other != model && models_ready(other));
        if shared {
            continue;
        }
        for path in [home.join(name), home.join(format!(".{name}.sha256"))] {
            match fs::remove_file(&path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
    }
    Ok(())
}

/// The text in the photo at `path`: words on the same line joined by spaces,
/// one line of text per line.
pub fn read_text(path: &Path, model: OcrModel) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    let image = crate::photos::decode_upright(&bytes)
        .map_err(|error| error.to_string())?
        .to_rgb8();
    load_runtime()?;
    // Built for each photo (0.2 s) and dropped right after: while loaded the
    // Small models take about 200 MB of RAM, and dropping them gives it back.
    let engine = preset(model).build().map_err(|error| error.to_string())?;
    let pages = engine
        .predict_with_rows(vec![image])
        .map_err(|error| error.to_string())?;
    match pages.first() {
        Some(page) => page
            .page
            .text_by_rows(&page.row_ids)
            .map_err(|error| error.to_string()),
        None => Ok(String::new()),
    }
}

/// Loads ONNX Runtime once: from `ORT_DYLIB_PATH` if set, else the copy next
/// to the program, else the system's.
fn load_runtime() -> Result<(), String> {
    if RUNTIME_LOADED.load(Ordering::Acquire) {
        return Ok(());
    }
    let path = match std::env::var_os("ORT_DYLIB_PATH") {
        Some(path) => PathBuf::from(path),
        None => std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join(RUNTIME_FILE)))
            .filter(|path| path.exists())
            .unwrap_or_else(|| PathBuf::from(RUNTIME_FILE)),
    };
    drop(ort::init_from(&path).map_err(|error| format!("{}: {error}", path.display()))?);
    RUNTIME_LOADED.store(true, Ordering::Release);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Instant;

    use crate::settings::OcrModel;

    /// Needs ONNX Runtime (`ORT_DYLIB_PATH`) and downloads the models the
    /// first time: `cargo test --release -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn reads_text_in_photos() {
        for (file, expected) in [
            ("tests/fixtures/ocr-clean.png", ["città", "Grüße", "12,50"]),
            ("tests/fixtures/ocr-photo.jpg", ["città", "Grüße", "12,50"]),
        ] {
            let start = Instant::now();
            let text = super::read_text(Path::new(file), OcrModel::Small).unwrap();
            println!(
                "--- {file} ({:.2} s)\n{text}",
                start.elapsed().as_secs_f32()
            );
            for word in expected {
                assert!(text.contains(word), "{word:?} not found in {file}");
            }
        }
    }
}
