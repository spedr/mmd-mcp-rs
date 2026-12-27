//! Drives a real MMD through the server, using the samples that ship with MMD.
//!
//! One MMD serves all tests, so they run in sequence from a single entry point.

mod client;
mod user;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use client::{Client, sample};
use image::RgbImage;
use serde_json::{Value, json};
use user::User;

const MIKU: &str = "Model/初音ミクVer2.pmd";
const HAKU: &str = "Model/弱音ハク.pmd";
const LEEK: &str = "Accessory/negi.x";

type Test = fn(&mut Client, &Path);

#[test]
fn regression() {
    let tests: &[(&str, Test)] = &[
        ("bone keys", bone_keys),
        ("morph and display keys", morph_and_display_keys),
        ("scene keys", scene_keys),
        ("accessory keys", accessory_keys),
        ("bulk edits", bulk_edits),
        ("orders and outer parents", orders_and_outer_parents),
        ("commands", commands),
        ("motion and pose files", motion_and_pose_files),
        ("models without IK", models_without_ik),
        ("projects", projects),
        ("settings", settings),
        ("playback", playback),
        ("pictures", pictures),
        ("video", video),
        ("unregistered poses", unregistered_poses),
        ("failed edits", failed_edits),
        ("failed saves", failed_saves),
        ("damaged files", damaged_files),
        ("unusual files", unusual_files),
        ("full key tables", full_key_tables),
        ("input during a run", input_during_a_run),
        ("open dialogs", open_dialogs),
        ("open tool windows", open_tool_windows),
    ];
    let folder = std::env::temp_dir().join(format!("mmd-mcp-rs-regression-{}", std::process::id()));
    fs::create_dir(&folder).unwrap();
    let mut client = Client::start();
    client.launch();
    for (name, test) in tests {
        let started = Instant::now();
        println!("{name}");
        client.new_project();
        test(&mut client, &folder);
        println!("  {:.1} s", started.elapsed().as_secs_f32());
    }
    drop(client);
    fs::remove_dir_all(&folder).unwrap();
}

fn load(client: &mut Client, file: &str) -> Value {
    client.call("load", json!({ "path": sample(file) }))
}

fn bone_keys(client: &mut Client, _: &Path) {
    load(client, MIKU);
    let curves = json!([[1, 2, 3, 4], [5, 6, 7, 8], [9, 10, 11, 12], [13, 14, 15, 16]]);
    let center = json!({
        "frame": 30, "position": [1.0, 2.5, -3.0], "rotation": [10.0, -20.0, 30.0], "curves": curves,
    });
    let mut key = center.clone();
    key["bone"] = json!("センター");
    let hair = json!({ "bone": "左髪１", "frame": 30, "physics": false });
    client.call("set_timeline", json!({ "frame": 12 }));
    client.call("write_model_keys", json!({ "model": 0, "bones": [key, hair] }));

    let query = json!({ "model": 0, "names": ["センター", "左髪１"], "first": 1 });
    let keys = client.call("read_keys", query.clone());
    assert_eq!(keys["bones"][0]["keys"], json!([center]));
    assert_eq!(keys["bones"][1]["keys"][0]["physics"], false);
    assert_eq!(client.call("get_scene", json!({}))["frame"], 12, "writing keys moved the timeline");

    client.call("set_timeline", json!({ "frame": 30 }));
    let pose = client.call("get_pose", json!({ "model": 0, "bones": ["センター"] }));
    assert_eq!(pose["bones"][0]["rotation"], center["rotation"]);
    assert_eq!(pose["bones"][0]["world"], json!([1.0, 10.5, -3.0]));

    // Fields left out come from the last key before.
    let head = json!({ "bone": "センター", "frame": 40, "position": [0.0, 0.0, 0.0] });
    client.call("write_model_keys", json!({ "model": 0, "bones": [head] }));
    let keys = client.call("read_keys", json!({ "model": 0, "names": ["センター"], "first": 40 }));
    assert_eq!(keys["bones"][0]["keys"][0]["rotation"], center["rotation"]);

    client.call("run_command", json!({ "command": "undo", "model": 0 }));
    client.call("run_command", json!({ "command": "undo", "model": 0 }));
    assert_eq!(client.call("read_keys", query)["total"], 0);

    let unknown = json!({ "model": 0, "bones": [{ "bone": "nope", "frame": 0 }] });
    assert!(client.fail("write_model_keys", unknown).contains("no bone \"nope\""));
}

