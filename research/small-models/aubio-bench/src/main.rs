use aubio::{OnsetMode, Tempo};
use std::io::Read;
// f32 mono on stdin, rate as the argument; prints the beats' times. As in loop-pup's beat.rs.
fn main() {
    let rate: u32 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut b = vec![];
    std::io::stdin().read_to_end(&mut b).unwrap();
    let x: Vec<f32> = b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    let mode = match std::env::args().nth(2).as_deref() {
        Some("specflux") => OnsetMode::SpecFlux,
        Some("hfc") => OnsetMode::Hfc,
        Some("energy") => OnsetMode::Energy,
        Some("kl") => OnsetMode::Kl,
        Some("mkl") => OnsetMode::Mkl,
        Some("phase") => OnsetMode::Phase,
        _ => OnsetMode::Complex,
    };
    let mut t = Tempo::new(mode, 1024, 512, rate).unwrap();
    let began = std::time::Instant::now();
    for (i, h) in x.chunks_exact(512).enumerate() {
        if t.do_result(h).unwrap() > 0.0 {
            println!("{} {} {} {}", t.get_last_s(), t.get_bpm(), t.get_confidence(), (i + 1) as f32 * 512.0 / rate as f32);
        }
    }
    eprintln!("{:.1} ms for {:.0} s", began.elapsed().as_secs_f64() * 1e3, x.len() as f32 / rate as f32);
}
