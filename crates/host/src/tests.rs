use crate::access::encode_ref;
use super::*;
use crate::access::decode_ref;
use serde_json::json;
use std::path::PathBuf;

async fn with_fake<T>(f: impl FnOnce(PathBuf) -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send>>) -> T {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("tulpa-dc-{}-{nanos}", std::process::id()));
    let client_path = dir.join("client").join("host.sock");
    let _ = std::fs::create_dir_all(client_path.parent().unwrap());
    let client_2 = client_path.clone();
    tokio::spawn(async move {
        let _ = serve(&client_2, Box::new(Fake::new())).await;
    });
    tokio::time::sleep(Duration::from_millis(80)).await;
    let result = f(client_path).await;
    let _ = std::fs::remove_dir_all(dir);
    result
}

fn req(id: &str, op: &str, args: Value) -> Value {
    json!({"v": 1, "id": id, "op": op, "user_id": 1, "chat_id": 4, "args": args})
}

fn desktop() -> (Desktop, Fake) {
    let fake = Fake::new();
    let desktop = Desktop::new(Box::new(fake.clone()));
    (desktop, fake)
}

#[test]
fn refs_are_scoped_to_the_current_inspection_and_session() {
    let (desktop, fake) = desktop();
    let inspect = |id| desktop.client(&req(id, "inspect", json!({"window": "0xfixture"}))).unwrap()["nodes"][0]["ref"].clone();
    let field = inspect("i");
    let typed = |id, token: &Value| desktop.client(&req(id, "keyboard", json!({"ref": token, "value": "ok"})));
    assert!(typed("ok", &field).is_ok());
    let before = fake.log();
    for (i, args) in [
        json!({"ref": field, "text": "never"}),
        json!({"text": "never", "value": "never"}),
        json!({"ref": field, "value": "x".repeat(501)}),
        json!({"ref": field, "value": "never", "chord": "ctrl+a"}),
    ].iter().enumerate() {
        assert!(desktop.client(&req(&format!("bad{i}"), "keyboard", args.clone())).is_err());
    }
    let mut forged = decode_ref(field.as_str().unwrap()).unwrap();
    forged.node = "field".into();
    assert!(typed("forged", &json!(encode_ref(&forged))).is_err());
    forged.chat_id = 7;
    assert!(typed("foreign", &json!(encode_ref(&forged))).is_err());
    let next = inspect("i2");
    assert!(typed("old", &field).is_err());
    assert_eq!(fake.log(), before);
    assert!(typed("current", &next).is_ok());
}

#[test]
fn a_moved_window_rejects_the_old_frame_before_any_input() {
    let (desktop, fake) = desktop();
    desktop.client(&req("see", "focus", json!({"window": "0xfixture"}))).unwrap();
    let shot = desktop.client(&req("shot", "screenshot", json!({"window": "0xfixture"}))).unwrap();
    let frame = shot["frame_id"].as_str().unwrap().to_string();
    fake.nudge();
    let before = fake.log();
    let refused = desktop.client(&req("old", "click", json!({"frame_id": frame, "x": 10, "y": 10}))).unwrap_err();
    assert!(refused.contains("moved"), "{refused}");
    assert_eq!(fake.log(), before);
}

#[test]
fn focus_and_frame_must_be_current() {
    let (desktop, fake) = desktop();
    let text = json!({"text": "never"});
    assert!(desktop.client(&req("first", "keyboard", text.clone())).is_err());
    let capture = |id: &str| desktop.client(&req(id, "screenshot", json!({}))).unwrap()["frame_id"].clone();
    let frame = capture("first-shot");
    capture("second-shot");
    let before = fake.log();
    assert!(desktop.client(&req("click", "click", json!({"frame_id":frame,"x":1,"y":1}))).is_err());
    fake.change_focus("other");
    assert!(desktop.client(&req("later", "keyboard", text)).is_err());
    assert!(desktop.client(&req("move", "mouse", json!({"dx": 2, "dy": 2}))).is_err());
    assert_eq!(fake.log(), before);
}

#[test]
fn denied_step_prevents_the_entire_batch() {
    let (desktop, fake) = desktop();
    let mut batch = req("batch", "actions", json!({"steps":[
        {"op":"focus", "window":"0xfixture"}, {"op":"keyboard", "text":"forbidden"}
    ]}));
    batch["mask"] = json!(Rights { keyboard: false, ..Rights::all() });
    let before = fake.log();
    assert!(desktop.client(&batch).is_err());
    assert_eq!(fake.log(), before);
    let mut malformed = req("bad", "windows", json!({}));
    malformed["mask"] = json!({"tree":true});
    assert!(desktop.client(&malformed).is_err());
}

