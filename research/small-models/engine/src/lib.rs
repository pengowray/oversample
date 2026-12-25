//! The models in tract, for native code and for wasm32 (the app's browser target).
use tract_onnx::prelude::*;

pub struct Net {
    plan: std::sync::Arc<TypedRunnableModel>,
    shape: Vec<usize>,
}

impl Net {
    /// `outputs`: the tensors wanted; none for the model's own.
    pub fn load(bytes: &[u8], shape: &[usize], outputs: &[&str]) -> TractResult<Net> {
        let mut m = tract_onnx::onnx()
            .model_for_read(&mut std::io::Cursor::new(bytes))?
            .with_input_fact(0, f32::fact(shape).into())?;
        if !outputs.is_empty() {
            m = m.with_outputs_by_name(outputs.iter().copied())?;
        }
        Ok(Net { plan: m.into_optimized()?.into_runnable()?, shape: shape.to_vec() })
    }

    /// All outputs, one after the other.
    pub fn run(&self, x: &[f32]) -> TractResult<Vec<f32>> {
        let r = self.plan.run(tvec!(Tensor::from_shape(&self.shape, x)?.into()))?;
        let mut out = vec![];
        for o in r.iter() {
            out.extend(o.to_plain_array_view::<f32>()?.iter().copied());
        }
        Ok(out)
    }
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod wasm {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    pub struct Model(super::Net);

    #[wasm_bindgen]
    impl Model {
        #[wasm_bindgen(constructor)]
        pub fn new(bytes: &[u8], shape: Vec<usize>, outputs: Vec<String>) -> Result<Model, JsError> {
            let names: Vec<&str> = outputs.iter().map(String::as_str).collect();
            super::Net::load(bytes, &shape, &names).map(Model).map_err(|e| JsError::new(&format!("{e:?}")))
        }

        pub fn run(&self, x: &[f32]) -> Result<Vec<f32>, JsError> {
            self.0.run(x).map_err(|e| JsError::new(&format!("{e:?}")))
        }
    }
}
