//! Loading and saving files.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf, absolute};

use anyhow::{Context, Result, bail, ensure};
use mmd_protocol::{DialogAnswer, KeyKind, KeyQuery, Outcome, Run, Scene, Step};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::check::check;
use crate::mmd::{Mmd, check_frame, editable, go_to, with_messages};
use crate::process::temporary;
use crate::room::{self, Places};
use crate::scene;
use crate::vmd::{CAMERA_NAME, Contents, key_name};
use crate::vpd::Pose;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Load {
    /// The file to load. The extension decides what happens: .pmm opens a project;
    /// .pmx and .pmd add a model; .x and .vac add an accessory; .vmd adds motion;
    /// .vpd registers a pose at `frame`; .vsq adds lip-sync; .wav sets the audio;
    /// .bmp, .jpg and .png set the background picture; .avi the background video.
    path: PathBuf,
    /// Slot of the model to load a motion, pose or lip-sync onto.
    model: Option<u8>,
    /// Frame at which a motion or pose starts, 0 by default.
    #[serde(default)]
    frame: u32,
    /// For projects: drop unsaved changes to the open one.
    #[serde(default)]
    discard_changes: bool,
    /// For projects: what to do about models and accessories that are missing.
    #[serde(default)]
    missing_files: MissingFiles,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum MissingFiles {
    /// Report the problem. MMD closes the open project before it finds out.
    #[default]
    Fail,
    /// Open the project without the missing models. MMD cannot skip accessories.
    Skip,
    /// Use these files instead, in the order in which the project needs them.
    Replace(Vec<PathBuf>),
}

pub(crate) fn extension(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase()
}

/// MMD has its own working directory, so it needs absolute paths.
fn existing(path: &Path) -> Result<String> {
    ensure!(path.is_file(), "{} does not exist", path.display());
    Ok(absolute(path)?.to_string_lossy().into_owned())
}

/// Checks a path that MMD is about to write, since its own prompt is bypassed.
pub(crate) fn output(path: &Path, overwrite: bool) -> Result<PathBuf> {
    let path = absolute(path)?;
    let folder = path.parent().context("the path has no folder")?;
    ensure!(folder.is_dir(), "the folder {} does not exist", folder.display());
    ensure!(
        overwrite || !path.exists(),
        "{} already exists; pass overwrite to replace it",
        path.display()
    );
    Ok(path)
}

pub(crate) fn unsaved(scene: &Scene, discard: bool) -> Result<()> {
    ensure!(
        discard || !scene.modified && scene.models.iter().all(|model| !model.unregistered),
        "the open project has unsaved changes; save it or pass discard_changes"
    );
    Ok(())
}

/// Whether a complete motion file was made for the camera rather than for a model.
fn is_camera_motion(bytes: &[u8]) -> bool {
    bytes[30..50].starts_with(&encoding_rs::SHIFT_JIS.encode(CAMERA_NAME).0)
}

pub(crate) fn load(mmd: &mut Mmd, input: Load) -> Result<Value> {
    let file = existing(&input.path)?;
    let need_model = || input.model.context("this kind of file needs `model`, a model slot");
    let load = |command| vec![Step::Command(command), Step::Frames(1)];
    let mut run = Run { files: vec![file.clone()], ..Run::default() };
    let extension = extension(&input.path);
    let bytes = fs::read(&file)?;
    check(&extension, &bytes)?;
    let before = mmd.scene()?;
    if matches!(extension.as_str(), "vmd" | "vpd" | "vsq") {
        editable(&before)?;
        check_frame(input.frame)?;
    }
    run.steps = match extension.as_str() {
        "pmm" => return open(mmd, run, &before, &file, input),
        "pmx" | "pmd" => load(435),
        "x" | "vac" => [vec![Step::SelectModel(None)], load(472)].concat(),
        "vmd" => {
            let slot = if is_camera_motion(&bytes) { None } else { Some(need_model()?) };
            vec![Step::SelectModel(slot), go_to(input.frame), Step::Command(209), Step::Frames(1)]
        }
        "vpd" => vec![
            Step::SelectModel(Some(need_model()?)),
            go_to(input.frame),
            Step::Command(202),
            // Select the bones the pose changed, and register them.
            Step::Command(501),
            Step::Command(500),
            Step::Frames(1),
        ],
        "vsq" => [vec![Step::SelectModel(Some(need_model()?))], load(224)].concat(),
        "wav" => load(206),
        "bmp" | "jpg" | "jpeg" | "png" | "tga" | "dds" => load(232),
        "avi" => load(213),
        _ => bail!("MMD cannot load \".{extension}\" files"),
    };
    if matches!(extension.as_str(), "vmd" | "vpd") {
        run.cleanup = vec![go_to(before.frame), Step::Frames(1)];
    }
    let copy = match extension.as_str() {
        "vmd" => motion(mmd, &bytes, input.model, input.frame)?,
        "vpd" => Some(pose(mmd, &bytes, need_model()?, input.frame)?),
        _ => None,
    };
    let outcome = if let Some(copy) = copy {
        let path = temporary(&extension);
        fs::write(&path, copy)?;
        run.files = vec![path.to_string_lossy().into_owned()];
        let outcome = mmd.run(run);
        fs::remove_file(path)?;
        outcome?
    } else {
        mmd.run(run)?
    };
    let after = mmd.scene()?;
    let mut result = json!({ "messages": outcome.messages });
    match extension.as_str() {
        "pmx" | "pmd" => {
            let old: Vec<u8> = before.models.iter().map(|model| model.slot).collect();
            let model = after.models.iter().find(|model| !old.contains(&model.slot));
            result["model"] = scene::show_model(model.with_context(|| refused(&outcome))?);
        }
        "x" | "vac" => {
            let old: Vec<u8> = before.accessories.iter().map(|item| item.slot).collect();
            let item = after.accessories.iter().find(|item| !old.contains(&item.slot));
            let item = item.with_context(|| refused(&outcome))?;
            result["accessory"] = json!({ "slot": item.slot, "name": item.name });
        }
        "vmd" | "vpd" | "vsq" => {
            let failed = outcome.messages.iter().any(|message| message.contains("error!!"));
            ensure!(!failed, refused(&outcome));
            result["last_frame"] =
                json!(after.models.iter().map(|model| model.last_frame).max().unwrap_or(0));
        }
        "wav" => ensure!(after.audio == file, refused(&outcome)),
        "avi" => ensure!(after.background_video == file, refused(&outcome)),
        _ => ensure!(after.background_image == file, refused(&outcome)),
    }
    Ok(result)
}

/// Checks a motion against the model or scene it is for. Returns what MMD should load
/// instead of the file, if it cannot load the file itself.
fn motion(mmd: &mut Mmd, bytes: &[u8], model: Option<u8>, start: u32) -> Result<Option<Vec<u8>>> {
    let file = Contents::read(bytes)?;
    check_frame(file.last_frame().saturating_add(start))?;
    let at = |frames: &[u32]| frames.iter().map(|frame| (String::new(), frame + start)).collect();
    let repaired = file.repaired(bytes)?;
    if is_camera_motion(bytes) {
        room::for_keys(mmd, None, KeyKind::Camera, &at(&file.camera))?;
        room::for_keys(mmd, None, KeyKind::Light, &at(&file.light))?;
        room::for_keys(mmd, None, KeyKind::Shadow, &at(&file.shadow))?;
        return Ok(repaired);
    }
    let slot = model.context("a model motion needs `model`")?;
    let model = mmd.model(slot)?;
    let known = |names: Vec<String>, keys: Vec<(Vec<u8>, u32)>| -> Places {
        let names: HashMap<_, _> =
            names.into_iter().rev().map(|name| (key_name(&name), name)).collect();
        let place = |(name, frame)| Some((names.get(&name)?.clone(), frame + start));
        keys.into_iter().filter_map(place).collect()
    };
    let named = file.bones.len() + file.morphs.len();
    let display = at(&file.display);
    let bones = known(model.bones.into_iter().map(|bone| bone.name).collect(), file.bones);
    let morphs = known(model.morphs.into_iter().map(|morph| morph.name).collect(), file.morphs);
    ensure!(
        named == 0 || !bones.is_empty() || !morphs.is_empty(),
        "the model has none of the bones and morphs of this motion"
    );
    room::for_keys(mmd, Some(slot), KeyKind::Bone, &bones)?;
    room::for_keys(mmd, Some(slot), KeyKind::Morph, &morphs)?;
    room::for_keys(mmd, Some(slot), KeyKind::Display, &display)?;
    Ok(repaired)
}

/// Rewrites a pose for MMD, with the bones that the model has.
fn pose(mmd: &mut Mmd, bytes: &[u8], slot: u8, frame: u32) -> Result<Vec<u8>> {
    let mut pose = Pose::read(bytes)?;
    let known: HashSet<String> = mmd.model(slot)?.bones.into_iter().map(|bone| bone.name).collect();
    pose.bones.retain(|(name, _)| known.contains(name));
    ensure!(
        !pose.bones.is_empty(),
        "the model has none of the bones of this pose; pose files must be in Shift-JIS"
    );
    let keys = pose.bones.iter().map(|(name, _)| (name.clone(), frame)).collect();
    room::for_keys(mmd, Some(slot), KeyKind::Bone, &keys)?;
    pose.encode()
}

fn refused(outcome: &Outcome) -> String {
    format!("MMD did not load the file: {}", outcome.messages.join(" / "))
}

fn open(mmd: &mut Mmd, mut run: Run, before: &Scene, file: &str, input: Load) -> Result<Value> {
    unsaved(before, input.discard_changes)?;
    let mut missing = |button| {
        run.dialogs = vec![
            DialogAnswer { templates: [814, 815], steps: vec![Step::Command(button)] },
            // A replacement with different bones or morphs: adapt the project to it.
            DialogAnswer { templates: [816, 817], steps: vec![Step::Command(687)] },
        ];
    };
    match input.missing_files {
        MissingFiles::Fail => {}
        MissingFiles::Skip => missing(688),
        MissingFiles::Replace(paths) => {
            missing(687);
            for path in paths {
                run.files.push(existing(&path)?);
            }
        }
    }
    run.steps = vec![Step::Command(205), Step::Frames(2)];
    let outcome = mmd.run(run).context(
        "the project did not open, and MMD closed the previous one; if a file is missing, set \
         missing_files",
    )?;
    let scene = mmd.scene()?;
    ensure!(scene.project == file, refused(&outcome));
    Ok(with_messages(scene::show(&scene), &outcome))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Save {
    /// Where to save. The extension decides what is saved: .pmm the project, .vmd
    /// the motion of `model` or of the camera and light, .vpd the pose of `model`
    /// at the current frame. Without a path, saves the open project in place.
    path: Option<PathBuf>,
    /// Slot of the model whose motion or pose to save.
    model: Option<u8>,
    /// Replace an existing file.
    #[serde(default)]
    overwrite: bool,
}

pub(crate) fn save(mmd: &mut Mmd, input: Save) -> Result<Value> {
    let scene = mmd.scene()?;
    let (path, steps) = match input.path {
        None => {
            ensure!(!scene.project.is_empty(), "the project has no file yet; pass a path");
            (PathBuf::from(&scene.project), vec![Step::Command(207)])
        }
        Some(path) => {
            let path = output(&path, input.overwrite)?;
            let steps = save_as(&extension(&path), input.model)?;
            (path, steps)
        }
    };
    let modified = || fs::metadata(&path).and_then(|file| file.modified()).ok();
    let before = modified();
    let files = vec![path.to_string_lossy().into_owned()];
    let outcome = mmd.run(Run { steps, files, ..Run::default() })?;
    let after = modified();
    if after.is_none() || after == before {
        // MMD considers a project saved even when it could not write the file.
        if scene.modified {
            mmd.steps(vec![Step::MarkModified])?;
        }
        bail!("MMD did not write {}: {}", path.display(), outcome.messages.join(" / "));
    }
    Ok(with_messages(json!({ "saved": path }), &outcome))
}

fn save_as(extension: &str, model: Option<u8>) -> Result<Vec<Step>> {
    Ok(match extension {
        "pmm" => vec![Step::Command(208)],
        "vmd" => {
            let kinds = match model {
                Some(_) => vec![KeyKind::Bone, KeyKind::Morph, KeyKind::Display],
                None => vec![KeyKind::Camera, KeyKind::Light, KeyKind::Shadow],
            };
            let query =
                KeyQuery { model, kinds, names: None, accessory: None, first: 0, last: u32::MAX };
            // MMD saves the selected keys.
            vec![Step::SelectModel(model), Step::SelectKeys(query), Step::Command(210)]
        }
        "vpd" => vec![
            Step::SelectModel(Some(model.context("a pose needs `model`, a model slot")?)),
            // MMD saves the selected bones.
            Step::Command(494),
            Step::Command(203),
        ],
        _ => bail!("save writes .pmm, .vmd and .vpd files; use capture for pictures"),
    })
}
