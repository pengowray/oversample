//! BirdNET+ V3.0 through tract: one window of 96,000 samples (3 s at 32 kHz)
//! in; a 1,280-value embedding and 11,725 confidences out.
//!
//! The app downloads the official pruned float16 file unchanged. tract 0.23
//! cannot run it as published, so [`patch_proto`] changes the graph in memory
//! before tract builds it (`research/birdnet-v3-bench/README.md`, "tract:
//! obstacles and fixes"):
//!
//! - float16 weights become float32 (tract has no fast float16 convolution,
//!   and a Cast kept in the plan converts the weights on every run);
//! - Cast(to=float16) becomes Cast(to=float32);
//! - the head's ConstantOfShape with no value gets an explicit float32 zero
//!   (tract makes float64 zeros there, and the last Sigmoid fails on them).
//!
//! [`split_head`] then takes the last layer out, to run it on the window's 9
//! steps too: they say when in the window each class is heard. A second run of
//! it, on the 7 frequency bands, says where the best class is heard.
//!
//! The scores come out of the model's own sigmoid, so they are confidences
//! already: [`top_confidences`] ranks them without another one.

use crate::engine::top_confidences;
use oversample_ipc::classifier::{
    Score, V3_BANDS_HZ, V3_EMBEDDING_LEN, V3_STEPS, V3_WINDOW_SAMPLES,
};
use oversample_ipc::layers::{self, Layers};
use oversample_ipc::salient;
use oversample_ipc::who::{self, Heard};
use std::collections::{HashMap, HashSet};
use tract_onnx::pb::{ModelProto, TensorProto};
use tract_onnx::prelude::*;

const ONNX_FLOAT: i32 = 1;
const ONNX_FLOAT16: i32 = 10;
const ATTR_TENSOR: i32 = 4;

/// The tensor the embedding is averaged from: 1,280 values x 7 frequency
/// bands x 9 time steps, a step every 1/3 s (`research/latent-decode`).
const GRID: &str = "clamp_4";
/// The power of the model's average over the grid (a generalised mean), and
/// the smallest value it uses.
const GRID_POWER: f32 = 6.635_971_5;
const GRID_MIN: f32 = 6.103_515_6e-5;

/// Where the model is cut in two. Its last layer takes an embedding and gives
/// the classes' confidences. On its own it can also take the reading of each
/// step, and its weights (60 MB, 30 MB in the file) are still there once.
const EMBEDDING: &str = "embeddings";
const CONFIDENCES: &str = "predictions";
/// What the last layer gets in one go: the window's embedding, then its steps.
const ROWS: usize = 1 + V3_STEPS;

/// A class is heard in the steps that score at most this much under its best
/// step, before the sigmoid (`research/latent-decode/times.txt`: 91% of them
/// are in the sound, against 34% of the window).
const HEARD_WITHIN: f32 = 2.0;
/// The first and last step hear one side of their sound only, and are right
/// about half as often: they count when they are this much nearer.
const EDGE_NEARER: f32 = 2.0;

const BANDS: usize = V3_BANDS_HZ.len();
/// The best class of a window is heard in the frequency bands that score at
/// most this much under its best band, before the sigmoid, over the steps it
/// is heard in (`research/latent-decode/bands.txt`).
const BAND_WITHIN: f32 = 4.0;
/// Not looked at under this confidence, the app's lowest minimum for a match.
const BANDS_FROM: f32 = 0.05;

/// What [`patch_proto`] changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Patched {
    pub weights_to_f32: usize,
    pub casts_to_f32: usize,
    pub zeros_typed: usize,
}

