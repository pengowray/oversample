//! Loads each model from `export.py` in tract, compares its answer with
//! onnxruntime's and times it. One thread, as in the app's worker.
use std::time::Instant;
use tract_onnx::prelude::*;

fn floats(path: &str) -> Vec<f32> {
    let b = std::fs::read(path).expect(path);
    b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect()
}

fn run(dir: &str, name: &str, shape: &[usize], outputs: &[&str], seconds: f64) -> TractResult<()> {
    let began = Instant::now();
    let mut m = tract_onnx::onnx()
        .model_for_path(format!("{dir}/{name}.onnx"))?
        .with_input_fact(0, f32::fact(shape).into())?;
    if !outputs.is_empty() {
        m = m.with_outputs_by_name(outputs.iter().copied())?;
    }
    let m = m.into_optimized()?.into_runnable()?;
    let load = began.elapsed().as_secs_f64();
    let x = Tensor::from_shape(shape, &floats(&format!("{dir}/{name}.in.f32")))?;
    let want = floats(&format!("{dir}/{name}.out.f32"));
    let mut times = vec![];
    let mut got = vec![];
    for _ in 0..5 {
        let t = Instant::now();
        let r = m.run(tvec!(x.clone().into()))?;
        times.push(t.elapsed().as_secs_f64());
        got = r.iter().flat_map(|o| o.to_plain_array_view::<f32>().unwrap().iter().copied().collect::<Vec<_>>()).collect();
    }
    times.sort_by(f64::total_cmp);
    let off = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
    let size = want.iter().map(|v| v.abs()).fold(0f32, f32::max);
    println!(
        "{name:10} runs: load {load:.2} s, {:.0} ms (fastest) {:.0} ms (middle) for {seconds} s of sound; {} of {} values, largest difference {off:.4} of {size:.1}",
        times[0] * 1e3, times[2] * 1e3, got.len(), want.len()
    );
    Ok(())
}

fn main() {
    let dir = std::env::args().nth(1).expect("the folder of export.py's files");
    let bp = ["StatefulPartitionedCall:1", "StatefulPartitionedCall:2"];
    let tests: [(&str, &[usize], &[&str], f64); 5] = [
        ("notes", &[1, 43844, 1], &bp, 2.0),
        ("beats", &[1, 500, 128], &[], 10.0),
        ("tags", &[1, 1, 128, 300], &[], 3.0),
        ("speech", &[1, 80, 3000], &["/layers.2/Add_1_output_0"], 30.0),
        ("speech1-2s", &[1, 80, 200], &[], 2.0),
    ];
    for (name, shape, out, s) in tests {
        if let Err(e) = run(&dir, name, shape, out, s) {
            println!("{name:10} does NOT run: {e:?}");
        }
    }
}