#[test]
fn duplicate_ids_never_replay_screenshots_but_other_chats_may_act() {
    let (desktop, _) = desktop();
    let shot = req("capture", "screenshot", json!({}));
    desktop.client(&shot).unwrap();
    assert!(desktop.client(&shot).is_err());
    let mut other = shot.clone();
    other["chat_id"] = json!(99);
    other["id"] = json!("other");
    assert!(desktop.client(&other).is_ok());
}

#[tokio::test]
async fn an_open_host_answers_and_a_ref_click_is_confirmed_once() {
    with_fake(|path| Box::pin(async move {
        let inspected = client(&path, req("c", "inspect", json!({"window": "0xfixture"})), Duration::from_secs(2)).await.unwrap();
        assert_eq!(inspected["ok"], true);
        let node = inspected["result"]["nodes"][1]["ref"].as_str().unwrap().to_string();
        let clicked = client(&path, req("d", "click", json!({"ref": node})), Duration::from_secs(2)).await.unwrap();
        assert_eq!(clicked["result"]["delivery"], "confirmed");
        let second = client(&path, req("e", "click", json!({"ref": node})), Duration::from_secs(2)).await.unwrap();
        assert_eq!(second["ok"], false, "submit must not fire twice");
    })).await;
}

#[tokio::test]
async fn a_hundred_relative_moves_all_finish() {
    with_fake(|path| Box::pin(async move {
        client(&path, req("w", "windows", json!({})), Duration::from_secs(2)).await.unwrap();
        let mut ok = 0;
        for i in 0..100 {
            let response = client(&path, req(&format!("m{i}"), "mouse", json!({"dx": 1, "dy": 0})), Duration::from_secs(2)).await.unwrap();
            if response["ok"] == true {
                ok += 1;
            }
        }
        assert_eq!(ok, 100);
    })).await;
}

#[tokio::test]
async fn another_chat_drives_with_its_own_session() {
    with_fake(|path| Box::pin(async move {
        client(&path, req("w", "windows", json!({})), Duration::from_secs(2)).await.unwrap();
        let mut other = req("o", "windows", json!({}));
        other["chat_id"] = json!(9);
        let allowed = client(&path, other, Duration::from_secs(2)).await.unwrap();
        assert_eq!(allowed["ok"], true);
    })).await;
}

fn window(address: &str, x: i32, width: i32, focused: bool, floating: bool) -> Window {
    Window {
        address: address.into(),
        class: "t".into(),
        title: address.into(),
        rect: crate::geometry::Rect { x, y: 0, width, height: 100 },
        focused,
        stacking: Some(i64::from(floating)),
        visible: true,
    }
}

#[tokio::test]
async fn a_drag_presses_moves_and_releases() {
    with_fake(|path| Box::pin(async move {
        client(&path, req("w", "windows", json!({})), Duration::from_secs(2)).await.unwrap();
        for (id, args) in [
            ("d", json!({"button": "left", "dx": 30, "dy": 12})),
            ("u", json!({"button": "left", "down": false})),
        ] {
            let response = client(&path, req(id, "mouse", args), Duration::from_secs(2)).await.unwrap();
            assert_eq!(response["ok"], true, "{response}");
        }
    })).await;
}

#[test]
fn ambiguous_stacking_rejects_overlaps_even_with_focus() {
    let mut windows = vec![window("a", 0, 100, true, false), window("b", 50, 100, false, false)];
    assert!(uncovered(&windows, "a").is_err());
    windows[1].stacking = None;
    assert!(uncovered(&windows, "a").is_err());
    assert!(uncovered(&windows, "b").is_err());
    windows[1].visible = false;
    assert!(uncovered(&windows, "a").is_ok());
}

#[test]
fn a_floating_window_covers_the_focused_one() {
    // The tiled window is focused. The float covers its center and is drawn above it.
    let windows = vec![window("tiled", 0, 100, true, false), window("float", 0, 300, false, true)];
    assert!(uncovered(&windows, "tiled").is_err());
    assert!(uncovered(&windows, "float").is_ok());
}

