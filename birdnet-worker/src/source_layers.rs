//! The source layers network (beta) in tract: 49,152 samples in, three
//! pictures of 1,024 rows by 384 columns out (tonal lines, transients and
//! echo, as brightness 0 to 255). The network builds its own spectrogram
//! features, so the worker only passes the samples through.
//!
//! The model file comes from the synth-scenes experiment
//! (`batchi-extras/synth-scenes/app/export.py`, whose docstring describes the
//! inputs and outputs). It is not shipped; the app loads it only in local
//! development.

use oversample_ipc::classifier::{
    SOURCE_LAYERS_COLUMNS, SOURCE_LAYERS_COUNT, SOURCE_LAYERS_INPUT, SOURCE_LAYERS_ROWS,
};
use tract_onnx::prelude::*;

pub struct SourceLayers {
    plan: Arc<TypedRunnableModel>,
}

impl SourceLayers {
    /// Builds the plan. The bytes are not kept.
    pub fn load(bytes: &[u8]) -> TractResult<SourceLayers> {
        let plan = tract_onnx::onnx()
            .model_for_read(&mut std::io::Cursor::new(bytes))?
            .with_input_fact(0, f32::fact([1, SOURCE_LAYERS_INPUT]).into())?
            .into_optimized()?
            .into_runnable()?;
        Ok(SourceLayers { plan })
    }

    /// The `layers` output for `samples`, picture by picture, row by row.
    pub fn run(&self, samples: &[f32]) -> Result<Vec<u8>, String> {
        if samples.len() != SOURCE_LAYERS_INPUT {
            return Err(format!(
                "expected {SOURCE_LAYERS_INPUT} samples, got {}",
                samples.len()
            ));
        }
        let input =
            Tensor::from_shape(&[1, SOURCE_LAYERS_INPUT], samples).map_err(|e| format!("{e:#}"))?;
        let out = self
            .plan
            .run(tvec!(input.into()))
            .map_err(|e| format!("{e:#}"))?;
        let layers = out[0]
            .to_plain_array_view::<u8>()
            .map_err(|e| format!("{e:#}"))?;
        let want = SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * SOURCE_LAYERS_COLUMNS;
        if layers.len() != want {
            return Err(format!(
                "the model gave {} values, not {want}",
                layers.len()
            ));
        }
        Ok(layers.iter().copied().collect())
    }
}