fn morph_and_display_keys(client: &mut Client, _: &Path) {
    load(client, MIKU);
    client.call(
        "write_model_keys",
        json!({
            "model": 0,
            "morphs": [
                { "morph": "あ", "frame": 0, "weight": 0.25 },
                { "morph": "あ", "frame": 30, "weight": 1.0 },
            ],
            "display": [
                { "frame": 20, "visible": false },
                { "frame": 30, "visible": true, "ik": { "左足ＩＫ": false } },
            ],
        }),
    );
    let keys = client.call("read_keys", json!({ "model": 0, "kinds": ["morph", "display"] }));
    assert_eq!(keys["morphs"][0]["keys"], json!([[0, 0.25], [30, 1.0]]));
    assert_eq!(
        keys["display"],
        json!([
            { "frame": 0, "visible": true, "ik_off": [] },
            { "frame": 20, "visible": false, "ik_off": [] },
            { "frame": 30, "visible": true, "ik_off": ["左足ＩＫ"] },
        ])
    );
}

fn scene_keys(client: &mut Client, _: &Path) {
    load(client, MIKU);
    let camera = json!({
        "frame": 5, "position": [1.0, 12.0, 3.0], "rotation": [10.0, 20.0, 30.0], "distance": 35.0,
        "fov": 40.0, "perspective": false, "follow": null, "curves": [
            [1, 2, 3, 4], [5, 6, 7, 8], [9, 10, 11, 12],
            [13, 14, 15, 16], [17, 18, 19, 20], [21, 22, 23, 24],
        ],
    });
    let mut wide = camera.clone();
    wide["fov"] = json!(40);
    let follow = json!({ "model": 0, "bone": "頭" });
    let light = json!({ "frame": 6, "color": [200.0, 100.0, 50.0], "direction": [0.5, -1.0, 0.0] });
    let shadow = json!({ "frame": 7, "mode": 2, "distance": 5000.0 });
    let gravity =
        json!({ "frame": 8, "acceleration": 3.5, "direction": [0.5, -0.5, 0.25], "noise": 7 });
    client.call(
        "write_scene_keys",
        json!({
            "camera": [wide, { "frame": 9, "follow": follow, "position": [0, 0, -20] }],
            "light": [light], "shadow": [shadow], "gravity": [gravity],
        }),
    );
    let keys = client.call("read_keys", json!({ "first": 1 }));
    assert_eq!(keys["camera"][0], camera);
    assert_eq!(keys["camera"][1]["follow"], follow);
    assert_eq!(keys["light"], json!([light]));
    assert_eq!(keys["shadow"], json!([shadow]));
    assert_eq!(keys["gravity"], json!([gravity]));

    client.call("set_timeline", json!({ "frame": 5 }));
    let shown = client.call("get_scene", json!({}))["camera"].take();
    for field in ["position", "rotation", "distance", "fov", "perspective"] {
        assert_eq!(shown[field], camera[field], "{field}");
    }
}