#[test]
fn a_float_over_a_corner_is_enough_to_refuse_the_capture() {
    let mut windows = vec![window("tiled", 0, 200, true, false), window("float", 170, 40, false, true)];
    windows[1].rect.height = 20;
    assert!(uncovered(&windows, "tiled").is_err());
}

#[test]
fn the_driver_checks_the_last_key_before_the_first_effect() {
    let (desktop, fake) = desktop();
    let before = fake.log();
    let error = desktop.client(&req("batch", "actions", json!({"steps":[
        {"op":"focus", "window":"0xfixture"},
        {"op":"keyboard", "key":"unknown", "hold_ms":100}
    ]}))).unwrap_err();
    assert!(error.contains("unknown key"), "{error}");
    assert_eq!(fake.log(), before);
}

#[test]
fn a_bad_last_step_does_nothing_and_passwords_stay_out() {
    let (desktop, fake) = desktop();
    let before = fake.log();
    assert!(desktop.client(&req("batch", "actions", json!({"steps":[
        {"op":"focus", "window":"0xfixture"},
        {"op":"click", "frame_id":"f1|1|4|1|1|1", "x":5000, "y":1}
    ]}))).is_err());
    assert_eq!(fake.log(), before);
    let inspected = desktop.client(&req("tree", "inspect", json!({"window": "0xfixture"}))).unwrap();
    let names = inspected["nodes"].as_array().unwrap().iter().map(|node| node["name"].as_str().unwrap_or("")).collect::<Vec<_>>();
    assert!(!names.iter().any(|name| name.contains("password")));
}

#[test]
fn a_focus_change_stops_the_batch_after_the_step_that_landed() {
    let (desktop, fake) = desktop();
    fake.lose_focus_on_text();
    desktop.client(&req("see", "windows", json!({}))).unwrap();
    let result = desktop.client(&req("batch", "actions", json!({"steps":[
        {"op":"keyboard", "text":"one"},
        {"op":"keyboard", "text":"two"}
    ]}))).unwrap();
    assert_eq!(result["completed"], 1);
    assert_eq!(result["delivery"], "partial");
    assert!(fake.log().iter().any(|line| line == "text one"));
    assert!(!fake.log().iter().any(|line| line.contains("two")));
}

#[test]
fn a_moved_window_and_a_renamed_monitor_invalidate_the_frame() {
    let (desktop, fake) = desktop();
    desktop.client(&req("see", "focus", json!({"window": "0xfixture"}))).unwrap();
    let shot = desktop.client(&req("shot", "screenshot", json!({"window": "0xfixture"}))).unwrap();
    let frame = shot["frame_id"].as_str().unwrap().to_string();
    fake.move_to(2100);
    let before = fake.log();
    let moved = desktop.client(&req("old", "click", json!({"frame_id": frame, "x": 10, "y": 10}))).unwrap_err();
    assert!(moved.contains("moved"), "{moved}");
    assert_eq!(fake.log(), before);
    fake.move_to(100);
    let fresh = desktop.client(&req("fresh", "screenshot", json!({"window": "0xfixture"}))).unwrap();
    let frame = fresh["frame_id"].as_str().unwrap().to_string();
    fake.rename_left("OTHER");
    let before = fake.log();
    let renamed = desktop.client(&req("renamed", "click", json!({"frame_id": frame, "x": 10, "y": 10}))).unwrap_err();
    assert!(renamed.contains("monitor"), "{renamed}");
    assert_eq!(fake.log(), before);
}

#[test]
fn a_partial_region_never_captures() {
    let (desktop, fake) = desktop();
    let names = ["x", "y", "width", "height"];
    let mut seen = 0;
    for mask in 1..16 {
        if mask == 15 {
            continue;
        }
        let mut args = serde_json::Map::new();
        for (bit, name) in names.iter().enumerate() {
            if mask & (1 << bit) != 0 {
                args.insert((*name).into(), json!(10));
            }
        }
        seen += 1;
        let before = fake.log();
        let error = desktop.client(&req(&format!("r{mask}"), "screenshot", Value::Object(args))).unwrap_err();
        assert!(error.contains("region"), "{error}");
        assert_eq!(fake.log(), before);
    }
    assert_eq!(seen, 14);
    for (id, args) in [
        ("null", json!({"x": null, "y": 1, "width": 1, "height": 1})),
        ("zero", json!({"x": 0, "y": 0, "width": 0, "height": 10})),
        ("neg", json!({"x": -1, "y": 0, "width": 10, "height": 10})),
        ("type", json!({"x": "1", "y": 0, "width": 10, "height": 10})),
    ] {
        let before = fake.log();
        assert!(desktop.client(&req(id, "screenshot", args)).is_err());
        assert_eq!(fake.log(), before);
    }
    let whole = desktop.client(&req("whole", "screenshot", json!({}))).unwrap();
    assert!(whole["width"].as_i64().unwrap() > 0);
    let cropped = desktop.client(&req("crop", "screenshot", json!({"x": 0, "y": 0, "width": 100, "height": 100}))).unwrap();
    assert!(cropped["width"].as_i64().unwrap() < whole["width"].as_i64().unwrap());
}

