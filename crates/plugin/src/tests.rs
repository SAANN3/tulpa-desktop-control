use super::capture::{accept_capture_size, present_image, shrink_png};
use super::*;

fn test_plugin() -> Computer {
    Computer {
        lifecycle: Default::default(),
        permissions: Permissions::default(),
        limits: Mutex::new(Limits::from_settings(&Value::Null)),
    }
}

#[test]
fn published_arguments_match_the_host() {
    let plugin = test_plugin();
    let expected = [
        ("computer.windows", Vec::<&str>::new()),
        ("computer.inspect", vec!["window"]),
        ("computer.screenshot", vec!["monitor", "frame_id", "window", "x", "y", "width", "height", "ocr", "marks", "tiles", "grid", "show_cursor"]),
        ("computer.focus", vec!["window"]),
        ("computer.click", vec!["ref", "frame_id", "mark", "x", "y", "button", "screenshot"]),
        ("computer.keyboard", vec!["text", "ref", "value", "chord", "key", "hold_ms"]),
        ("computer.drag", vec!["frame_id", "x", "y", "to_x", "to_y", "mark", "to_mark", "button", "screenshot"]),
        ("computer.mouse", vec!["frame_id", "x", "y", "dx", "dy", "scroll_x", "scroll_y", "button", "down"]),
    ];
    for tool in plugin.tools() {
        let value = json!(tool);
        let name = value["name"].as_str().unwrap();
        let params = value["parameters"].as_array().unwrap();
        if name == "computer.actions" {
            let steps = params.iter().find(|param| param["name"] == "steps").unwrap();
            let props = steps["items"]["properties"].as_array().unwrap();
            let prop_names = props.iter().map(|param| param["name"].as_str().unwrap()).collect::<Vec<_>>();
            assert!(prop_names.contains(&"op") && prop_names.contains(&"pause_ms"));
            continue;
        }
        let names = params.iter().map(|param| param["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let wanted = expected.iter().find(|(tool_name, _)| *tool_name == name).unwrap().1.clone();
        assert_eq!(names, wanted, "{name}");
    }
}

#[test]
fn a_failed_image_never_leaves_pixels_in_a_partial_result() {
    for png in ["invalid!", "YnJva2VuIFBORw=="] {
        let mut result = json!({"completed":1, "frame":{"frame_id":"f", "png_base64":png}});
        assert!(present_image(&mut result, 1280, 70).is_err());
        assert_eq!(result, json!({"completed":1, "frame":{"frame_id":"f"}}));
    }
}

#[test]
fn every_tool_uses_tulpa_confirmation() {
    let plugin = test_plugin();
    let tools = plugin.tools();
    assert_eq!(tools.len(), 9);
    assert!(tools.iter().all(|tool| json!(tool)["confirm"] == true));
}

#[test]
fn a_wide_capture_shrinks_and_stays_an_image() {
    let image = image::RgbImage::from_pixel(2000, 1000, image::Rgb([10, 20, 30]));
    let mut png = Vec::new();
    image::DynamicImage::ImageRgb8(image).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let jpeg = shrink_png(&png, 1280, 70, &Value::Null).unwrap();
    assert!(jpeg.len() < png.len());
    assert_eq!(&jpeg[..2], &[0xff, 0xd8]);
    let mut huge = png.clone();
    huge[16..20].copy_from_slice(&20000u32.to_be_bytes());
    assert!(shrink_png(&huge, 1280, 70, &Value::Null).is_err());
}

#[test]
fn limits_keep_the_lower_bounds_and_dont_cap_the_edge() {
    let limits = Limits::from_settings(&json!({"max_edge": 4096, "quality": 90}));
    assert_eq!(limits.max_edge, 4096);
    assert_eq!(limits.quality, 90);
    let tiny = Limits::from_settings(&json!({"max_edge": 1, "quality": 5}));
    assert_eq!(tiny.max_edge, 64);
    assert_eq!(tiny.quality, 10);
    let defaults = Limits::from_settings(&Value::Null);
    assert_eq!((defaults.max_edge, defaults.quality), (1280, 70));
}

#[test]
fn a_batch_picture_is_attached_at_the_root_only() {
    let png = tiny_png();
    let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &png);
    let mut result = json!({
        "completed": 1,
        "delivery": "sent",
        "frame": {"frame_id": "f", "width": 1, "height": 1, "png_base64": encoded},
    });
    assert!(present_image(&mut result, 1280, 70).unwrap());
    let images = result["attached_images"].as_array().unwrap();
    assert_eq!(images.len(), 1);
    assert!(images[0].as_str().unwrap().starts_with("/9j/") || !images[0].as_str().unwrap().is_empty());
    assert!(result["frame"].get("png_base64").is_none());
    assert!(result["frame"].get("attached_images").is_none());
    assert_eq!(result["frame"]["frame_id"], "f");
    let picture = images[0].as_str().unwrap().to_string();
    let mut stored = result.clone();
    let taken = stored.as_object_mut().unwrap().remove("attached_images").unwrap();
    assert!(!stored.to_string().contains(&picture));
    assert_eq!(taken[0], picture);
    let jpeg = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &picture).unwrap();
    assert_eq!(&jpeg[..2], &[0xff, 0xd8]);
}

#[test]
fn a_four_k_header_is_accepted_and_one_pixel_more_is_not() {
    assert!(accept_capture_size(3840, 2160).is_ok());
    assert!(accept_capture_size(3840, 2161).is_err());
    let mut header = tiny_png();
    header[16..20].copy_from_slice(&3840u32.to_be_bytes());
    header[20..24].copy_from_slice(&2160u32.to_be_bytes());
    assert!(shrink_png(&header, 1280, 70, &Value::Null).is_err());
}

fn tiny_png() -> Vec<u8> {
    let image = image::RgbImage::from_pixel(1, 1, image::Rgb([12, 34, 56]));
    let mut png = Vec::new();
    image::DynamicImage::ImageRgb8(image).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    png
}
#[test]
fn visual_guides_are_independent_and_clip_at_edges() {
    use image::{Rgb, RgbImage};
    let blank = RgbImage::from_pixel(360, 240, Rgb([255,255,255]));
    let mut image = blank.clone();
    let mut frame = json!({"cursor":{"x":0,"y":0}});
    overlay::draw(&mut image, &frame);
    assert_eq!(image, blank);
    frame["show_cursor"] = json!(true);
    overlay::draw(&mut image, &frame);
    assert_ne!(image, blank);
    frame["grid"] = json!(true);
    frame["last_click"] = json!({"x":1000,"y":1000});
    for (w,h) in [(1,1),(160,80),(320,160),(360,240)] {
        let mut img = RgbImage::new(w,h);
        overlay::draw(&mut img, &frame);
        if w > 1 { assert_ne!(img.get_pixel(w-13,h-1), &Rgb([0,0,0])); }
    }
}

#[test]
fn numbered_targets_fit_at_the_edges_of_small_crops() {
    let mut img = image::RgbImage::new(72, 64);
    let frame = json!({"marks":[
        {"id":1,"bounds":{"left":0,"top":0,"right":100,"bottom":100}},
        {"id":60,"bounds":{"left":990,"top":990,"right":1000,"bottom":1000}}
    ]});
    overlay::draw(&mut img, &frame);
    assert_eq!(img.get_pixel(71, 63).0, [255, 215, 54]);
}