fn accessory_keys(client: &mut Client, _: &Path) {
    load(client, HAKU);
    load(client, MIKU);
    load(client, LEEK);
    // A bone near the end of the list, past the hidden bones that lists leave out.
    let parent = json!({ "model": 1, "bone": "右つま先ＩＫ" });
    let held = json!({
        "frame": 0, "position": [1.5, 2.5, 3.5], "rotation": [10.0, 20.0, 30.0], "scale": 2.0,
        "opacity": 0.5, "visible": true, "shadow": true, "parent": parent,
    });
    let mut key = held.clone();
    key["accessory"] = json!(0);
    let place = [-1234.5678, 0.0, 0.0];
    let hidden = json!({
        "accessory": 0, "frame": 15, "position": place, "visible": false, "parent": null,
    });
    client.call("write_scene_keys", json!({ "accessories": [key, hidden] }));
    let keys = client.call("read_keys", json!({ "accessory": 0, "kinds": ["accessory"] }));
    let keys = &keys["accessories"][0]["keys"];
    assert_eq!(keys[0], held);
    assert_eq!(keys[1]["visible"], false);
    assert_eq!(keys[1]["parent"], Value::Null);
    assert_eq!(keys[1]["scale"], 2.0);
    assert_eq!(keys[1]["position"], json!([-1234.6, 0.0, 0.0]), "MMD cut the number");
}

fn bulk_edits(client: &mut Client, _: &Path) {
    load(client, MIKU);
    let toe = json!({ "bone": "右足ＩＫ", "frame": 30, "position": [-1.0, 3.0, -2.0] });
    client.call("write_model_keys", json!({ "model": 0, "bones": [toe] }));
    let mut edit = |first: u32, operation: Value| {
        let edit = json!({
            "model": 0, "kinds": ["bone"], "first": first, "last": 100, "operation": operation,
        });
        client.call("edit_keys", edit)
    };
    edit(30, json!({ "type": "copy", "to_frame": 60, "mirrored": true }));
    edit(
        60,
        json!({ "type": "transform", "position_scale": [2, 1, 1], "position_offset": [0, 1, 0] }),
    );
    edit(0, json!({ "type": "scale_time", "factor": 2 }));
    let keys = client.call("read_keys", json!({ "model": 0, "kinds": ["bone"], "first": 1 }));
    let found: Vec<_> = ["左足ＩＫ", "右足ＩＫ"]
        .iter()
        .filter_map(|name| {
            keys["bones"].as_array().unwrap().iter().find(|track| track["bone"] == *name)
        })
        .map(|track| (&track["keys"][0]["frame"], &track["keys"][0]["position"]))
        .collect();
    let expected = [(json!(120), json!([2.0, 4.0, -2.0])), (json!(60), json!([-1.0, 3.0, -2.0]))];
    assert_eq!(found, expected.iter().map(|(frame, place)| (frame, place)).collect::<Vec<_>>());

    let narrow = json!({
        "model": 0, "names": ["右足ＩＫ"], "first": 0, "last": 100,
        "operation": { "type": "scale_time", "factor": 2 },
    });
    assert!(client.fail("edit_keys", narrow).contains("excludes `names`"));

    let delete = json!({ "model": 0, "first": 1, "operation": { "type": "delete" } });
    assert_eq!(client.call("edit_keys", delete.clone())["keys"], 2);
    assert!(client.fail("edit_keys", delete).contains("no keys match"));

    load(client, LEEK);
    let scale = json!({ "accessory": 0, "frame": 5, "scale": 2.0 });
    let camera = json!({ "frame": 5, "distance": 20 });
    client.call("write_scene_keys", json!({ "accessories": [scale], "camera": [camera] }));
    let delete = json!({ "accessory": 0, "first": 1, "operation": { "type": "delete" } });
    assert_eq!(client.call("edit_keys", delete)["keys"], 1);
    let keys = client.call("read_keys", json!({ "first": 1 }));
    assert_eq!((&keys["total"], &keys["camera"][0]["frame"]), (&json!(1), &json!(5)));
}