#[test]
fn a_bad_last_step_does_not_run_the_first() {
    let (desktop, fake) = desktop();
    for (id, steps) in [
        ("mix", json!([{"op":"focus","window":"0xfixture"},{"op":"keyboard","text":"hey","ref":"bad"}])),
        ("empty", json!([{"op":"focus","window":"0xfixture"},{"op":"click"}])),
        ("two", json!([{"op":"focus","window":"0xfixture"},{"op":"screenshot"},{"op":"screenshot"}])),
    ] {
        let before = fake.log();
        let error = desktop.client(&req(id, "actions", json!({"steps": steps}))).unwrap_err();
        assert!(!error.contains("completed"), "{error}");
        assert_eq!(fake.log(), before, "{id}");
    }
}

#[test]
fn an_inspect_inside_actions_keeps_its_refs() {
    let (desktop, fake) = desktop();
    let result = desktop.client(&req("batch", "actions", json!({"steps":[
        {"op":"inspect","window":"0xfixture"},
        {"op":"inspect","window":"0xfixture"}
    ]}))).unwrap();
    let steps = result["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0]["current"], false);
    assert!(steps[0]["result"]["nodes"][0].get("ref").is_none());
    assert_eq!(steps[1]["current"], true);
    let node = steps[1]["result"]["nodes"][0]["ref"].as_str().unwrap();
    let typed = desktop.client(&req("fill", "keyboard", json!({"ref": node, "value": "ok"}))).unwrap();
    assert_eq!(typed["delivery"], "confirmed");
    assert!(fake.log().iter().any(|line| line == "set-text ok"));
    assert!(result.get("png_base64").is_none());
}

#[test]
fn a_cancel_during_a_pause_does_not_type() {
    let (desktop, fake) = desktop();
    let desktop = Arc::new(desktop);
    let watcher = desktop.clone();
    let log = fake.clone();
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            desktop.client(&req("batch", "actions", json!({"steps":[
                {"op":"focus","window":"0xfixture"},
                {"op":"keyboard","text":"late","pause_ms":800}
            ]})))
        });
        let start = Instant::now();
        while !log.log().iter().any(|line| line.starts_with("focus ")) {
            assert!(start.elapsed() < Duration::from_secs(1));
            std::thread::yield_now();
        }
        let token = watcher.active.lock().unwrap().clone().unwrap();
        watcher.cancel_request(&token);
        let result = worker.join().unwrap().unwrap();
        assert_eq!(result["completed"], 1);
        assert!(result["error"].as_str().unwrap().contains("cancelled"));
        assert!(!log.log().iter().any(|line| line.contains("late")));
    });
}

#[test]
fn a_cancel_before_capture_takes_no_picture_and_the_next_request_still_runs() {
    let (desktop, fake) = desktop();
    let next = Arc::new(AtomicBool::new(false));
    desktop.cancel_request(&next);
    let before = fake.log();
    let error = desktop.dispatch(&req("shot", "screenshot", json!({})), next).unwrap_err();
    assert!(error.contains("cancelled"), "{error}");
    assert_eq!(fake.log(), before);
    let shot = desktop.client(&req("again", "screenshot", json!({}))).unwrap();
    assert!(shot["png_base64"].as_str().is_some());
}

