//! Reading and writing timeline keys.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use anyhow::{Context, Result, anyhow, bail, ensure};
use mmd_protocol::{
    AccessoryKey, AccessoryState, Bone, BoneKey, Camera, CameraKey, DialogAnswer, DisplayKey,
    Gravity, GravityKey, KeyKind, KeyQuery, Keys, Light, LightKey, MorphKey, Run, ShadowKey, Step,
    Track,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::mmd::{Mmd, check_frame, editable, go_to, with_messages};
use crate::process::temporary;
use crate::room;
use crate::rotation;
use crate::vmd::{CAMERA_NAME, Motion, key_name};

const DEFAULT_CURVE: [u8; 4] = [20, 20, 107, 107];
const DEFAULT_LIMIT: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Bone,
    Morph,
    /// Model visibility and IK switches.
    Display,
    Camera,
    Light,
    Shadow,
    Gravity,
    Accessory,
}

impl From<Kind> for KeyKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Bone => Self::Bone,
            Kind::Morph => Self::Morph,
            Kind::Display => Self::Display,
            Kind::Camera => Self::Camera,
            Kind::Light => Self::Light,
            Kind::Shadow => Self::Shadow,
            Kind::Gravity => Self::Gravity,
            Kind::Accessory => Self::Accessory,
        }
    }
}

/// Which timeline keys to use.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Selection {
    /// Model slot. Without it, the keys of the scene are used.
    pub(crate) model: Option<u8>,
    /// Kinds of key: bone, morph and display with `model`, the others without. All of them
    /// by default.
    pub(crate) kinds: Option<Vec<Kind>>,
    /// Only bones or morphs with these Japanese names; needs `model`.
    pub(crate) names: Option<Vec<String>>,
    /// Only keys of the accessory in this slot.
    pub(crate) accessory: Option<u8>,
    /// First frame, 0 by default.
    pub(crate) first: Option<u32>,
    /// Last frame, inclusive; the end of the timeline by default.
    pub(crate) last: Option<u32>,
}