fn orders_and_outer_parents(client: &mut Client, _: &Path) {
    load(client, MIKU);
    load(client, HAKU);
    let mut orders = |edit: Value| {
        client.call("edit_model", edit);
        let scene = client.call("get_scene", json!({}));
        let models = scene["models"].as_array().unwrap().iter();
        models
            .map(|model| (model["draw_order"].as_u64(), model["calculation_order"].as_u64()))
            .collect::<Vec<_>>()
    };
    let first = (Some(1), Some(1));
    let second = (Some(2), Some(2));
    let edit = json!({ "model": 0, "draw_order": 2, "calculation_order": 2 });
    assert_eq!(orders(edit), [second, first]);
    let edit = json!({ "model": 0, "draw_order": 1, "calculation_order": 1 });
    assert_eq!(orders(edit), [first, second]);

    // The leg must follow the other model once that model moves.
    let toe = json!({ "bone": { "model": 1, "bone": "センター" } });
    let outer = json!({ "frame": 0, "bone": "左足ＩＫ", "parent": toe, "keep_position": true });
    client.call("edit_model", json!({ "model": 0, "outer_parent": outer }));
    let mut place = || {
        let pose = client.call("get_pose", json!({ "model": 0, "bones": ["左足ＩＫ"] }));
        pose["bones"][0]["world"][1].as_f64().unwrap()
    };
    let before = place();
    let lift = json!({ "bone": "センター", "frame": 0, "position": [0, 5, 0] });
    client.call("write_model_keys", json!({ "model": 1, "bones": [lift] }));
    let mut place = || {
        let pose = client.call("get_pose", json!({ "model": 0, "bones": ["左足ＩＫ"] }));
        pose["bones"][0]["world"][1].as_f64().unwrap()
    };
    assert!((place() - before - 5.0).abs() < 0.01, "moved from {before} to {}", place());
}

fn commands(client: &mut Client, _: &Path) {
    load(client, MIKU);
    load(client, HAKU);
    load(client, LEEK);
    let head = json!({ "bone": "頭", "frame": 5, "rotation": [15, 0, 0] });
    client.call("write_model_keys", json!({ "model": 1, "bones": [head] }));
    client.call("run_command", json!({ "command": "insert_frame", "model": 1, "frame": 3 }));
    let keys = client.call("read_keys", json!({ "model": 1, "names": ["頭"], "first": 1 }));
    assert_eq!(keys["bones"][0]["keys"][0]["frame"], 6);
    client.call("run_command", json!({ "command": "reset_physics" }));
    client.call("run_command", json!({ "command": "delete_accessory", "accessory": 0 }));
    client.call("run_command", json!({ "command": "delete_model", "model": 0 }));
    let scene = client.call("get_scene", json!({}));
    assert_eq!(scene["accessories"], json!([]));
    assert_eq!(scene["models"].as_array().unwrap().len(), 1);
    assert_eq!(scene["models"][0]["slot"], 1, "deleting a model moved another");
}

fn motion_and_pose_files(client: &mut Client, folder: &Path) {
    load(client, MIKU);
    let nod = json!({ "bone": "頭", "frame": 20, "rotation": [15.0, 0.0, 0.0] });
    client.call("write_model_keys", json!({ "model": 0, "bones": [nod] }));
    let path = folder.join("nod.vmd");
    client.call("save", json!({ "path": path, "model": 0 }));
    assert!(client.fail("save", json!({ "path": path, "model": 0 })).contains("already exists"));

    // The motion belongs to Miku, so MMD asks whether to use it on Haku.
    load(client, HAKU);
    client.call("load", json!({ "path": path, "model": 1, "frame": 100 }));
    let keys = client.call("read_keys", json!({ "model": 1, "names": ["頭"], "first": 120 }));
    assert_eq!(keys["bones"][0]["keys"][0]["frame"], 120);
    assert_eq!(keys["bones"][0]["keys"][0]["rotation"], json!([15.0, 0.0, 0.0]));

    let fist = sample("Pose/右手グー.vpd");
    client.call("load", json!({ "path": fist, "model": 0, "frame": 7 }));
    let keys = client.call("read_keys", json!({ "model": 0, "first": 7, "last": 7 }));
    assert_eq!(keys["total"], 14, "one key for each finger bone");
}

