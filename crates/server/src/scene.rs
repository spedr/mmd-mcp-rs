//! What the read tools show.

use anyhow::{Result, ensure};
use mmd_protocol::{ModelSummary, Scene};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::keys::{show_accessory, show_camera, show_gravity};
use crate::mmd::Mmd;
use crate::{rotation, settings};

pub(crate) fn show_model(model: &ModelSummary) -> Value {
    let mut shown = json!({
        "slot": model.slot,
        "name": model.name,
        "name_en": model.name_en,
        "path": model.path,
        "visible": model.visible,
        "bones": model.bones,
        "morphs": model.morphs,
        "last_frame": model.last_frame,
        "draw_order": model.draw_order,
        "calculation_order": model.calculation_order,
    });
    if model.unregistered {
        shown["unregistered_pose"] = json!(true);
    }
    shown
}

pub(crate) fn show(scene: &Scene) -> Value {
    let accessories: Vec<Value> = scene
        .accessories
        .iter()
        .map(|item| {
            let mut shown = show_accessory(&item.state);
            shown["slot"] = json!(item.slot);
            shown["name"] = json!(item.name);
            shown["path"] = json!(item.path);
            shown["draw_order"] = json!(item.draw_order + 1);
            shown["additive"] = json!(item.additive);
            shown
        })
        .collect();
    json!({
        "project": scene.project,
        "modified": scene.modified,
        "recording": scene.recording,
        "frame": scene.frame,
        "playback": scene.playback,
        "selected_model": scene.selected_model,
        "models": scene.models.iter().map(show_model).collect::<Vec<_>>(),
        "accessories": accessories,
        "camera": show_camera(&scene.camera),
        "light": scene.light,
        "gravity": show_gravity(&scene.gravity),
        "audio": scene.audio,
        "background_image": scene.background_image,
        "background_video": scene.background_video,
        "settings": settings::show(scene),
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelInput {
    /// Model slot, as listed by scene.
    model: u8,
}

pub(crate) fn model(mmd: &mut Mmd, input: &ModelInput) -> Result<Value> {
    let model = mmd.model(input.model)?;
    let bones: Vec<Value> = model
        .bones
        .iter()
        .map(|bone| match bone.kind {
            7 => json!([bone.name, bone.name_en, "hidden"]),
            _ => json!([bone.name, bone.name_en]),
        })
        .collect();
    let panels = ["", "brow", "eye", "mouth", "other"];
    let morphs: Vec<Value> = model
        .morphs
        .iter()
        .filter_map(|morph| {
            let panel = panels.get(usize::from(morph.panel)).filter(|panel| !panel.is_empty())?;
            Some(json!([morph.name, morph.name_en, panel, morph.weight]))
        })
        .collect();
    let ik: Vec<Value> = model.ik.iter().map(|ik| json!([ik.name, ik.enabled])).collect();
    Ok(json!({
        "name": model.name,
        "bones [name, english]": bones,
        "morphs [name, english, panel, current weight]": morphs,
        "ik [bone, enabled]": ik,
        "outer_parent_bones": model.outer_parent_bones,
    }))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PoseInput {
    /// Model slot, as listed by scene.
    model: u8,
    /// Japanese bone names; by default every bone that is moved or rotated.
    bones: Option<Vec<String>>,
}

pub(crate) fn pose(mmd: &mut Mmd, input: &PoseInput) -> Result<Value> {
    let mut pose = mmd.pose(input.model)?;
    match &input.bones {
        Some(names) => {
            for name in names {
                ensure!(
                    pose.iter().any(|bone| bone.name == *name),
                    "the model has no bone \"{name}\""
                );
            }
            pose.retain(|bone| names.contains(&bone.name));
        }
        None => {
            pose.retain(|bone| bone.position != [0.0; 3] || bone.rotation != [0.0, 0.0, 0.0, 1.0]);
        }
    }
    let bones: Vec<Value> = pose
        .into_iter()
        .map(|bone| {
            let rotation = rotation::to_degrees(bone.rotation);
            let mut shown = json!({
                "bone": bone.name,
                "position": bone.position,
                "rotation": rotation,
                "world": bone.world,
            });
            if bone.unregistered {
                shown["unregistered"] = json!(true);
            }
            shown
        })
        .collect();
    Ok(json!({ "frame": mmd.scene()?.frame, "bones": bones }))
}