impl Selection {
    pub(crate) fn query(self) -> Result<KeyQuery> {
        let kinds = self.kinds.unwrap_or_else(|| match self.model {
            Some(_) if self.names.is_some() => vec![Kind::Bone, Kind::Morph],
            Some(_) => vec![Kind::Bone, Kind::Morph, Kind::Display],
            None if self.accessory.is_some() => vec![Kind::Accessory],
            None => {
                vec![Kind::Camera, Kind::Light, Kind::Shadow, Kind::Gravity, Kind::Accessory]
            }
        });
        for kind in &kinds {
            let of_model = matches!(kind, Kind::Bone | Kind::Morph | Kind::Display);
            ensure!(
                of_model == self.model.is_some(),
                "bone, morph and display keys need `model`; the other kinds exclude it"
            );
        }
        ensure!(
            self.names.is_none()
                || kinds.iter().all(|kind| matches!(kind, Kind::Bone | Kind::Morph)),
            "`names` selects bone and morph keys only"
        );
        ensure!(
            self.accessory.is_none() || kinds.iter().all(|kind| matches!(kind, Kind::Accessory)),
            "`accessory` selects accessory keys only"
        );
        Ok(KeyQuery {
            model: self.model,
            kinds: kinds.into_iter().map(Into::into).collect(),
            names: self.names,
            accessory: self.accessory,
            first: self.first.unwrap_or(0),
            last: self.last.unwrap_or(u32::MAX),
        })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadKeys {
    #[serde(flatten)]
    selection: Selection,
    /// Most keys to return, 100 by default. The counts always cover all that match.
    limit: Option<usize>,
}

/// Takes from `keys` while the shared limit lasts.
fn take<K>(keys: Vec<K>, left: &mut usize, show: impl Fn(K) -> Value) -> Value {
    let count = keys.len().min(*left);
    *left -= count;
    keys.into_iter().take(count).map(show).collect()
}

fn show_curves(shown: &mut Value, curves: &[[u8; 4]]) {
    // One curve stands for all channels, as in the input.
    let same = curves.iter().all(|curve| *curve == curves[0]);
    let curves = if same { &curves[..1] } else { curves };
    if curves != [DEFAULT_CURVE] {
        shown["curves"] = json!(curves);
    }
}

pub(crate) fn follow(target: Option<&(u8, String)>) -> Value {
    target.map_or(Value::Null, |(model, bone)| json!({ "model": model, "bone": bone }))
}

fn show_bones(
    tracks: Vec<Track<BoneKey>>,
    named: bool,
    left: &mut usize,
    total: &mut usize,
) -> Vec<Value> {
    let mut bones = Vec::new();
    for track in tracks {
        // Every bone has a key at frame 0; the untouched ones are noise.
        let untouched = |key: &BoneKey| {
            key.frame == 0 && key.position == [0.0; 3] && key.rotation == [0.0, 0.0, 0.0, 1.0]
        };
        if !named && track.keys.iter().all(untouched) {
            continue;
        }
        let count = track.keys.len();
        *total += count;
        let shown = take(track.keys, left, |key| {
            let rotation = rotation::to_degrees(key.rotation);
            let mut shown =
                json!({ "frame": key.frame, "position": key.position, "rotation": rotation });
            if !key.physics {
                shown["physics"] = json!(false);
            }
            show_curves(&mut shown, &key.curves);
            shown
        });
        bones.push(json!({ "bone": track.name, "count": count, "keys": shown }));
    }
    bones
}

pub(crate) fn read(mmd: &mut Mmd, input: ReadKeys) -> Result<Value> {
    let named = input.selection.names.is_some();
    let keys = mmd.keys(input.selection.query()?)?;
    let mut left = input.limit.unwrap_or(DEFAULT_LIMIT);
    let limit = left;
    let mut total = 0;
    let mut result = Map::new();

    let bones = show_bones(keys.bones, named, &mut left, &mut total);
    let mut morphs = Vec::new();
    for track in keys.morphs {
        if !named && track.keys.iter().all(|key| key.frame == 0 && key.weight == 0.0) {
            continue;
        }
        let count = track.keys.len();
        total += count;
        let shown = take(track.keys, &mut left, |key| json!([key.frame, key.weight]));
        morphs.push(json!({ "morph": track.name, "count": count, "keys": shown }));
    }
    if !bones.is_empty() {
        result.insert("bones".into(), bones.into());
    }
    if !morphs.is_empty() {
        result.insert("morphs".into(), morphs.into());
    }
    let mut add = |name: &str, count: usize, shown: Value| {
        if count > 0 {
            total += count;
            result.insert(name.to_owned(), shown);
        }
    };
    add("display", keys.display.len(), {
        take(keys.display, &mut left, |key| {
            let off: Vec<_> = key.ik.iter().filter(|ik| !ik.enabled).map(|ik| &ik.name).collect();
            json!({ "frame": key.frame, "visible": key.visible, "ik_off": off })
        })
    });
    add("camera", keys.camera.len(), {
        take(keys.camera, &mut left, |key| {
            let mut shown = show_camera(&key.camera);
            shown["frame"] = json!(key.frame);
            show_curves(&mut shown, &key.curves);
            shown
        })
    });
    add("light", keys.light.len(), {
        take(
            keys.light,
            &mut left,
            |LightKey { frame, light }| json!({ "frame": frame, "color": light.color, "direction": light.direction }),
        )
    });
    add("shadow", keys.shadow.len(), {
        take(
            keys.shadow,
            &mut left,
            |key| json!({ "frame": key.frame, "mode": key.mode, "distance": key.distance }),
        )
    });
    add("gravity", keys.gravity.len(), {
        take(keys.gravity, &mut left, |key| {
            let mut shown = show_gravity(&key.gravity);
            shown["frame"] = json!(key.frame);
            shown
        })
    });
    let mut accessories = Vec::new();
    for track in keys.accessories {
        let count = track.keys.len();
        total += count;
        let shown = take(track.keys, &mut left, |key| {
            let mut shown = show_accessory(&key.state);
            shown["frame"] = json!(key.frame);
            shown
        });
        accessories.push(json!({ "accessory": track.name, "count": count, "keys": shown }));
    }
    if !accessories.is_empty() {
        result.insert("accessories".into(), accessories.into());
    }
    result.insert("total".into(), json!(total));
    if left == 0 && total > limit {
        result.insert("note".into(), json!("limit reached; narrow the selection or raise limit"));
    }
    Ok(result.into())
}

pub(crate) fn show_camera(camera: &Camera) -> Value {
    json!({
        "position": camera.position,
        "rotation": camera.rotation,
        "distance": camera.distance,
        "fov": camera.fov,
        "perspective": camera.perspective,
        "follow": follow(camera.follow.as_ref()),
    })
}

pub(crate) fn show_gravity(gravity: &Gravity) -> Value {
    json!({
        "acceleration": gravity.acceleration,
        "direction": gravity.direction,
        "noise": gravity.noise,
    })
}

pub(crate) fn show_accessory(state: &AccessoryState) -> Value {
    json!({
        "position": state.position,
        "rotation": state.rotation,
        "scale": state.scale,
        "opacity": state.opacity,
        "visible": state.visible,
        "shadow": state.shadow,
        "parent": follow(state.parent.as_ref()),
    })
}

/// A bone of a model.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Attachment {
    model: u8,
    bone: String,
}

/// Tells a missing field from an explicit null.
#[expect(clippy::option_option, reason = "distinguishes missing from null")]
fn nullable<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::deserialize(input).map(Some)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct WriteModelKeys {
    /// Model slot, as listed by `get_scene`.
    model: u8,
    #[serde(default)]
    bones: Vec<BoneInput>,
    #[serde(default)]
    morphs: Vec<MorphInput>,
    /// Visibility and IK switches.
    #[serde(default)]
    display: Vec<DisplayInput>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[derive(Default)]
pub(crate) struct WriteSceneKeys {
    camera: Vec<CameraInput>,
    light: Vec<LightInput>,
    /// Self shadows.
    shadow: Vec<ShadowInput>,
    /// Gravity of the physics.
    gravity: Vec<GravityInput>,
    accessories: Vec<AccessoryInput>,
}

/// Interpolation from the previous key, as control points `[x1, y1, x2, y2]` in
/// 0..=127. Pass one for all channels, or one per channel.
type CurveInput = Option<Vec<[u8; 4]>>;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BoneInput {
    /// Japanese name, exactly as `get_model` lists it.
    bone: String,
    frame: u32,
    /// Offset [x, y, z] from the rest position. Most bones only rotate; the center and IK
    /// bones also move.
    position: Option<[f32; 3]>,
    /// Degrees [x, y, z], as in MMD's bone panel.
    rotation: Option<[f32; 3]>,
    /// How to blend from the previous key: Bézier control points [x1, y1, x2, y2], 0 to
    /// 127. Pass one for everything, or four for X, Y, Z and rotation. [20, 20, 107, 107]
    /// is linear and the default; [64, 0, 64, 127] eases in and out.
    curves: CurveInput,
    /// False makes a physics bone follow this key instead of physics.
    physics: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MorphInput {
    /// Japanese name, exactly as `get_model` lists it.
    morph: String,
    frame: u32,
    /// 0 to 1.
    weight: f32,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DisplayInput {
    frame: u32,
    /// Whether the model is drawn.
    visible: Option<bool>,
    /// Turns IK on or off by IK bone, such as {"右足ＩＫ": false}.
    ik: Option<BTreeMap<String, bool>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CameraInput {
    frame: u32,
    /// The point [x, y, z] to look at. With `follow`, the camera's own offset from the bone
    /// along the view axes: [0, 0, -20] looks at it from 20 units away.
    position: Option<[f32; 3]>,
    /// Degrees [x, y, z] to turn around that point. Positive X looks down from above.
    rotation: Option<[f32; 3]>,
    /// Distance from the point, 45 in a new project. Not with `follow`.
    distance: Option<f32>,
    /// Vertical field of view in whole degrees, 1 to 125; 30 in a new project.
    #[schemars(range(min = 1, max = 125))]
    fov: Option<u8>,
    perspective: Option<bool>,
    /// The bone to follow, or null to stop following.
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(extend("x-null-matters" = true))]
    #[expect(clippy::option_option, reason = "distinguishes missing from null")]
    follow: Option<Option<Attachment>>,
    /// How to blend from the previous key: Bézier control points [x1, y1, x2, y2], 0 to
    /// 127. Pass one for everything, or six for X, Y, Z, rotation, distance and field of
    /// view. [20, 20, 107, 107] is linear and the default.
    curves: CurveInput,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct LightInput {
    frame: u32,
    /// [red, green, blue], 0 to 255; 154 each in a new project.
    color: Option<[f32; 3]>,
    /// Direction [x, y, z] in which the light travels, each -1 to 1.
    direction: Option<[f32; 3]>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ShadowInput {
    frame: u32,
    /// 0 turns self shadows off; 1 and 2 are MMD's two modes.
    #[schemars(range(min = 0, max = 2))]
    mode: Option<u8>,
    /// Shadow range, 0 to 9999.
    distance: Option<f32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GravityInput {
    frame: u32,
    /// 9.8 in a new project.
    acceleration: Option<f32>,
    /// Direction [x, y, z] of the pull, each -1 to 1.
    direction: Option<[f32; 3]>,
    /// Noise amount, or null for none.
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(extend("x-null-matters" = true))]
    #[expect(clippy::option_option, reason = "distinguishes missing from null")]
    noise: Option<Option<u32>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AccessoryInput {
    /// Accessory slot, as listed by `get_scene`.
    accessory: u8,
    frame: u32,
    /// Offset [x, y, z] from the parent. MMD keeps 7 characters of each number here, such
    /// as -1234.6.
    position: Option<[f32; 3]>,
    /// Degrees [x, y, z].
    rotation: Option<[f32; 3]>,
    scale: Option<f32>,
    /// 0 to 1.
    opacity: Option<f32>,
    visible: Option<bool>,
    /// Whether it casts a shadow.
    shadow: Option<bool>,
    /// The bone to attach to, or null for the ground.
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(extend("x-null-matters" = true))]
    #[expect(clippy::option_option, reason = "distinguishes missing from null")]
    parent: Option<Option<Attachment>>,
}

trait Framed: Clone {
    fn frame(&self) -> u32;
}

macro_rules! framed {
    ($($key:ty),*) => {
        $(impl Framed for $key {
            fn frame(&self) -> u32 {
                self.frame
            }
        })*
    };
}
framed!(BoneKey, DisplayKey, CameraKey, LightKey, ShadowKey, GravityKey, AccessoryKey);

/// The key in effect at `frame`: the one there, or the last one before it.
fn base<K: Framed>(keys: &[K], frame: u32) -> Result<K> {
    check_frame(frame)?;
    let end = keys.partition_point(|key| key.frame() <= frame);
    keys[..end].last().cloned().context("the timeline has no first key")
}

fn put<K: Framed>(keys: &mut Vec<K>, key: K) {
    match keys.binary_search_by_key(&key.frame(), Framed::frame) {
        Ok(index) => keys[index] = key,
        Err(index) => keys.insert(index, key),
    }
}

fn curves<const N: usize>(input: CurveInput, kept: Option<[[u8; 4]; N]>) -> Result<[[u8; 4]; N]> {
    let Some(input) = input else { return Ok(kept.unwrap_or([DEFAULT_CURVE; N])) };
    ensure!(input.iter().flatten().all(|&point| point <= 127), "curve points go from 0 to 127");
    match <[[u8; 4]; N]>::try_from(input) {
        Ok(curves) => Ok(curves),
        Err(input) if input.len() == 1 => Ok([input[0]; N]),
        Err(input) => bail!("expected 1 or {N} curves, not {}", input.len()),
    }
}

/// Writes a number in the 7 characters that MMD reads from the accessory panel.
fn short(value: f32) -> Result<String> {
    let exact = value.to_string();
    let mut rounded = (0..=5).rev().map(|digits| format!("{value:.digits$}"));
    let text = if exact.len() <= 7 { Some(exact) } else { rounded.find(|text| text.len() <= 7) };
    text.with_context(|| format!("{value} has more than the 7 characters that MMD takes"))
}

fn finite(values: &[f32]) -> Result<()> {
    ensure!(values.iter().all(|value| value.is_finite()), "numbers must be finite");
    Ok(())
}

fn everything(model: Option<u8>, kinds: Vec<KeyKind>, names: Option<Vec<String>>) -> KeyQuery {
    KeyQuery { model, kinds, names, accessory: None, first: 0, last: u32::MAX }
}

pub(crate) fn write_model(mmd: &mut Mmd, input: WriteModelKeys) -> Result<Value> {
    let WriteModelKeys { model, bones, morphs, display } = input;
    let written = json!({ "bones": bones.len(), "morphs": morphs.len(), "display": display.len() });
    let now = mmd.scene()?;
    editable(&now)?;
    let motion = model_motion(mmd, model, bones, morphs, display)?;
    write(mmd, now.frame, Some(model), &motion, Vec::new())?;
    Ok(json!({ "written": written }))
}

pub(crate) fn write_scene(mmd: &mut Mmd, input: WriteSceneKeys) -> Result<Value> {
    let WriteSceneKeys { camera, light, shadow, gravity, accessories } = input;
    let written = json!({
        "camera": camera.len(), "light": light.len(), "shadow": shadow.len(),
        "gravity": gravity.len(), "accessories": accessories.len(),
    });
    let now = mmd.scene()?;
    editable(&now)?;
    let follows = camera.iter().filter_map(|key| key.follow.as_ref());
    let parents = accessories.iter().filter_map(|key| key.parent.as_ref());
    check_attachments(mmd, follows.chain(parents).flatten())?;
    let (motion, mut after) = scene_motion(mmd, camera, light, shadow)?;
    after.extend(gravity_steps(mmd, gravity)?);
    after.extend(accessory_steps(mmd, accessories)?);
    write(mmd, now.frame, None, &motion, after)?;
    Ok(json!({ "written": written }))
}

/// Loads `motion` onto a model or the scene, and then runs `after`.
fn write(
    mmd: &mut Mmd,
    frame: u32,
    slot: Option<u8>,
    motion: &Motion,
    after: Vec<Step>,
) -> Result<()> {
    ensure!(!(motion.is_empty() && after.is_empty()), "there are no keys to write");
    for (kind, keys) in motion.places() {
        room::for_keys(mmd, slot, kind, &keys)?;
    }
    // MMD inserts motion files at the current frame, so load them at frame 0.
    let mut run = Run {
        steps: vec![go_to(0), Step::SelectModel(slot)],
        cleanup: vec![go_to(frame), Step::Frames(1)],
        ..Run::default()
    };
    let file = temporary("vmd");
    if !motion.is_empty() {
        fs::write(&file, motion.encode()?)?;
        run.files.push(file.to_string_lossy().into_owned());
        run.steps.push(Step::Command(209));
    }
    run.steps.extend(after);
    let result = mmd.run(run);
    if !motion.is_empty() {
        fs::remove_file(file)?;
    }
    // MMD only asks about the model name in the file, which is the server's own.
    result.context("some of the keys may have been written")?;
    Ok(())
}

/// Checks that MMD can attach to these bones, before anything is written.
fn check_attachments<'a>(
    mmd: &mut Mmd,
    targets: impl Iterator<Item = &'a Attachment>,
) -> Result<()> {
    let mut bones: BTreeMap<u8, BTreeSet<&str>> = BTreeMap::new();
    for target in targets {
        bones.entry(target.model).or_default().insert(&target.bone);
    }
    for (slot, names) in bones {
        let model = mmd.model(slot)?;
        for name in names {
            // MMD's lists leave these kinds out.
            let listed = |bone: &Bone| bone.name == name && !matches!(bone.kind, 7 | 9..);
            ensure!(
                model.bones.iter().any(listed),
                "model {slot} has no visible bone \"{name}\"; see get_model"
            );
        }
    }
    Ok(())
}

fn model_motion(
    mmd: &mut Mmd,
    slot: u8,
    bones: Vec<BoneInput>,
    morphs: Vec<MorphInput>,
    display: Vec<DisplayInput>,
) -> Result<Motion> {
    if bones.is_empty() && morphs.is_empty() && display.is_empty() {
        return Ok(Motion::default());
    }
    let info = mmd.model(slot)?;
    let known: Vec<&str> = info.bones.iter().map(|bone| bone.name.as_str()).collect();
    for key in &bones {
        check_name(&key.bone, &known, "bone")?;
    }
    let known: Vec<&str> = info.morphs.iter().map(|morph| morph.name.as_str()).collect();
    for key in &morphs {
        check_name(&key.morph, &known, "morph")?;
    }

    let names = bones.iter().map(|key| key.bone.clone()).collect();
    let existing =
        mmd.keys(everything(Some(slot), vec![KeyKind::Bone, KeyKind::Display], Some(names)))?;
    let mut timelines: BTreeMap<String, Vec<BoneKey>> =
        existing.bones.into_iter().map(|track| (track.name, track.keys)).collect();
    let mut new: BTreeMap<String, Vec<BoneKey>> = BTreeMap::new();
    for input in bones {
        let timeline = timelines.get_mut(&input.bone).context("the bone has no timeline")?;
        let old = base(timeline, input.frame)?;
        let replaced = old.frame == input.frame;
        let key = BoneKey {
            frame: input.frame,
            position: input.position.unwrap_or(old.position),
            rotation: input.rotation.map_or(old.rotation, rotation::from_degrees),
            physics: input.physics.unwrap_or(old.physics),
            curves: curves(input.curves, replaced.then_some(old.curves))?,
        };
        finite(&key.position)?;
        finite(&key.rotation)?;
        put(timeline, key.clone());
        put(new.entry(input.bone).or_default(), key);
    }
    let mut weights: BTreeMap<String, Vec<MorphKey>> = BTreeMap::new();
    for MorphInput { morph, frame, weight } in morphs {
        finite(&[weight])?;
        check_frame(frame)?;
        weights.entry(morph).or_default().push(MorphKey { frame, weight });
    }
    let mut timeline = existing.display;
    let mut switches = Vec::new();
    for input in display {
        let mut key = base(&timeline, input.frame)?;
        key.frame = input.frame;
        key.visible = input.visible.unwrap_or(key.visible);
        for (name, enabled) in input.ik.unwrap_or_default() {
            let ik = key.ik.iter_mut().find(|ik| ik.name == name);
            ik.with_context(|| format!("the model has no IK bone \"{name}\""))?.enabled = enabled;
        }
        put(&mut timeline, key.clone());
        put(&mut switches, key);
    }
    Ok(Motion {
        name: info.name,
        bones: new.into_iter().map(|(name, keys)| Track { name, keys }).collect(),
        morphs: weights.into_iter().map(|(name, keys)| Track { name, keys }).collect(),
        display: switches,
        ..Motion::default()
    })
}

/// Checks that MMD will find `name`, and nothing else, from a motion file.
fn check_name(name: &str, known: &[&str], what: &str) -> Result<()> {
    let first = known
        .iter()
        .find(|known| key_name(known) == key_name(name))
        .filter(|_| known.contains(&name))
        .ok_or_else(|| anyhow!("the model has no {what} \"{name}\"; see get_model"))?;
    ensure!(
        *first == name,
        "MMD matches keys by 15 bytes and would take \"{name}\" for \"{first}\""
    );
    Ok(())
}

fn scene_motion(
    mmd: &mut Mmd,
    camera: Vec<CameraInput>,
    light: Vec<LightInput>,
    shadow: Vec<ShadowInput>,
) -> Result<(Motion, Vec<Step>)> {
    if camera.is_empty() && light.is_empty() && shadow.is_empty() {
        return Ok((Motion::default(), Vec::new()));
    }
    let kinds = vec![KeyKind::Camera, KeyKind::Light, KeyKind::Shadow];
    let mut old: Keys = mmd.keys(everything(None, kinds, None))?;
    let mut motion = Motion { name: CAMERA_NAME.into(), ..Motion::default() };
    for input in camera {
        let key = base(&old.camera, input.frame)?;
        let replaced = key.frame == input.frame;
        let view = key.camera;
        let key = CameraKey {
            frame: input.frame,
            camera: Camera {
                distance: input.distance.unwrap_or(view.distance),
                position: input.position.unwrap_or(view.position),
                rotation: input.rotation.unwrap_or(view.rotation),
                fov: input.fov.map_or(view.fov, f32::from),
                perspective: input.perspective.unwrap_or(view.perspective),
                follow: match input.follow {
                    Some(target) => target.map(|target| (target.model, target.bone)),
                    None => view.follow,
                },
            },
            curves: curves(input.curves, replaced.then_some(key.curves))?,
        };
        ensure!(
            key.camera.follow.is_none() || input.distance.is_none(),
            "with `follow`, set the distance as a negative position Z"
        );
        ensure!((1.0..=125.0).contains(&key.camera.fov), "fov goes from 1 to 125");
        finite(&[key.camera.distance])?;
        finite(&key.camera.position)?;
        finite(&key.camera.rotation)?;
        put(&mut old.camera, key.clone());
        put(&mut motion.camera, key);
    }
    for input in light {
        let key = base(&old.light, input.frame)?;
        let light = Light {
            color: input.color.unwrap_or(key.light.color),
            direction: input.direction.unwrap_or(key.light.direction),
        };
        ensure!(light.color.iter().all(|c| (0.0..=255.0).contains(c)), "colors go from 0 to 255");
        ensure!(
            light.direction.iter().all(|axis| (-1.0..=1.0).contains(axis)),
            "light directions go from -1 to 1"
        );
        let key = LightKey { frame: input.frame, light };
        put(&mut old.light, key.clone());
        put(&mut motion.light, key);
    }
    for input in shadow {
        let mut key = base(&old.shadow, input.frame)?;
        key.frame = input.frame;
        key.mode = input.mode.unwrap_or(key.mode);
        key.distance = input.distance.unwrap_or(key.distance);
        ensure!(key.mode <= 2, "shadow modes are 0, 1 and 2");
        ensure!((0.0..=9999.0).contains(&key.distance), "shadow distances go from 0 to 9999");
        put(&mut old.shadow, key.clone());
        put(&mut motion.shadow, key);
    }
    let follow = motion.camera.iter().filter_map(|key| {
        let (model, bone) = key.camera.follow.clone()?;
        Some(Step::FollowBone(key.frame, model, bone))
    });
    let follow = follow.collect();
    Ok((motion, follow))
}

fn gravity_steps(mmd: &mut Mmd, inputs: Vec<GravityInput>) -> Result<Vec<Step>> {
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let mut timeline = mmd.keys(everything(None, vec![KeyKind::Gravity], None))?.gravity;
    let mut steps = Vec::new();
    for input in inputs {
        let GravityKey { gravity: old, .. } = base(&timeline, input.frame)?;
        let gravity = Gravity {
            acceleration: input.acceleration.unwrap_or(old.acceleration),
            direction: input.direction.unwrap_or(old.direction),
            noise: input.noise.unwrap_or(old.noise),
        };
        finite(&[gravity.acceleration])?;
        ensure!(
            gravity.direction.iter().all(|axis| (-1.0..=1.0).contains(axis)),
            "gravity directions go from -1 to 1"
        );
        let [x, y, z] = gravity.direction.map(|axis| axis.to_string());
        let mut dialog = vec![
            Step::Type(709, gravity.acceleration.to_string()),
            Step::Type(710, x),
            Step::Type(711, y),
            Step::Type(712, z),
            Step::Check(731, gravity.noise.is_some()),
        ];
        dialog.extend(gravity.noise.map(|noise| Step::Type(713, noise.to_string())));
        dialog.push(Step::Command(1));
        steps.extend([go_to(input.frame), Step::Window(266, dialog)]);
        put(&mut timeline, GravityKey { frame: input.frame, gravity });
    }
    Ok(steps)
}

fn accessory_steps(mmd: &mut Mmd, inputs: Vec<AccessoryInput>) -> Result<Vec<Step>> {
    let mut timelines: BTreeMap<u8, Vec<AccessoryKey>> = BTreeMap::new();
    let mut steps = Vec::new();
    for input in inputs {
        let slot = input.accessory;
        let timeline = match timelines.entry(slot) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let query = KeyQuery {
                    accessory: Some(slot),
                    ..everything(None, vec![KeyKind::Accessory], None)
                };
                let track = mmd.keys(query)?.accessories.into_iter().next();
                entry.insert(track.with_context(|| format!("no accessory in slot {slot}"))?.keys)
            }
        };
        let old = base(timeline, input.frame)?.state;
        let state = AccessoryState {
            position: input.position.unwrap_or(old.position),
            rotation: input.rotation.unwrap_or(old.rotation),
            scale: input.scale.unwrap_or(old.scale),
            opacity: input.opacity.unwrap_or(old.opacity),
            visible: input.visible.unwrap_or(old.visible),
            shadow: input.shadow.unwrap_or(old.shadow),
            parent: match input.parent {
                Some(target) => target.map(|target| (target.model, target.bone)),
                None => old.parent,
            },
        };
        finite(&state.position)?;
        finite(&state.rotation)?;
        finite(&[state.scale, state.opacity])?;
        steps.extend([go_to(input.frame), Step::SelectAccessory(slot)]);
        match &state.parent {
            Some((model, bone)) => steps.extend([
                Step::ChooseModel(474, *model),
                Step::ChooseBone(475, *model, bone.clone()),
            ]),
            None => steps.push(Step::Choose(474, 0)),
        }
        let numbers = state.position.iter().chain(&state.rotation);
        let numbers = numbers.chain([&state.scale, &state.opacity]);
        for (id, &value) in (478..).zip(numbers) {
            steps.push(Step::Type(id, short(value)?));
        }
        steps.extend([
            Step::Check(476, state.visible),
            Step::Check(486, state.shadow),
            Step::Command(487),
        ]);
        put(timeline, AccessoryKey { frame: input.frame, state });
    }
    Ok(steps)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditKeys {
    #[serde(flatten)]
    selection: Selection,
    operation: Operation,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", tag = "type", deny_unknown_fields)]
enum Operation {
    /// Keys at frame 0 return to their defaults instead.
    Delete,
    /// Copies the keys.
    Copy {
        /// Where the first of the selected keys goes; the rest keep their distance from it.
        to_frame: u32,
        /// Swaps left and right bones. Bone and morph keys only.
        #[serde(default)]
        mirrored: bool,
        /// Slot of another model to copy to; the same one by default.
        to_model: Option<u8>,
    },
    /// Multiplies the values of bone or camera keys, then adds an offset. Needs `kinds` to
    /// be just `["bone"]` or `["camera"]`.
    Transform {
        #[serde(default = "ones")]
        position_scale: [f32; 3],
        #[serde(default)]
        position_offset: [f32; 3],
        #[serde(default = "ones")]
        rotation_scale: [f32; 3],
        /// Degrees.
        #[serde(default)]
        rotation_offset: [f32; 3],
        /// Camera keys only.
        #[serde(default = "one")]
        distance_scale: f32,
        #[serde(default)]
        distance_offset: f32,
        #[serde(default = "one")]
        fov_scale: f32,
        #[serde(default)]
        fov_offset: f32,
    },
    /// Multiplies morph weights, then adds an offset. Needs `kinds` to be `["morph"]`.
    ScaleMorphs {
        #[serde(default = "one")]
        scale: f32,
        #[serde(default)]
        offset: f32,
    },
    /// Stretches or shrinks the time between `first` and `last`. Needs both and `model`,
    /// and moves all bones or morphs, so `names` is not allowed.
    ScaleTime {
        /// 2 makes the motion twice as long.
        factor: f32,
    },
    /// Lets keys of physics bones follow physics or override it. Needs `kinds` to be
    /// `["bone"]`.
    SetPhysics { enabled: bool },
}

const fn one() -> f32 {
    1.0
}

const fn ones() -> [f32; 3] {
    [1.0; 3]
}

fn answer(templates: [u16; 2], values: impl IntoIterator<Item = f32>) -> DialogAnswer {
    let mut steps: Vec<Step> =
        (686..).zip(values).map(|(id, value)| Step::Type(id, value.to_string())).collect();
    steps.push(Step::Command(1));
    DialogAnswer { templates, steps }
}

pub(crate) fn edit(mmd: &mut Mmd, input: EditKeys) -> Result<Value> {
    let query = input.selection.query()?;
    let model = query.model;
    let kinds = query.kinds.clone();
    let only = |kind: KeyKind| -> Result<()> {
        ensure!(kinds == [kind], "this operation needs `kinds` to be only {kind:?}");
        Ok(())
    };
    let named = query.names.is_some();
    let scene = mmd.scene()?;
    editable(&scene)?;
    let mut run = Run {
        steps: vec![Step::SelectModel(model)],
        cleanup: vec![go_to(scene.frame), Step::Frames(1)],
        ..Run::default()
    };
    let (first, last) = (query.first, query.last);
    let selection = query.clone();
    run.steps.push(Step::SelectKeys(query));
    match input.operation {
        Operation::Delete => run.steps.push(Step::Command(423)),
        Operation::Copy { to_frame, mirrored, to_model } => {
            run.steps.push(Step::Command(420));
            if let Some(to_model) = to_model {
                ensure!(model.is_some(), "scene keys cannot be pasted into a model");
                mmd.model(to_model)?;
                run.steps.push(Step::SelectModel(Some(to_model)));
            }
            check_frame(to_frame)?;
            for kind in selection.kinds.clone() {
                let copied = mmd.count(KeyQuery { kinds: vec![kind], ..selection.clone() })?;
                room::for_more(mmd, to_model.or(model), kind, copied)?;
            }
            run.steps.extend([go_to(to_frame), Step::Command(if mirrored { 422 } else { 421 })]);
        }
        Operation::Transform {
            position_scale,
            position_offset,
            rotation_scale,
            rotation_offset,
            distance_scale,
            distance_offset,
            fov_scale,
            fov_offset,
        } => {
            let scales = position_scale.into_iter().chain(rotation_scale);
            let offsets = position_offset.into_iter().chain(rotation_offset);
            let mut values: Vec<f32> =
                scales.zip(offsets).flat_map(|(scale, offset)| [scale, offset]).collect();
            if model.is_some() {
                only(KeyKind::Bone)?;
                run.steps.push(Step::Command(251));
                run.dialogs.push(answer([636, 660], values));
            } else {
                only(KeyKind::Camera)?;
                values.extend([distance_scale, distance_offset, fov_scale, fov_offset]);
                run.steps.push(Step::Command(242));
                run.dialogs.push(answer([623, 657], values));
            }
        }
        Operation::ScaleMorphs { scale, offset } => {
            only(KeyKind::Morph)?;
            run.steps.push(Step::Command(252));
            run.dialogs.push(answer([643, 661], [scale, offset]));
        }
        Operation::ScaleTime { factor } => {
            ensure!(last != u32::MAX && first < last, "scale_time needs `first` and `last`");
            ensure!(factor.is_finite() && factor > 0.0, "factor must be positive");
            ensure!(model.is_some() && !named, "scale_time needs `model` and excludes `names`");
            let checks =
                [KeyKind::Bone, KeyKind::Morph, KeyKind::Display].map(|kind| kinds.contains(&kind));
            run.steps.push(Step::Command(424));
            let mut steps = vec![
                Step::Type(686, first.to_string()),
                Step::Type(687, last.to_string()),
                Step::Type(605, factor.to_string()),
            ];
            steps.extend((688..).zip(checks).map(|(id, on)| Step::Check(id, on)));
            steps.push(Step::Command(1));
            run.dialogs.push(DialogAnswer { templates: [606, 652], steps });
        }
        Operation::SetPhysics { enabled } => {
            only(KeyKind::Bone)?;
            run.steps.push(Step::Command(275));
            run.dialogs.push(DialogAnswer {
                templates: [812, 813],
                steps: vec![Step::Choose(669, u32::from(!enabled)), Step::Command(1)],
            });
        }
    }
    let outcome = mmd.run(run)?;
    Ok(with_messages(json!({ "keys": outcome.selected_keys }), &outcome))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn query(input: Value) -> Result<KeyQuery> {
        serde_json::from_value::<ReadKeys>(input)?.selection.query()
    }

    #[test]
    fn selections_never_reach_further_than_asked() {
        assert_eq!(query(json!({ "accessory": 0 })).unwrap().kinds, [KeyKind::Accessory]);
        assert_eq!(
            query(json!({ "model": 0, "names": ["頭"] })).unwrap().kinds,
            [KeyKind::Bone, KeyKind::Morph]
        );
        for refused in [
            json!({ "model": 0, "name": ["頭"] }),
            json!({ "names": ["頭"] }),
            json!({ "model": 0, "names": ["頭"], "kinds": ["display"] }),
            json!({ "accessory": 0, "kinds": ["camera"] }),
            json!({ "model": 0, "kinds": ["camera"] }),
        ] {
            assert!(query(refused.clone()).is_err(), "{refused}");
        }
    }

    #[test]
    fn accessory_values_are_rounded_to_fit() {
        assert_eq!(short(-1234.5678).unwrap(), "-1234.6");
        assert_eq!(short(0.123_456_78).unwrap(), "0.12346");
        assert_eq!(short(1.5).unwrap(), "1.5");
        assert_eq!(short(1_234_567.0).unwrap(), "1234567");
        assert!(short(-1_234_567.0).is_err());
    }

    #[test]
    fn misspelled_operations_are_refused() {
        let edit = |operation| {
            serde_json::from_value::<EditKeys>(json!({ "model": 0, "operation": operation }))
        };
        assert!(edit(json!({ "type": "transform", "position_scale": [1, 1, 1] })).is_ok());
        assert!(edit(json!({ "type": "transform", "scale": [1, 1, 1] })).is_err());
    }

    #[test]
    fn names_that_mmd_would_confuse_are_refused() {
        // Both start with the same 15 bytes in Shift-JIS.
        let known = ["あいうえおかきく", "あいうえおかきけ", "頭"];
        assert!(check_name("頭", &known, "bone").is_ok());
        assert!(check_name(known[0], &known, "bone").is_ok());
        assert!(check_name(known[1], &known, "bone").is_err());
        assert!(check_name("首", &known, "bone").is_err());
    }
}
