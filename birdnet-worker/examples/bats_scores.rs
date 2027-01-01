//! What BattyBirdNET gives for WAV files, as the app runs it (windows of 0.56 s end to
//! end, no step between them), for `research/call-figures/against_batty.py`:
//!
//!   cargo run --profile quick -p birdnet-worker --example bats_scores -- \
//!     backbone.onnx head.onnx labels.txt folder > scores.jsonl
//!
//! One line of JSON for each file: its name and, for each window, the confidence of
//! each label in the order of the labels file.

use birdnet_worker::engine::{sigmoid, Backbone, Head};
use birdnet_worker::windows::Windower;
use oversample_ipc::classifier::Method;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [backbone, head, labels, folder] = &args[..] else {
        panic!("usage: bats_scores backbone.onnx head.onnx labels.txt folder");
    };
    let read = |path: &str| std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let backbone = Backbone::load(&read(backbone)).unwrap();
    let head = Head::load(&read(head)).unwrap();
    let labels = String::from_utf8(read(labels)).unwrap().lines().count();
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "wav"))
        .collect();
    files.sort();
    for path in files {
        let audio = match oversample_core::audio::loader::load_audio(&std::fs::read(&path).unwrap())
        {
            Ok(audio) => audio,
            Err(e) => {
                eprintln!("{}: {e}", path.display());
                continue;
            }
        };
        let mut cut = Windower::new(Method::Bats, audio.sample_rate);
        let mut windows = cut.push(&audio.samples);
        windows.extend(cut.finish());
        let windows: Vec<String> = windows
            .iter()
            .map(|w| {
                let heard = backbone.run(&w.samples).unwrap();
                let logits = head.run(&heard.embedding).unwrap();
                assert_eq!(logits.len(), labels);
                let all: Vec<String> = logits
                    .iter()
                    .map(|&x| format!("{:.5}", sigmoid(x)))
                    .collect();
                format!("[{}]", all.join(","))
            })
            .collect();
        let name = path.file_name().unwrap().to_string_lossy();
        println!(
            "{{\"file\":\"{name}\",\"windows\":[{}]}}",
            windows.join(",")
        );
    }
}