/// Miku without her IK, which none of the models that ship with MMD lack.
fn model_without_ik() -> Vec<u8> {
    let mut bytes = fs::read(sample(MIKU)).unwrap();
    let u16_at = |at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
    let mut at = 283;
    for size in [38, 2, 70] {
        at += 4 + size * (u16_at(at) + (u16_at(at + 2) << 16));
    }
    at += 2 + 39 * u16_at(at);
    let mut end = at + 2;
    for _ in 0..u16_at(at) {
        end += 11 + 2 * usize::from(bytes[end + 4]);
    }
    bytes.splice(at..end, [0, 0]);
    bytes
}

/// MMD crashes on motions with display keys that list no IK bones, even its own.
fn models_without_ik(client: &mut Client, folder: &Path) {
    let prop = folder.join("prop.pmd");
    fs::write(&prop, model_without_ik()).unwrap();
    client.call("load", json!({ "path": prop }));
    load(client, MIKU);
    assert_eq!(client.call("get_model", json!({ "model": 0 }))["ik"], json!([]));
    let keys = json!([{ "frame": 0, "visible": true }, { "frame": 10, "visible": false }]);
    client.call("write_model_keys", json!({ "model": 0, "display": keys }));

    let path = folder.join("prop.vmd");
    client.call("save", json!({ "path": path, "model": 0 }));
    for model in [0, 1] {
        client.call("load", json!({ "path": path, "model": model, "frame": 100 }));
        let keys = json!({ "model": model, "kinds": ["display"], "first": 100 });
        assert_eq!(
            client.call("read_keys", keys)["display"],
            json!([
                { "frame": 100, "visible": true, "ik_off": [] },
                { "frame": 110, "visible": false, "ik_off": [] },
            ])
        );
    }
}

fn projects(client: &mut Client, folder: &Path) {
    let copy = folder.join("leaving.pmd");
    let moved = folder.join("moved.pmd");
    fs::copy(sample("Model/ダミーボーン.pmd"), &copy).unwrap();
    client.call("load", json!({ "path": copy }));
    load(client, HAKU);
    let path = folder.join("project.pmm");
    assert!(client.fail("load", json!({ "path": path })).contains("does not exist"));
    client.call("save", json!({ "path": path }));
    client.call("save", json!({}));
    assert_eq!(client.call("get_scene", json!({}))["modified"], false);
    fs::rename(&copy, &moved).unwrap();

    let error = client.fail("load", json!({ "path": path }));
    assert!(error.contains("missing_files"), "{error}");
    let skipped = client.call("load", json!({ "path": path, "missing_files": "skip" }));
    assert_eq!(skipped["models"].as_array().unwrap().len(), 1);
    let replaced = json!({ "path": path, "missing_files": { "replace": [moved] } });
    assert_eq!(client.call("load", replaced)["models"].as_array().unwrap().len(), 2);

    load(client, LEEK);
    let error = client.fail("load", json!({ "path": path }));
    assert!(error.contains("unsaved changes"), "{error}");
}

fn settings(client: &mut Client, _: &Path) {
    let before = client.call("get_scene", json!({}))["settings"].take();
    let changes = json!({
        "axes": false, "physics": "always", "fps_limit": "none", "output_size": [320, 240],
        "ground_shadow_brightness": 0.5, "edge_color": [1, 2, 3],
    });
    let after = client.call("change_settings", changes.clone());
    for (name, value) in changes.as_object().unwrap() {
        assert_eq!(&after[name], value, "{name}");
    }
    assert_eq!(client.call("change_settings", before.clone()), before);
}

fn playback(client: &mut Client, _: &Path) {
    load(client, MIKU);
    client.call("set_timeline", json!({ "first": 10, "last": 300, "playing": true }));
    let frame = client.call("get_scene", json!({}))["frame"].as_u64().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let later = client.call("get_scene", json!({}))["frame"].as_u64().unwrap();
    assert!(frame >= 10 && later > frame, "played from {frame} to {later}");
    let stopped = client.call("set_timeline", json!({ "playing": false, "frame": 3 }));
    assert_eq!((&stopped["frame"], &stopped["playback"]["playing"]), (&json!(3), &json!(false)));
}

