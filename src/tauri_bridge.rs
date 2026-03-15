use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

/// Get the Tauri internals object, if running in Tauri.
pub fn get_tauri_internals() -> Option<JsValue> {
    let window = web_sys::window()?;
    let tauri = js_sys::Reflect::get(&window, &JsValue::from_str("__TAURI_INTERNALS__")).ok()?;
    if tauri.is_undefined() {
        None
    } else {
        Some(tauri)
    }
}

/// Invoke a Tauri command and return the result as a JsValue.
pub async fn tauri_invoke(cmd: &str, args: &JsValue) -> Result<JsValue, String> {
    let tauri = get_tauri_internals().ok_or("Not running in Tauri")?;
    let invoke = js_sys::Reflect::get(&tauri, &JsValue::from_str("invoke"))
        .map_err(|_| "No invoke function")?;
    let invoke_fn = js_sys::Function::from(invoke);

    let promise_val = invoke_fn
        .call2(&tauri, &JsValue::from_str(cmd), args)
        .map_err(|e| format!("Invoke call failed: {:?}", e))?;

    let promise: js_sys::Promise = promise_val
        .dyn_into()
        .map_err(|_| "Result is not a Promise")?;

    JsFuture::from(promise)
        .await
        .map_err(|e| format!("Command '{}' failed: {:?}", cmd, e))
}

/// Invoke a Tauri command with no arguments.
pub async fn tauri_invoke_no_args(cmd: &str) -> Result<JsValue, String> {
    tauri_invoke(cmd, &js_sys::Object::new().into()).await
}

/// Read a byte range from a native file via Tauri IPC.
///
/// Returns the raw bytes for the range `[offset, offset + length)`.
pub async fn read_file_range(path: &str, offset: u64, length: u64) -> Result<Vec<u8>, String> {
    let args = js_sys::Object::new();
    js_sys::Reflect::set(&args, &JsValue::from_str("path"), &JsValue::from_str(path))
        .map_err(|e| format!("set path: {:?}", e))?;
    js_sys::Reflect::set(&args, &JsValue::from_str("offset"), &JsValue::from_f64(offset as f64))
        .map_err(|e| format!("set offset: {:?}", e))?;
    js_sys::Reflect::set(&args, &JsValue::from_str("length"), &JsValue::from_f64(length as f64))
        .map_err(|e| format!("set length: {:?}", e))?;

    let result = tauri_invoke("read_file_range", &args.into()).await?;

    // Tauri IPC returns binary data as ArrayBuffer
    let array_buffer = result
        .dyn_into::<js_sys::ArrayBuffer>()
        .map_err(|_| "Expected ArrayBuffer from read_file_range".to_string())?;
    let uint8 = js_sys::Uint8Array::new(&array_buffer);
    Ok(uint8.to_vec())
}

pub async fn read_native_file_bytes(path: &str) -> Result<Vec<u8>, String> {
    let args = js_sys::Object::new();
    js_sys::Reflect::set(&args, &JsValue::from_str("path"), &JsValue::from_str(path))
        .map_err(|e| format!("set path: {:?}", e))?;

    let result = tauri_invoke("read_file_bytes", &args.into()).await?;
    let array_buffer = result
        .dyn_into::<js_sys::ArrayBuffer>()
        .map_err(|_| "Expected ArrayBuffer from read_file_bytes".to_string())?;
    Ok(js_sys::Uint8Array::new(&array_buffer).to_vec())
}

pub async fn read_sidecar(path: &str) -> Result<Option<String>, String> {
    let args = js_sys::Object::new();
    js_sys::Reflect::set(&args, &JsValue::from_str("path"), &JsValue::from_str(path))
        .map_err(|e| format!("set path: {:?}", e))?;
    let result = tauri_invoke("read_sidecar", &args.into()).await?;
    if result.is_null() || result.is_undefined() {
        return Ok(None);
    }
    Ok(result.as_string())
}

pub async fn read_central_annotations(file_key: &str) -> Result<Option<String>, String> {
    let args = js_sys::Object::new();
    js_sys::Reflect::set(&args, &JsValue::from_str("fileKey"), &JsValue::from_str(file_key))
        .map_err(|e| format!("set fileKey: {:?}", e))?;
    let result = tauri_invoke("read_central_annotations", &args.into()).await?;
    if result.is_null() || result.is_undefined() {
        return Ok(None);
    }
    Ok(result.as_string())
}