#[test]
fn invalid_arguments_never_execute_an_earlier_step() {
    let (desktop, fake) = desktop();
    let before = fake.log();
    for (i, bad) in [
        json!({"op":"mouse","dx":5}),
        json!({"op":"mouse","dy":2,"button":"left"}),
        json!({"op":"mouse","scroll_y":1,"down":true}),
        json!({"op":"screenshot","x":-1,"y":0,"width":20,"height":10}),
        json!({"op":"screenshot","x":999,"y":0,"width":2,"height":1}),
        json!({"op":"screenshot","window":42}),
        json!({"op":"screenshot","monitor":null}),
        json!({"op":"keyboard","ref":5,"value":"x"}),
        json!({"op":"keyboard","key":"no-such-key"}),
        json!({"op":"click","frame_id":false,"x":1,"y":2}),
        json!({"op":"focus","window":"0xfixture","pause_ms":2001}),
    ].into_iter().enumerate() {
        let args = json!({"steps":[{"op":"focus","window":"0xfixture"},bad]});
        assert!(desktop.client(&req(&format!("invalid{i}"), "actions", args)).is_err(), "{bad}");
        assert_eq!(fake.log(), before);
    }
}

#[test]
fn invalid_capture_selector_does_not_default_to_the_full_screen() {
    let (desktop, fake) = desktop();
    let before = fake.log();
    for (i, args) in [json!({"window":42}), json!({"monitor":null}), json!({"window":""})].into_iter().enumerate() {
        assert!(desktop.client(&req(&format!("bad{i}"), "screenshot", args)).is_err());
    }
    assert_eq!(fake.log(), before);
}
#[test]
fn same_window_crops_share_geometry_until_input() {
    let (desktop, fake) = desktop();
    let full = desktop.client(&req("full", "screenshot", json!({"window":"0xfixture"}))).unwrap();
    let id = &full["frame_id"];
    assert_eq!(id.as_str().unwrap().len(), 11);
    assert_eq!(full["cursor"], json!({"x":501,"y":501,"inside_marks":[]}));
    assert!(full.get("x").is_none());
    let crop = desktop.client(&req("crop", "screenshot", json!({
        "window":"0xfixture","x":0,"y":0,"width":250,"height":250,"grid":true
    }))).unwrap();
    assert!(crop["cursor"].is_null());
    assert_eq!(crop["grid"], true);
    let before = fake.log();
    assert!(desktop.client(&req("ambiguous","click",json!({"x":500,"y":500}))).is_err());
    let mut other = req("other","click",json!({"x":500,"y":500,"frame_id":id}));
    other["chat_id"] = json!(9);
    assert!(desktop.client(&other).is_err());
    assert_eq!(fake.log(), before);
    let clicked = desktop.client(&req("click","click",json!({"frame_id":id,"x":500,"y":500}))).unwrap();
    assert_eq!(clicked["x"],500);
    assert!(fake.log().iter().any(|entry| entry == "move 420,320"));
    assert!(desktop.client(&req("expired","click",json!({"frame_id":crop["frame_id"],"x":1,"y":1}))).is_err());
}

#[test]
fn feedback_preflights_both_permissions_and_repeats_the_crop() {
    let (desktop, fake) = desktop();
    desktop.client(&req("crop","screenshot",json!({
        "window":"0xfixture","x":100,"y":100,"width":500,"height":500
    }))).unwrap();
    let before = fake.log();
    let args = json!({"x":310,"y":720,"screenshot":true});
    let mut denied = req("denied","click",args.clone());
    denied["mask"] = json!({"tree":true,"shot":false,"mouse":true,"keyboard":true});
    assert!(desktop.client(&denied).is_err());
    assert!(desktop.client(&req("bad","actions",json!({"steps":[
        {"op":"keyboard","key":"PageDown"},{"op":"click","x":1,"y":1}
    ]}))).is_err());
    assert_eq!(fake.log(), before);
    let feedback = desktop.client(&req("feedback","click",args)).unwrap();
    assert_eq!(feedback["completed"],2);
    assert_eq!(feedback["frame"]["width"],320);
    assert_eq!(feedback["frame"]["last_click"],json!({"x":310,"y":720}));
    assert_eq!(feedback["frame"]["show_cursor"],true);
    assert_eq!(feedback["frame"]["grid"],true);
    assert_eq!(feedback["frame"]["image_changed"],false);
    assert!(feedback["frame"]["words"].is_array());
    assert!(feedback["frame"]["marks"].is_array());
}