fn picture(block: &Value) -> RgbImage {
    let png = BASE64_STANDARD.decode(block["data"].as_str().unwrap()).unwrap();
    image::load_from_memory(&png).unwrap().into_rgb8()
}

fn pictures(client: &mut Client, folder: &Path) {
    load(client, MIKU);
    client.call("change_settings", json!({ "axes": false, "output_size": [640, 360] }));
    let away = json!({ "frame": 10, "position": [500, 0, 0] });
    client.call("write_scene_keys", json!({ "camera": [away] }));
    // A selected model must not keep the camera keys from applying.
    client.call(
        "write_model_keys",
        json!({ "model": 0, "morphs": [{ "morph": "あ", "frame": 0, "weight": 1 }] }),
    );
    let blocks = client.blocks("capture", json!({ "frames": [0, 10], "max_width": 320 }));
    let teal = |picture: &RgbImage| {
        picture.pixels().filter(|pixel| pixel[2] > 100 && pixel[0] < 60).count()
    };
    let (miku, empty) = (picture(&blocks[1]), picture(&blocks[3]));
    assert_eq!(miku.dimensions(), (320, 180));
    assert!(teal(&miku) > 200, "Miku is not in the picture");
    assert_eq!(teal(&empty), 0, "the camera did not move away");

    let path = folder.join("picture.png");
    client.blocks("capture", json!({ "path": path }));
    assert_eq!(image::image_dimensions(&path).unwrap(), (640, 360));
    client.blocks("capture", json!({ "view": "window" }));
}

