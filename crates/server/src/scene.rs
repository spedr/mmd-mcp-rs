//! What the read tools show.

use anyhow::{Result, ensure};
use mmd_protocol::{ModelSummary, Scene};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::keys::{show_accessory, show_camera, show_gravity};
use crate::mmd::Mmd;
use crate::{rotation, settings};

/// The type of bones that MMD does not show, such as twist helpers.
const HIDDEN: u8 = 7;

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
pub(crate) struct GetModel {
    /// Model slot, as listed by `get_scene`.
    model: u8,
    /// Only names that contain this text, such as "腕" for the arms. Prefer Japanese: many
    /// models have placeholders for English names.
    query: Option<String>,
}

pub(crate) fn model(mmd: &mut Mmd, input: &GetModel) -> Result<Value> {
    let model = mmd.model(input.model)?;
    let query = input.query.as_deref().unwrap_or_default().to_lowercase();
    let asked = |names: [&str; 2]| names.iter().any(|name| name.to_lowercase().contains(&query));
    let bones: Vec<Value> = model
        .bones
        .iter()
        .filter(|bone| bone.kind != HIDDEN && asked([&bone.name, &bone.name_en]))
        .map(|bone| json!([bone.name, bone.name_en]))
        .collect();
    let panels = ["", "brow", "eye", "mouth", "other"];
    let morphs: Vec<Value> = model
        .morphs
        .iter()
        .filter(|morph| asked([&morph.name, &morph.name_en]))
        .filter_map(|morph| {
            let panel = panels.get(usize::from(morph.panel)).filter(|panel| !panel.is_empty())?;
            Some(json!([morph.name, morph.name_en, panel, morph.weight]))
        })
        .collect();
    let ik: Vec<Value> = model
        .ik
        .iter()
        .filter(|ik| asked([&ik.name, ""]))
        .map(|ik| json!([ik.name, ik.enabled]))
        .collect();
    let parents = model.outer_parent_bones.iter().filter(|name| asked([name, ""]));
    Ok(json!({
        "name": model.name,
        "bones": bones,
        "morphs": morphs,
        "ik": ik,
        "outer_parent_bones": parents.collect::<Vec<_>>(),
    }))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct GetPose {
    /// Model slot, as listed by `get_scene`.
    model: u8,
    /// Japanese names of the bones to return; by default all that are moved or rotated.
    bones: Option<Vec<String>>,
}

pub(crate) fn pose(mmd: &mut Mmd, input: &GetPose) -> Result<Value> {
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
