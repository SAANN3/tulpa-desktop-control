use serde_json::{json, Value};
use tulpa_plugin::Failure;

/// Largest capture decoded before it is shrunk. 3840×2160 is a normal 4K frame; anything larger is refused here.
const MAX_CAPTURE_PIXELS: u64 = 3840 * 2160;

/// Shrink a capture so the JSON line stays under Tulpa's 16 MiB RPC limit.
/// Coordinates stay 0..1000 of the original frame, so the resize does not move a click.
pub(super) fn shrink_png(png: &[u8], max_edge: u32, quality: u8, frame: &Value) -> Result<Vec<u8>, String> {
    let (width, height) = png_dimensions(png)?;
    accept_capture_size(width, height)?;
    let image = image::load_from_memory(png).map_err(|e| e.to_string())?;
    let (w, h) = (image.width(), image.height());
    let long = w.max(h).max(1);
    let image = if long > max_edge {
        let scale = max_edge as f32 / long as f32;
        image.resize((w as f32 * scale) as u32, (h as f32 * scale) as u32, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let mut image = image.into_rgb8();
    if frame["marks"].is_array() || frame["grid"] == true || frame["show_cursor"] == true || frame["last_click"].is_object() {
        super::overlay::draw(&mut image, frame);
    }
    let mut bytes = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality);
    encoder.encode_image(&image).map_err(|e| e.to_string())?;
    Ok(bytes)
}

pub(super) fn accept_capture_size(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 || width > 8000 || height > 8000 || width as u64 * height as u64 > MAX_CAPTURE_PIXELS {
        return Err("the capture is too large".into());
    }
    Ok(())
}

/// Puts at most one JPEG on the root `attached_images` key. Frame metadata stays, without pixels.
pub(super) fn present_image(result: &mut Value, edge: u32, quality: u8) -> Result<bool, Failure> {
    // A partial batch may still be returned on a decode error. Take pixel data out
    // before any fallible work so the error path cannot put base64 into chat text.
    let direct = result.get_mut("png_base64").map(Value::take);
    let nested = result.get_mut("frame").and_then(|frame| frame.get_mut("png_base64")).map(Value::take);
    strip_pixels(result);
    let png = match (direct, nested) {
        (None, None) => return Ok(false),
        (Some(Value::String(png)), None) | (None, Some(Value::String(png))) => png,
        _ => return Err(Failure::bad_args("expected one base64 picture")),
    };
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &png).map_err(|e| Failure::from(e.to_string()))?;
    let frame = result.get("frame").unwrap_or(result);
    let shrunk = shrink_png(&bytes, edge, quality, frame).map_err(Failure::from)?;
    if shrunk.len() > 8 * 1024 * 1024 {
        return Err(Failure::bad_args("the capture is too large"));
    }
    if let Some(object) = result.as_object_mut() {
        object.insert("attached_images".into(), json!([base64::Engine::encode(&base64::engine::general_purpose::STANDARD, shrunk)]));
    }
    Ok(true)
}

pub(super) fn strip_pixels(result: &mut Value) {
    let Some(object) = result.as_object_mut() else { return };
    object.remove("png_base64");
    object.remove("attached_images");
    if let Some(frame) = object.get_mut("frame").and_then(Value::as_object_mut) {
        frame.remove("png_base64");
        frame.remove("attached_images");
    }
    if let Some(steps) = object.get_mut("steps").and_then(Value::as_array_mut) {
        for step in steps {
            if let Some(inner) = step.get_mut("result").and_then(Value::as_object_mut) {
                inner.remove("png_base64");
                inner.remove("attached_images");
            }
        }
    }
}

fn png_dimensions(png: &[u8]) -> Result<(u32, u32), String> {
    if png.len() < 24 || &png[..8] != b"\x89PNG\r\n\x1a\n" {
        return Err("the capture is not a PNG".into());
    }
    let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(png[20..24].try_into().unwrap());
    Ok((width, height))
}