/// Make a BirdNET+ V3.0 ONNX graph run in float32 in tract (the three changes
/// in the module notes). A float32 file only gets the last one.
pub fn patch_proto(proto: &mut tract_onnx::pb::ModelProto) -> Patched {
    let mut p = Patched::default();
    let Some(g) = proto.graph.as_mut() else {
        return p;
    };
    for t in g.initializer.iter_mut() {
        if t.data_type != ONNX_FLOAT16 {
            continue;
        }
        f16_tensor_to_f32(t);
        p.weights_to_f32 += 1;
    }
    for n in g.node.iter_mut() {
        match n.op_type.as_str() {
            "Cast" => {
                for a in n.attribute.iter_mut() {
                    if a.name == "to" && a.i == ONNX_FLOAT16 as i64 {
                        a.i = ONNX_FLOAT as i64;
                        p.casts_to_f32 += 1;
                    }
                }
            }
            "ConstantOfShape" if !n.attribute.iter().any(|a| a.name == "value") => {
                n.attribute.push(tract_onnx::pb::AttributeProto {
                    name: "value".into(),
                    r#type: ATTR_TENSOR,
                    t: Some(tract_onnx::pb::TensorProto {
                        dims: vec![1],
                        data_type: ONNX_FLOAT,
                        raw_data: 0f32.to_le_bytes().to_vec(),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
                p.zeros_typed += 1;
            }
            _ => {}
        }
    }
    p
}

/// Turn a float16 tensor into float32 in place (also used for BirdBox's
/// network, `crate::birdbox::network`).
pub(crate) fn f16_tensor_to_f32(t: &mut tract_onnx::pb::TensorProto) {
    let halves: Vec<u16> = if !t.raw_data.is_empty() {
        t.raw_data
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect()
    } else {
        // ONNX keeps float16 values in int32_data when raw_data is not used.
        t.int32_data.iter().map(|&v| v as u16).collect()
    };
    t.raw_data = halves
        .iter()
        .flat_map(|&h| f16::from_bits(h).to_f32().to_le_bytes())
        .collect();
    t.int32_data.clear();
    t.data_type = ONNX_FLOAT;
}

/// Takes the last layer out of the model: the nodes from [`EMBEDDING`] to
/// [`CONFIDENCES`] and their weights, as a model of their own.
fn split_head(proto: &mut ModelProto) -> TractResult<ModelProto> {
    let missing = |what: &str| TractError::msg(format!("the model has no {what} output"));
    let g = (proto.graph.as_mut()).ok_or_else(|| TractError::msg("the model has no graph"))?;
    let info = |name: &str| (g.output.iter().find(|o| o.name == name)).ok_or_else(|| missing(name));
    let (embedding, confidences) = (info(EMBEDDING)?.clone(), info(CONFIDENCES)?.clone());
    let makes: HashMap<&str, usize> = (g.node.iter().enumerate())
        .flat_map(|(i, n)| n.output.iter().map(move |o| (o.as_str(), i)))
        .collect();
    let (mut todo, mut inside, mut zeros) = (vec![CONFIDENCES], HashSet::new(), Vec::new());
    while let Some(name) = todo.pop() {
        let Some(&i) = makes.get(name).filter(|_| name != EMBEDDING) else {
            continue;
        };
        // The zeros that its sum starts from have the size of the input's
        // batch: one zero does for any size.
        if g.node[i].op_type == "ConstantOfShape" {
            zeros.push(TensorProto {
                name: name.into(),
                dims: vec![1],
                data_type: ONNX_FLOAT,
                raw_data: 0f32.to_le_bytes().to_vec(),
                ..Default::default()
            });
        } else if inside.insert(i) {
            todo.extend(g.node[i].input.iter().map(String::as_str));
        }
    }
    let mut head = tract_onnx::pb::GraphProto {
        input: vec![embedding.clone()],
        output: vec![confidences],
        ..Default::default()
    };
    let mut at = 0..;
    let (inside, outside) = (std::mem::take(&mut g.node).into_iter())
        .partition(|_| at.next().is_some_and(|i| inside.contains(&i)));
    (head.node, g.node) = (inside, outside);
    let uses = |nodes: &[tract_onnx::pb::NodeProto], t: &TensorProto| {
        nodes.iter().any(|n| n.input.contains(&t.name))
    };
    let (own, rest): (Vec<_>, Vec<_>) = (std::mem::take(&mut g.initializer).into_iter())
        .partition(|t| uses(&head.node, t) && !uses(&g.node, t));
    (head.initializer, g.initializer) = (own, rest);
    head.initializer.extend(zeros);
    g.output = vec![embedding];
    Ok(ModelProto {
        ir_version: proto.ir_version,
        opset_import: proto.opset_import.clone(),
        graph: Some(head),
        ..Default::default()
    })
}

/// The model's score for a class that has confidence `c`.
fn before_sigmoid(c: f32) -> f32 {
    let c = c.clamp(1e-30, 1.0 - 1e-7);
    (c / (1.0 - c)).ln()
}

/// In which steps a class is heard, as in [`Score::heard`]: `steps` has its
/// confidence in each, `None` in one without sound.
fn heard_in(steps: [Option<f32>; V3_STEPS]) -> u16 {
    let steps = steps.map(|c| c.map(before_sigmoid));
    let best = steps.iter().flatten().fold(f32::MIN, |a, &b| a.max(b));
    let mut heard = 0;
    for (k, s) in steps.iter().enumerate() {
        let edge = k == 0 || k == V3_STEPS - 1;
        let within = HEARD_WITHIN - if edge { EDGE_NEARER } else { 0.0 };
        if s.is_some_and(|s| s >= best - within) {
            heard |= 1 << k;
        }
    }
    heard
}

/// In which bands a class is heard, as in [`Score::bands`], from its confidence
/// in each.
fn bands_in(bands: [f32; BANDS]) -> u8 {
    let bands = bands.map(before_sigmoid);
    let best = bands.iter().fold(f32::MIN, |a, &b| a.max(b));
    (bands.iter().enumerate())
        .filter(|(_, &s)| s >= best - BAND_WITHIN)
        .fold(0, |bits, (b, _)| bits | 1 << b)
}

/// True when every sample is exactly zero (digital silence). The pruned model
/// scores such a window up to 0.25 for birds that are not there, so it is not
/// run. Quiet noise is fine: the model normalises the level.
pub fn is_digital_silence(window: &[f32]) -> bool {
    window.iter().all(|&s| s == 0.0)
}

/// -100 dBFS. Bat recordings made with a high-pass filter are quieter than
/// this up to 15 kHz: only rounding noise is left there, which the model would
/// read as faint insects. The quietest recordings of audible sound tried are
/// at -87 dBFS.
const NO_SOUND_RMS: f32 = 1e-5;

/// Which of a window's steps have no sound for the model: they and the steps
/// beside them are below [`NO_SOUND_RMS`] from 150 Hz up.
pub fn steps_without_sound(window: &[f32]) -> [bool; V3_STEPS] {
    let keep = (-std::f32::consts::TAU * 150.0 / 32_000.0).exp();
    let (mut before, mut y) = (window.first().copied().unwrap_or(0.0), 0.0);
    let mut quiet = [true; V3_STEPS];
    let len = window.len().div_ceil(V3_STEPS).max(1);
    for (q, step) in quiet.iter_mut().zip(window.chunks(len)) {
        let mut sum = 0.0;
        for &x in step {
            y = keep * (y + x - before);
            before = x;
            sum += y * y;
        }
        *q = sum <= NO_SOUND_RMS * NO_SOUND_RMS * step.len() as f32;
    }
    std::array::from_fn(|i| {
        quiet[i.saturating_sub(1)..=(i + 1).min(V3_STEPS - 1)]
            .iter()
            .all(|&q| q)
    })
}

/// BirdNET+ V3.0, built for one window.
pub struct Model {
    plan: std::sync::Arc<TypedRunnableModel>,
    head: std::sync::Arc<TypedRunnableModel>,
    layers: layers::Table,
    salient: salient::Table,
}

/// What the model gives for one window.
pub struct ModelOut {
    pub embedding: Vec<f32>,
    /// One confidence (0 to 1) per class, in label order.
    pub confidences: Vec<f32>,
    /// The highest of them, with the steps each is heard in.
    pub top: Vec<Score>,
}

/// What [`Model::run_steps`] gives.
pub struct StepsOut {
    pub embedding: Vec<f32>,
    pub steps: Vec<f32>,
    pub layers: Layers,
    /// `oversample_ipc::who`'s flat list, when it was asked for.
    pub who: Option<Vec<f32>>,
}

fn values(t: &TValue) -> TractResult<Vec<f32>> {
    let t = t.cast_to::<f32>()?;
    Ok(t.to_plain_array_view::<f32>()?.iter().copied().collect())
}

impl Model {
    pub fn load(bytes: &[u8]) -> TractResult<Model> {
        let onnx = tract_onnx::onnx()
            .with_ignore_value_info(true)
            .with_ignore_output_shapes(true);
        let mut proto = onnx.proto_model_for_read(&mut std::io::Cursor::new(bytes))?;
        patch_proto(&mut proto);
        let head_proto = split_head(&mut proto)?;
        let mut m = onnx
            .model_for_proto_model(&proto)?
            .with_input_fact(0, f32::fact([1, V3_WINDOW_SAMPLES]).into())?;
        // The parsed file is about as large as the model; free it before
        // tract optimises.
        drop(proto);
        let head = onnx
            .model_for_proto_model(&head_proto)?
            .with_input_fact(0, f32::fact([ROWS, V3_EMBEDDING_LEN]).into())?;
        drop(head_proto);
        // Every run works the grids out anyway, so giving them out takes no
        // model time.
        let mut keep = m.output_outlets()?.to_vec();
        for want in [GRID, layers::STROKE_GRID.0, layers::TEXTURE_GRID.0] {
            keep.push(
                m.find_outlet_label(want)
                    .ok_or_else(|| TractError::msg(format!("the model has no {want} tensor")))?,
            );
        }
        m.select_output_outlets(&keep)?;
        let build = |m: InferenceModel| {
            (m.into_typed()?.into_decluttered()?.into_optimized()?).into_runnable()
        };
        Ok(Model {
            plan: build(m)?,
            head: build(head)?,
            layers: layers::Table::parse(include_bytes!(
                "../../research/latent-decode/v3-layers.bin"
            ))
            .ok_or_else(|| TractError::msg("v3-layers.bin has the wrong size"))?,
            salient: salient::Table::parse(include_bytes!(
                "../../research/salience/v3-salient.bin"
            ))
            .ok_or_else(|| TractError::msg("v3-salient.bin has the wrong size"))?,
        })
    }

    pub fn run(&self, window: &[f32]) -> TractResult<ModelOut> {
        let (embedding, grids) = self.run_grids(window)?;
        let grid = values(&grids[0])?;
        let steps = steps_of(grids[0].shape(), &grid)?;
        let all = self.run_head([&embedding[..], &steps[..]].concat())?;
        let classes = all.len() / ROWS;
        let quiet = steps_without_sound(window);
        let mut top = top_confidences(&all[..classes]);
        for score in &mut top {
            let in_step = |k: usize| all[(1 + k) * classes + usize::from(score.class)];
            score.heard = heard_in(std::array::from_fn(|k| (!quiet[k]).then(|| in_step(k))));
        }
        if let Some(best) = top
            .first_mut()
            .filter(|s| s.heard != 0 && s.confidence >= BANDS_FROM)
        {
            let bands = self.run_head(bands_of(grids[0].shape(), &grid, best.heard)?)?;
            let in_band = |b: usize| bands[b * classes + usize::from(best.class)];
            best.bands = bands_in(std::array::from_fn(in_band));
        }
        Ok(ModelOut {
            embedding,
            confidences: all[..classes].to_vec(),
            top,
        })
    }

    /// The confidences of each class for `rows`, one after another: up to
    /// [`ROWS`] of [`V3_EMBEDDING_LEN`] values, as many as the plan takes.
    fn run_head(&self, mut rows: Vec<f32>) -> TractResult<Vec<f32>> {
        rows.resize(ROWS * V3_EMBEDDING_LEN, 0.0);
        let rows = Tensor::from_shape(&[ROWS, V3_EMBEDDING_LEN], &rows)?;
        values(&self.head.run(tvec!(rows.into()))?[0])
    }

    /// The window's embedding, the reading of each 1/3 s of it (the
    /// [`V3_STEPS`] steps one after another, [`V3_EMBEDDING_LEN`] values
    /// each), and what the earlier layers have of it. `who`: also the classes it hears,
    /// which takes two runs of the last layer.
    pub fn run_steps(&self, window: &[f32], who: bool) -> TractResult<StepsOut> {
        let (embedding, grids) = self.run_grids(window)?;
        let grid = values(&grids[0])?;
        let steps = steps_of(grids[0].shape(), &grid)?;
        let textures = values(&grids[2])?;
        let layers = (self.layers)
            .read(&values(&grids[1])?, &textures)
            .ok_or_else(|| {
                let shapes = (grids[1].shape(), grids[2].shape());
                TractError::msg(format!("the earlier layers have the shapes {shapes:?}"))
            })?;
        let who = if who {
            let quiet = steps_without_sound(window);
            let all = self.run_head([&embedding[..], &steps[..]].concat())?;
            let classes = all.len() / ROWS;
            let bands = self.run_head(bands_of(grids[0].shape(), &grid, !0)?)?;
            let mut top: Vec<usize> = (0..classes).filter(|&c| all[c] >= who::LEAST).collect();
            top.sort_unstable_by(|&a, &b| all[b].total_cmp(&all[a]));
            top.truncate(who::TOP);
            let score = |v: &[f32], row: usize, c: usize| before_sigmoid(v[row * classes + c]);
            let heard: Vec<Heard> = (top.into_iter())
                .map(|c| Heard {
                    class: c,
                    confidence: all[c],
                    steps: std::array::from_fn(|k| (!quiet[k]).then(|| score(&all, 1 + k, c))),
                    bands: std::array::from_fn(|b| score(&bands, b, c)),
                })
                .collect();
            let tones = self.layers.read_tones(&textures).unwrap_or_default();
            let salient = self.salient.read(&self.layers, &textures);
            Some(who::flat(&heard, &tones, &salient.unwrap_or_default()))
        } else {
            None
        };
        Ok(StepsOut {
            embedding,
            steps,
            layers,
            who,
        })
    }

    fn run_grids(&self, window: &[f32]) -> TractResult<(Vec<f32>, TVec<TValue>)> {
        let input = Tensor::from_shape(&[1, V3_WINDOW_SAMPLES], window)?;
        let mut out = self.plan.run(tvec!(input.into()))?;
        let embedding = values(&out.remove(0))?;
        if embedding.len() != V3_EMBEDDING_LEN {
            return Err(TractError::msg(format!(
                "embedding has {} values; expected {V3_EMBEDDING_LEN}",
                embedding.len()
            )));
        }
        Ok((embedding, out))
    }
}

/// Cells of the grid averaged the way the model averages all of them.
fn mean_of(cells: impl Iterator<Item = f32> + Clone) -> f32 {
    let top = cells.clone().fold(GRID_MIN, f32::max);
    let (sum, n) = cells
        .map(|x| (x / top).clamp(GRID_MIN, 1.0).powf(GRID_POWER))
        .fold((0.0, 0), |(sum, n), x| (sum + x, n + 1));
    top * (sum / n.max(1) as f32).powf(1.0 / GRID_POWER)
}

/// The number of frequency bands in a grid of `shape`: 1 x values x bands x
/// steps.
fn bands_in_grid(shape: &[usize]) -> TractResult<usize> {
    match shape {
        &[1, V3_EMBEDDING_LEN, bands, V3_STEPS] => Ok(bands),
        _ => Err(TractError::msg(format!("{GRID} has the shape {shape:?}"))),
    }
}

/// The grid averaged over its frequency bands: per step, all its values.
fn steps_of(shape: &[usize], grid: &[f32]) -> TractResult<Vec<f32>> {
    let bands = bands_in_grid(shape)?;
    let mut steps = vec![0.0; V3_STEPS * V3_EMBEDDING_LEN];
    for (v, value) in grid.chunks_exact(bands * V3_STEPS).enumerate() {
        for step in 0..V3_STEPS {
            let column = (0..bands).map(|b| value[b * V3_STEPS + step]);
            steps[step * V3_EMBEDDING_LEN + v] = mean_of(column);
        }
    }
    Ok(steps)
}

/// The grid averaged over the steps in `heard` (as [`Score::heard`]): per
/// band, all its values.
fn bands_of(shape: &[usize], grid: &[f32], heard: u16) -> TractResult<Vec<f32>> {
    if bands_in_grid(shape)? != BANDS {
        return Err(TractError::msg(format!("{GRID} has the shape {shape:?}")));
    }
    let mut bands = vec![0.0; BANDS * V3_EMBEDDING_LEN];
    for (v, value) in grid.chunks_exact(BANDS * V3_STEPS).enumerate() {
        for (b, row) in value.chunks_exact(V3_STEPS).enumerate() {
            let cells = (row.iter().enumerate()).filter(|(k, _)| heard >> k & 1 == 1);
            bands[b * V3_EMBEDDING_LEN + v] = mean_of(cells.map(|(_, &x)| x));
        }
    }
    Ok(bands)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_zeros_are_digital_silence() {
        assert!(is_digital_silence(&[0.0; 16]));
        assert!(is_digital_silence(&[0.0, -0.0, 0.0]));
        assert!(!is_digital_silence(&[0.0, 1e-9, 0.0]));
        let mut w = vec![0.0; V3_WINDOW_SAMPLES];
        assert!(is_digital_silence(&w));
        w[V3_WINDOW_SAMPLES - 1] = -3e-5;
        assert!(!is_digital_silence(&w));
    }

    #[test]
    fn rounding_noise_and_a_constant_offset_are_no_sound() {
        let noise = |i: usize| ((i * 7919 % 101) as f32 / 101.0 - 0.5) * 2e-6;
        let mut w: Vec<f32> = (0..V3_WINDOW_SAMPLES).map(|i| 0.25 + noise(i)).collect();
        assert_eq!(steps_without_sound(&w), [true; V3_STEPS]);
        // A tone at -60 dBFS in the fifth step.
        let step = V3_WINDOW_SAMPLES.div_ceil(V3_STEPS);
        for (i, x) in w.iter_mut().enumerate().skip(4 * step).take(step) {
            *x += 1.4e-3 * (std::f32::consts::TAU * 2000.0 * i as f32 / 32_000.0).sin();
        }
        let heard: Vec<usize> = (0..V3_STEPS)
            .filter(|&i| !steps_without_sound(&w)[i])
            .collect();
        assert_eq!(heard, [3, 4, 5]);
    }

    #[test]
    fn steps_average_the_bands_of_each_step() {
        // Value 0 is 1 in band 0 of step 0; value 1 is 2 in every band of the
        // last step.
        let bands = 2;
        let mut grid = vec![0.0; V3_EMBEDDING_LEN * bands * V3_STEPS];
        grid[0] = 1.0;
        for b in 0..bands {
            grid[bands * V3_STEPS + b * V3_STEPS + V3_STEPS - 1] = 2.0;
        }
        let shape = [1, V3_EMBEDDING_LEN, bands, V3_STEPS];
        let steps = steps_of(&shape, &grid).unwrap();
        assert_eq!(steps.len(), V3_STEPS * V3_EMBEDDING_LEN);
        assert!((steps[0] - 0.5f32.powf(1.0 / GRID_POWER)).abs() < 1e-5);
        assert!((steps[(V3_STEPS - 1) * V3_EMBEDDING_LEN + 1] - 2.0).abs() < 1e-5);
        assert!(steps[1] <= GRID_MIN * 1.01);
        assert!(steps_of(&[1, 3, bands, V3_STEPS], &grid).is_err());
    }

    #[test]
    fn bands_average_the_steps_that_heard_it() {
        // Value 0 is 1 in band 2 of steps 3 and 5, and 9 in step 4.
        let mut grid = vec![0.0; V3_EMBEDDING_LEN * BANDS * V3_STEPS];
        for (step, x) in [(3, 1.0), (4, 9.0), (5, 1.0)] {
            grid[2 * V3_STEPS + step] = x;
        }
        let shape = [1, V3_EMBEDDING_LEN, BANDS, V3_STEPS];
        let bands = bands_of(&shape, &grid, 0b10_1000).unwrap();
        assert_eq!(bands.len(), BANDS * V3_EMBEDDING_LEN);
        assert!((bands[2 * V3_EMBEDDING_LEN] - 1.0).abs() < 1e-5);
        assert!(bands[3 * V3_EMBEDDING_LEN] <= GRID_MIN * 1.01);
        assert!(bands_of(&[1, V3_EMBEDDING_LEN, 2, V3_STEPS], &grid, 1).is_err());
    }

    #[test]
    fn a_class_is_heard_in_the_bands_near_its_best_one() {
        let at = |scores: [f32; BANDS]| scores.map(|z| 1.0 / (1.0 + (-z).exp()));
        // A frog, as measured, and a class that no band says anything about.
        let frog = at([-6.6, -6.6, -6.6, -6.6, -6.6, 2.8, -0.7]);
        assert_eq!(bands_in(frog), 0b110_0000);
        assert_eq!(bands_in(at([-5.0; BANDS])), 0b111_1111);
    }

    #[test]
    fn a_class_is_heard_near_its_best_step_and_seldom_at_the_ends() {
        let at = |scores: [f32; V3_STEPS]| scores.map(|z| Some(1.0 / (1.0 + (-z).exp())));
        assert_eq!(
            heard_in(at([1.5, -4., -4., 1., 2., 0.1, -0.1, -4., -4.])),
            0b0000_111000
        );
        assert_eq!(
            heard_in(at([-4., -4., -4., -4., -4., -4., -4., 1., 1.5])),
            0b110000000
        );
        // As sure as can be in every step.
        assert_eq!(heard_in([Some(1.0); V3_STEPS]), 0b111111111);
        let mut quiet = at([-9.; V3_STEPS]);
        quiet[4] = None;
        assert_eq!(heard_in(quiet), 0b111101111);
        assert_eq!(heard_in([None; V3_STEPS]), 0);
    }

    /// How long the parts of a window take, with `BIRDNET_V3_MODEL` set:
    /// `cargo test -p birdnet-worker --release --lib v3_timing -- --ignored --nocapture`.
    #[test]
    #[ignore = "measurement"]
    fn v3_timing() {
        let Some(path) = std::env::var_os("BIRDNET_V3_MODEL") else {
            eprintln!("BIRDNET_V3_MODEL not set; skipped");
            return;
        };
        let model = Model::load(&std::fs::read(path).unwrap()).unwrap();
        let window: Vec<f32> = (0..V3_WINDOW_SAMPLES)
            .map(|i| ((i * i) as f32 * 1e-4).sin() * 0.05)
            .collect();
        let mut took = [const { Vec::new() }; 4];
        for _ in 0..15 {
            let t = std::time::Instant::now();
            let (embedding, grids) = model.run_grids(&window).unwrap();
            took[0].push(t.elapsed());
            let t = std::time::Instant::now();
            let grid = values(&grids[0]).unwrap();
            let steps = steps_of(grids[0].shape(), &grid).unwrap();
            model.run_head([embedding, steps].concat()).unwrap();
            took[1].push(t.elapsed());
            let t = std::time::Instant::now();
            let bands = bands_of(grids[0].shape(), &grid, 0b1_1000).unwrap();
            took[2].push(t.elapsed());
            let t = std::time::Instant::now();
            model.run_head(bands).unwrap();
            took[3].push(t.elapsed());
        }
        let names = [
            "the model without its last layer",
            "the steps and the last layer on them",
            "the bands' averages",
            "the last layer on the bands",
        ];
        for (name, mut t) in names.into_iter().zip(took) {
            t.sort();
            println!("{name}: median {:.1?}, least {:.1?}", t[t.len() / 2], t[0]);
        }
    }

    #[test]
    fn patch_makes_float16_weights_casts_and_zeros_float32() {
        use tract_onnx::pb::{AttributeProto, GraphProto, ModelProto, NodeProto, TensorProto};
        let half = |v: f32| f16::from_f32(v).to_bits().to_le_bytes();
        let mut raw = half(1.5).to_vec();
        raw.extend(half(-2.0));
        let mut proto = ModelProto {
            graph: Some(GraphProto {
                initializer: vec![
                    TensorProto {
                        data_type: ONNX_FLOAT16,
                        raw_data: raw,
                        ..Default::default()
                    },
                    TensorProto {
                        data_type: ONNX_FLOAT16,
                        int32_data: vec![half(0.25)[0] as i32 | (half(0.25)[1] as i32) << 8],
                        ..Default::default()
                    },
                ],
                node: vec![
                    NodeProto {
                        op_type: "Cast".into(),
                        attribute: vec![AttributeProto {
                            name: "to".into(),
                            i: ONNX_FLOAT16 as i64,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    NodeProto {
                        op_type: "ConstantOfShape".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }),
            ..Default::default()
        };
        let p = patch_proto(&mut proto);
        assert_eq!(
            p,
            Patched {
                weights_to_f32: 2,
                casts_to_f32: 1,
                zeros_typed: 1
            }
        );
        let g = proto.graph.unwrap();
        let f32s = |t: &TensorProto| -> Vec<f32> {
            t.raw_data
                .chunks_exact(4)
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect()
        };
        assert_eq!(g.initializer[0].data_type, ONNX_FLOAT);
        assert_eq!(f32s(&g.initializer[0]), vec![1.5, -2.0]);
        assert_eq!(f32s(&g.initializer[1]), vec![0.25]);
        assert!(g.initializer[1].int32_data.is_empty());
        assert_eq!(g.node[0].attribute[0].i, ONNX_FLOAT as i64);
        let zero = g.node[1].attribute[0].t.as_ref().unwrap();
        assert_eq!(zero.data_type, ONNX_FLOAT);
        assert_eq!(f32s(zero), vec![0.0]);
    }
}