#[test]
fn screenshot_analysis_defaults_and_explicit_opt_out_survive_feedback() {
    let (desktop, _) = desktop();
    let shot = desktop.client(&req("default","screenshot",json!({"window":"0xfixture"}))).unwrap();
    assert!(shot["words"].is_array());
    assert_eq!(shot["marks"][1]["label"],"Submit");
    assert_eq!(shot["grid"],true);
    assert_eq!(shot["show_cursor"],true);
    let bare = desktop.client(&req("bare","screenshot",json!({
        "window":"0xfixture","grid":false,"show_cursor":false,"tiles":false,"ocr":false,"marks":false
    }))).unwrap();
    let feedback = desktop.client(&req("click","click",json!({
        "frame_id":bare["frame_id"],"x":120,"y":500,"screenshot":true
    }))).unwrap();
    for frame in [&bare, &feedback["frame"]] {
        for field in ["grid","show_cursor","marks","words","ocr_error","tiles_error"] {
            assert!(frame.get(field).is_none(), "{field}");
        }
    }
}

#[test]
fn wheel_uses_cursor_with_or_without_frame_and_navigation_keys_work() {
    let (desktop, fake) = desktop();
    let shot = desktop.client(&req("shot","screenshot",json!({"window":"0xfixture"}))).unwrap();
    desktop.client(&req("scroll","mouse",json!({"frame_id":shot["frame_id"],"scroll_y":4}))).unwrap();
    desktop.client(&req("wheel","mouse",json!({"scroll_x":-2}))).unwrap();
    assert!(fake.log().iter().any(|entry| entry == "scroll 0,4"));
    for key in ["PageDown","PageUp","ArrowLeft","5","0"] {
        desktop.client(&req(key,"keyboard",json!({"key":key}))).unwrap();
    }
}

#[test]
fn marks_require_their_own_current_frame_and_respect_permissions() {
    let (desktop, fake) = desktop();
    let mut capture = req("plain", "screenshot", json!({"window":"0xfixture", "marks":true}));
    capture["mask"] = json!({"tree":false,"shot":true,"mouse":true,"keyboard":true});
    let plain = desktop.client(&capture).unwrap();
    assert_eq!(plain["marks"], json!([]));
    let frame = desktop.client(&req("marked", "screenshot", json!({"window":"0xfixture","marks":true,"ocr":false}))).unwrap();
    let id = &frame["frame_id"];
    assert_eq!(frame["marks"][1]["label"], "Submit");
    assert!(frame.get("words").is_none());
    let before = fake.log();
    for (i,args) in [
        json!({"mark":2}),
        json!({"frame_id":id,"mark":0}),
        json!({"frame_id":id,"mark":2,"x":1,"y":1}),
        json!({"frame_id":plain["frame_id"],"mark":2}),
    ].into_iter().enumerate() {
        assert!(desktop.client(&req(&format!("bad{i}"),"click",args)).is_err());
    }
    assert!(desktop.client(&req("batch","actions",json!({"steps":[
        {"op":"mouse","dx":3,"dy":1},{"op":"click","frame_id":id,"mark":99}
    ]}))).is_err());
    let mut click = req("other","click",json!({"frame_id":id,"mark":2}));
    click["user_id"] = json!(2);
    assert!(desktop.client(&click).is_err());
    assert_eq!(fake.log(),before);
    let args = json!({"frame_id":id,"mark":2,"screenshot":true});
    let result = desktop.client(&req("ok","click",args.clone())).unwrap();
    assert_eq!(result["completed"],2);
    assert!(fake.log().iter().any(|entry| entry=="move 259,285" || entry=="move 260,286"));
    assert!(desktop.client(&req("stale","click",args)).is_err());
}

#[test]
fn frame_drag_validates_both_ends_before_input_and_expires_the_frame() {
    let (desktop, fake) = desktop();
    let frame = desktop.client(&req("capture","screenshot",json!({"window":"0xfixture","marks":true}))).unwrap();
    let id = &frame["frame_id"];
    let before = fake.log();
    for (i,args) in [
        json!({"mark":1,"to_mark":2}),
        json!({"frame_id":id,"mark":1,"to_mark":1}),
        json!({"frame_id":id,"mark":1,"to_x":1001,"to_y":0}),
        json!({"frame_id":id,"x":1,"y":1,"to_x":2}),
    ].into_iter().enumerate() {
        assert!(desktop.client(&req(&format!("bad-drag{i}"),"drag",args)).is_err());
    }
    assert!(desktop.client(&req("batch-drag","actions",json!({"steps":[
        {"op":"inspect","window":"0xfixture"},{"op":"drag","frame_id":id,"mark":1,"to_mark":99}
    ]}))).is_err());
    let args = json!({"frame_id":id,"mark":1,"to_mark":2,"screenshot":true});
    let mut denied = req("deny-drag","drag",args.clone());
    denied["mask"] = json!({"tree":true,"shot":true,"mouse":false,"keyboard":true});
    assert!(desktop.client(&denied).is_err());
    assert_eq!(before, fake.log());
    let result = desktop.client(&req("gesture","drag",args.clone())).unwrap();
    assert!(result["frame"]["frame_id"].is_string());
    assert!(desktop.client(&req("stale","drag",args)).is_err());
    assert_eq!(fake.log().iter().filter(|s| s.starts_with("drag left")).count(), 1);
}