fn video(client: &mut Client, folder: &Path) {
    load(client, MIKU);
    client.call("change_settings", json!({ "output_size": [320, 240] }));
    let path = folder.join("video.avi");
    let error = client.fail("export_video", json!({ "path": path, "last": 9, "codec": "nope" }));
    assert!(error.contains("AVI Raw"), "{error}");
    let started =
        client.call("export_video", json!({ "path": path, "last": 60, "wait_seconds": 0 }));
    assert_eq!(started["recording"], true);
    assert!(client.fail("set_timeline", json!({ "frame": 1 })).contains("recording"));
    let deadline = Instant::now() + Duration::from_secs(30);
    while client.call("get_scene", json!({}))["recording"] == true {
        assert!(Instant::now() < deadline, "the export did not end");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(fs::metadata(&path).unwrap().len() > 61 * 320 * 240 * 3, "the video is too short");
}

/// Pastes a pose at frame 20, as someone posing by hand would.
fn pose_by_hand(client: &mut Client) {
    load(client, MIKU);
    let head =
        |frame, degrees| json!({ "bone": "頭", "frame": frame, "rotation": [degrees, 0, 0] });
    client.call("write_model_keys", json!({ "model": 0, "bones": [head(0, 15), head(20, 40)] }));
    let user = User::of(client.mmd());
    user.press(user::SELECT_ALL_BONES);
    user.press(user::COPY_POSE);
    client.call("set_timeline", json!({ "frame": 20 }));
    user.press(user::SELECT_ALL_BONES);
    user.press(user::PASTE_POSE);
    assert!(posed(client), "the pose was not pasted");
}

fn posed(client: &mut Client) -> bool {
    client.call("get_scene", json!({}))["models"][0]["unregistered_pose"] == true
}

fn unregistered_poses(client: &mut Client, _: &Path) {
    pose_by_hand(client);
    client.blocks("capture", json!({}));
    client.blocks("capture", json!({ "view": "window" }));
    load(client, LEEK);
    client.call("change_settings", json!({ "axes": false }));
    let camera = json!({ "camera": [{ "frame": 5, "distance": 20 }] });
    let delete = json!({ "model": 0, "first": 1, "operation": { "type": "delete" } });
    for (tool, arguments) in [
        ("capture", json!({ "frames": [0] })),
        ("set_timeline", json!({ "frame": 0 })),
        ("set_timeline", json!({ "playing": true })),
        ("write_scene_keys", camera.clone()),
        ("edit_keys", delete),
        ("run_command", json!({ "command": "undo", "model": 0 })),
        ("run_command", json!({ "command": "new_project" })),
    ] {
        client.fail(tool, arguments);
        assert!(posed(client), "{tool} dropped the pose");
    }
    client.call("run_command", json!({ "command": "register_pose", "model": 0 }));
    let query = json!({ "model": 0, "names": ["頭"], "first": 20 });
    let keys = client.call("read_keys", query);
    assert_eq!(keys["bones"][0]["keys"][0]["rotation"], json!([15.0, 0.0, 0.0]));
    client.call("write_scene_keys", camera);

    client.new_project();
    pose_by_hand(client);
    client.call("run_command", json!({ "command": "discard_poses" }));
    assert!(!posed(client));
}

fn failed_edits(client: &mut Client, _: &Path) {
    load(client, MIKU);
    client.call("set_timeline", json!({ "frame": 12 }));
    let near = json!({ "frame": 5, "distance": 20 });
    let lost = json!({ "frame": 6, "follow": { "model": 0, "bone": "nope" } });
    let error = client.fail("write_scene_keys", json!({ "camera": [near, lost] }));
    assert!(error.contains("no visible bone \"nope\""), "{error}");
    assert_eq!(client.call("read_keys", json!({ "first": 1 }))["total"], 0);

    let copy = json!({ "type": "copy", "to_frame": 90 });
    let copy = json!({ "model": 0, "first": 500, "last": 600, "operation": copy });
    assert!(client.fail("edit_keys", copy).contains("no keys match"));
    assert_eq!(
        client.call("get_scene", json!({}))["frame"],
        12,
        "a failed edit moved the timeline"
    );
}

fn failed_saves(client: &mut Client, folder: &Path) {
    load(client, MIKU);
    let path = folder.join("locked.pmm");
    client.call("save", json!({ "path": path }));
    let head = json!({ "bone": "頭", "frame": 5, "rotation": [15, 0, 0] });
    client.call("write_model_keys", json!({ "model": 0, "bones": [head] }));
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions.clone()).unwrap();
    let error = client.fail("save", json!({}));
    #[expect(clippy::permissions_set_readonly_false, reason = "it is a file on Windows")]
    permissions.set_readonly(false);
    fs::set_permissions(&path, permissions).unwrap();
    assert!(error.contains("did not write"), "{error}");
    assert_eq!(client.call("get_scene", json!({}))["modified"], true, "the work counts as saved");
    client.call("save", json!({}));
}

fn damaged_files(client: &mut Client, folder: &Path) {
    load(client, MIKU);
    for (name, source) in [("cut.pmd", MIKU), ("cut.vpd", "Pose/右手グー.vpd")] {
        let bytes = fs::read(sample(source)).unwrap();
        let path = folder.join(name);
        fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
        let error = client.fail("load", json!({ "path": path, "model": 0 }));
        assert!(error.contains("MMD cannot load this"), "{error}");
    }
    let path = folder.join("garbage.pmm");
    fs::write(&path, "garbage").unwrap();
    client.fail("load", json!({ "path": path, "discard_changes": true }));
    assert_eq!(client.call("get_scene", json!({}))["models"].as_array().unwrap().len(), 1);
}