pub async fn write_sidecar(path: &str, yaml: &str) -> Result<(), String> {
    let args = js_sys::Object::new();
    js_sys::Reflect::set(&args, &JsValue::from_str("path"), &JsValue::from_str(path))
        .map_err(|e| format!("set path: {:?}", e))?;
    js_sys::Reflect::set(&args, &JsValue::from_str("yaml"), &JsValue::from_str(yaml))
        .map_err(|e| format!("set yaml: {:?}", e))?;
    tauri_invoke("write_sidecar", &args.into()).await.map(|_| ())
}

pub async fn write_central_annotations(file_key: &str, yaml: &str) -> Result<(), String> {
    let args = js_sys::Object::new();
    js_sys::Reflect::set(&args, &JsValue::from_str("fileKey"), &JsValue::from_str(file_key))
        .map_err(|e| format!("set fileKey: {:?}", e))?;
    js_sys::Reflect::set(&args, &JsValue::from_str("yaml"), &JsValue::from_str(yaml))
        .map_err(|e| format!("set yaml: {:?}", e))?;
    tauri_invoke("write_central_annotations", &args.into()).await.map(|_| ())
}

pub async fn delete_sidecar(path: &str) -> Result<(), String> {
    let args = js_sys::Object::new();
    js_sys::Reflect::set(&args, &JsValue::from_str("path"), &JsValue::from_str(path))
        .map_err(|e| format!("set path: {:?}", e))?;
    tauri_invoke("delete_sidecar", &args.into()).await.map(|_| ())
}

pub async fn delete_central_annotations(file_key: &str) -> Result<(), String> {
    let args = js_sys::Object::new();
    js_sys::Reflect::set(&args, &JsValue::from_str("fileKey"), &JsValue::from_str(file_key))
        .map_err(|e| format!("set fileKey: {:?}", e))?;
    tauri_invoke("delete_central_annotations", &args.into()).await.map(|_| ())
}

pub async fn write_central_project(project_key: &str, yaml: &str) -> Result<(), String> {
    let args = js_sys::Object::new();
    js_sys::Reflect::set(&args, &JsValue::from_str("projectKey"), &JsValue::from_str(project_key))
        .map_err(|e| format!("set projectKey: {:?}", e))?;
    js_sys::Reflect::set(&args, &JsValue::from_str("yaml"), &JsValue::from_str(yaml))
        .map_err(|e| format!("set yaml: {:?}", e))?;
    tauri_invoke("write_central_project", &args.into()).await.map(|_| ())
}

pub async fn find_projects_for_file(filename: &str, source_path: Option<&str>) -> Result<Vec<String>, String> {
    let args = js_sys::Object::new();
    js_sys::Reflect::set(&args, &JsValue::from_str("filename"), &JsValue::from_str(filename))
        .map_err(|e| format!("set filename: {:?}", e))?;
    match source_path {
        Some(path) => {
            js_sys::Reflect::set(&args, &JsValue::from_str("sourcePath"), &JsValue::from_str(path))
                .map_err(|e| format!("set sourcePath: {:?}", e))?;
        }
        None => {
            js_sys::Reflect::set(&args, &JsValue::from_str("sourcePath"), &JsValue::NULL)
                .map_err(|e| format!("set sourcePath null: {:?}", e))?;
        }
    }

    let result = tauri_invoke("find_projects_for_file", &args.into()).await?;
    let arr = js_sys::Array::from(&result);
    Ok(arr.iter().filter_map(|v| v.as_string()).collect())
}

pub async fn read_central_project(project_key: &str) -> Result<Option<String>, String> {
    let args = js_sys::Object::new();
    js_sys::Reflect::set(&args, &JsValue::from_str("projectKey"), &JsValue::from_str(project_key))
        .map_err(|e| format!("set projectKey: {:?}", e))?;
    let result = tauri_invoke("read_central_project", &args.into()).await?;
    if result.is_null() || result.is_undefined() {
        return Ok(None);
    }
    Ok(result.as_string())
}
