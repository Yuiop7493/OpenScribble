//! Turns the things in `assets/things/words.txt` into the numbers that the app
//! compares with those of a photo (see `src/vision.rs`): `words.bin`, 768 for
//! each line, one byte each.
//!
//! Needs `onnx/text_model_fp16.onnx` (565 MB) and `tokenizer.json` from
//! <https://huggingface.co/onnx-community/siglip2-base-patch16-224-ONNX>, both
//! in one folder, and ONNX Runtime. From the main folder:
//!
//! cargo run --release --manifest-path packaging/things/Cargo.toml
//!     --target-dir target/things -- <folder> <onnxruntime.dll or .so>

use std::error::Error;
use std::fs;

use ort::session::Session;
use ort::value::Tensor;
use tokenizers::Tokenizer;

/// How long the model wants every text to be.
const LENGTH: usize = 64;

fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let [folder, runtime] = &arguments[..] else {
        return Err("give the folder of the model and ONNX Runtime".into());
    };
    let environment = ort::init_from(runtime)?.build()?;
    let mut model = Session::builder(&environment)?
        .commit_from_file(format!("{folder}/text_model_fp16.onnx"))?;
    let tokenizer = Tokenizer::from_file(format!("{folder}/tokenizer.json"))?;

    let mut bytes = Vec::new();
    for line in fs::read_to_string("assets/things/words.txt")?.lines() {
        let name = line.split([',', '=']).next().unwrap_or_default().trim_end();
        // The sentence that the model was made with, in small letters.
        let text = format!("this is a photo of {}.", name.to_lowercase());
        let mut words: Vec<i64> =
            tokenizer.encode(text, true)?.get_ids().iter().map(|&id| id.into()).collect();
        words.resize(LENGTH, 0);
        let input = Tensor::from_array(([1, LENGTH], words))?;
        let output = model.run(ort::inputs!["input_ids" => input])?;
        let (_, numbers) = output["pooler_output"].try_extract_tensor::<f32>()?;
        let biggest = numbers.iter().fold(0f32, |biggest, number| biggest.max(number.abs()));
        let byte = |number: &f32| ((number / biggest * 127.0).round() as i8).cast_unsigned();
        bytes.extend(numbers.iter().map(byte));
    }
    fs::write("assets/things/words.bin", &bytes)?;
    println!("{} bytes", bytes.len());
    Ok(())
}
