//! Loads each model from `export.py` and `cut.py` in tract, compares its answer
//! with onnxruntime's and times it. One thread, as in the app's worker.
use small_models_engine::Net;
use std::time::Instant;
use tract_onnx::prelude::TractResult;

fn floats(path: &str) -> Vec<f32> {
    let b = std::fs::read(path).expect(path);
    b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect()
}

fn test(dir: &str, name: &str, shape: &[usize], outputs: &[&str], seconds: f64) -> TractResult<()> {
    let began = Instant::now();
    let net = Net::load(&std::fs::read(format!("{dir}/{name}.onnx"))?, shape, outputs)?;
    let load = began.elapsed().as_secs_f64();
    let x = floats(&format!("{dir}/{name}.in.f32"));
    let want = floats(&format!("{dir}/{name}.out.f32"));
    let (mut times, mut got) = (vec![], vec![]);
    for _ in 0..5 {
        let t = Instant::now();
        got = net.run(&x)?;
        times.push(t.elapsed().as_secs_f64() * 1e3);
    }
    times.sort_by(f64::total_cmp);
    let off = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
    let size = want.iter().map(|v| v.abs()).fold(0f32, f32::max);
    println!(
        "{name:10} load {load:.2} s, {:.0} ms (fastest) {:.0} ms (middle) for {seconds} s of sound; {} of {} values, largest difference {off:.4} of {size:.1}",
        times[0], times[2], got.len(), want.len()
    );
    Ok(())
}

fn main() {
    let dir = std::env::args().nth(1).expect("the folder of export.py's files");
    let notes = ["StatefulPartitionedCall:1", "StatefulPartitionedCall:2"];
    let tests: [(&str, &[usize], &[&str], f64); 4] = [
        ("notes", &[1, 43844, 1], &notes, 2.0),
        ("beats", &[1, 500, 128], &[], 10.0),
        ("tags", &[1, 1, 128, 300], &[], 3.0),
        ("speech1-2s", &[1, 80, 200], &[], 2.0),
    ];
    for (name, shape, out, s) in tests {
        if let Err(e) = test(&dir, name, shape, out, s) {
            println!("{name:10} does NOT run: {e:?}");
        }
    }
}