/// Files that other programs write, which MMD alone misreads or crashes on.
fn unusual_files(client: &mut Client, folder: &Path) {
    load(client, MIKU);
    let pose = folder.join("compact.vpd");
    let text = "Vocaloid Pose Data file\nmiku.osm;\n1;\nBone0\n{\u{982d}\n0,0,0;\n0,0,1,0;\n}\n";
    fs::write(&pose, encoding_rs::SHIFT_JIS.encode(text).0).unwrap();
    client.call("load", json!({ "path": pose, "model": 0, "frame": 5 }));
    let keys = client.call("read_keys", json!({ "model": 0, "first": 1 }));
    assert_eq!(keys["bones"][0]["bone"], "頭");
    assert_eq!(keys["bones"][0]["keys"][0]["rotation"][2].as_f64().unwrap().abs(), 180.0);

    let camera = json!([{ "frame": 30, "distance": 20.0 }]);
    client.call("write_scene_keys", json!({ "camera": camera }));
    let path = folder.join("camera.vmd");
    client.call("save", json!({ "path": path }));
    let bytes = fs::read(&path).unwrap();
    let keys = u32::from_le_bytes(bytes[58..62].try_into().unwrap()) as usize;
    fs::write(&path, &bytes[..62 + keys * 61]).unwrap();
    client.new_project();
    client.call("load", json!({ "path": path }));
    let keys = client.call("read_keys", json!({}));
    assert_eq!(keys["light"].as_array().unwrap().len(), 1, "{keys}");
    assert_eq!(keys["camera"].as_array().unwrap().len(), 2, "{keys}");
}

/// MMD writes past the end of a full table.
fn full_key_tables(client: &mut Client, _: &Path) {
    load(client, MIKU);
    let display = |frames: std::ops::Range<u32>| -> Value {
        let keys = frames.map(|frame| json!({ "frame": frame, "visible": true }));
        json!({ "model": 0, "display": keys.collect::<Vec<_>>() })
    };
    let error = client.fail("write_model_keys", display(0..1_001));
    assert!(error.contains("room for 1000 display keys"), "{error}");
    client.call("write_model_keys", display(0..1_000));
    client.call("write_model_keys", display(500..510));
    client.fail("write_model_keys", display(1_000..1_001));
    let copy = json!({
        "model": 0, "kinds": ["display"], "first": 1, "last": 2,
        "operation": { "type": "copy", "to_frame": 2000 },
    });
    client.fail("edit_keys", copy);
    let ground = json!({ "frame": 3000, "parent": "ground" });
    client.fail("edit_model", json!({ "model": 0, "outer_parent": ground }));
    let keys = json!({ "model": 0, "kinds": ["display"], "limit": 0 });
    assert_eq!(client.call("read_keys", keys)["total"], 1_000);
}

fn input_during_a_run(client: &mut Client, _: &Path) {
    load(client, MIKU);
    let head = json!({ "bone": "頭", "frame": 5, "rotation": [15, 0, 0] });
    client.call("write_model_keys", json!({ "model": 0, "bones": [head] }));
    let user = User::of(client.mmd());
    let closing = std::thread::spawn(move || {
        // Often enough that some land while a run waits for a frame.
        (0..12).all(|_| {
            std::thread::sleep(Duration::from_millis(70));
            user.close_window();
            user.cancel_dialog()
        })
    });
    let frames: Vec<u32> = (0..16).collect();
    client.blocks("capture", json!({ "frames": frames, "max_width": 64 }));
    assert!(closing.join().unwrap(), "MMD did not ask before closing");
    client.call("get_scene", json!({}));
}

fn open_dialogs(client: &mut Client, _: &Path) {
    let user = User::of(client.mmd());
    user.choose(user::OUTPUT_SIZE);
    let error = client.fail("get_scene", json!({}));
    assert!(error.contains("waiting for someone to close"), "{error}");
    let started = Instant::now();
    client.fail("launch", json!({}));
    assert!(started.elapsed() < Duration::from_secs(5), "launch kept retrying");
    assert!(user.cancel_dialog());
    client.call("get_scene", json!({}));
}

/// A tool window does not stop MMD, but is a dialog that belongs to a busy thread.
fn open_tool_windows(client: &mut Client, _: &Path) {
    let user = User::of(client.mmd());
    user.choose(user::GROUND_SHADOW);
    client.call("get_scene", json!({}));
    let busy = std::thread::spawn(move || user.freeze(Duration::from_millis(1500)));
    std::thread::sleep(Duration::from_millis(100));
    client.call("get_scene", json!({}));
    busy.join().unwrap();
    assert!(user.cancel_dialog());
}