#[test]
fn framed_mouse_offsets_are_relative_to_the_supplied_start() {
    let (desktop, _) = desktop();
    let frame = desktop.client(&req("capture","screenshot",json!({"window":"0xfixture"}))).unwrap();
    let result = desktop.client(&req("gesture","mouse",json!({
        "frame_id":frame["frame_id"],"button":"left","x":28,"y":262,"dx":78,"dy":-50
    }))).unwrap();
    assert_eq!(result["to_x"],106);
    assert_eq!(result["to_y"],212);
}

#[test]
fn unchanged_gestures_are_reported_on_the_next_matching_capture() {
    let (desktop, _) = desktop();
    let capture = |id: &str| desktop.client(&req(id, "screenshot", json!({
        "window":"0xfixture", "ocr":false, "show_cursor":false
    }))).unwrap();
    let mut frame = capture("start");
    for i in 1..=3 {
        let x = if i == 3 { 200 } else { 100 };
        desktop.client(&req(&format!("click{i}"), "click", json!({
            "frame_id":frame["frame_id"], "x":x, "y":100
        }))).unwrap();
        frame = capture(&format!("shot{i}"));
        assert_eq!(frame["image_changed"], false);
        assert_eq!(frame.get("unchanged_repeats").is_some(), i == 2);
    }
    let mut other = req("other", "screenshot", json!({"window":"0xfixture"}));
    other["chat_id"] = json!(5);
    assert!(desktop.client(&other).unwrap().get("image_changed").is_none());
}

#[test]
fn refresh_uses_the_owned_frame_and_keeps_its_crop() {
    let (desktop, fake) = desktop();
    let shot = desktop.client(&req("first", "screenshot", json!({
        "window":"0xfixture", "x":0, "y":0, "width":500, "height":500
    }))).unwrap();
    let args = json!({"frame_id":shot["frame_id"], "ocr":false});
    let mut other = req("other", "screenshot", args.clone());
    other["chat_id"] = json!(5);
    assert!(desktop.client(&other).is_err());
    let fresh = desktop.client(&req("refresh", "screenshot", args.clone())).unwrap();
    assert_eq!(fresh["width"], shot["width"]);
    assert_eq!(fresh["height"], shot["height"]);
    assert_ne!(fresh["frame_id"], shot["frame_id"]);
    assert!(fresh.get("words").is_none());
    assert!(desktop.client(&req("stale", "screenshot", args)).is_err());
    let before = fake.log();
    assert!(desktop.client(&req("mixed", "screenshot", json!({
        "frame_id":fresh["frame_id"],"window":"0xfixture"
    }))).is_err());
    assert_eq!(before, fake.log());
}

#[test]
fn refresh_after_input_is_rejected_before_delivering_the_batch() {
    let (desktop, fake) = desktop();
    let shot = desktop.client(&req("first", "screenshot", json!({
        "window":"0xfixture", "ocr":false
    }))).unwrap();
    let before = fake.log();
    let click = json!({"op":"click", "frame_id":shot["frame_id"], "x":500, "y":500});
    let invalid = json!({"steps":[click, {"op":"screenshot", "frame_id":shot["frame_id"]}]});
    assert!(desktop.client(&req("invalid", "actions", invalid)).is_err());
    assert_eq!(fake.log(), before);

    let valid = json!({"steps":[click, {"op":"screenshot", "window":"0xfixture", "ocr":false}]});
    let result = desktop.client(&req("valid", "actions", valid)).unwrap();
    assert_eq!(result["completed"], 2);
    assert!(result["frame"]["frame_id"].is_string());
}
