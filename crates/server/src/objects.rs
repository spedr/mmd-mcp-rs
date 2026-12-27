//! Properties of models and accessories that are not timeline keys.

use anyhow::{Context, Result, ensure};
use mmd_protocol::{DialogAnswer, KeyKind, Run, Step};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::mmd::{Mmd, check_frame, editable, go_to, with_messages};
use crate::{room, scene};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditModel {
    /// Model slot, as listed by `get_scene`.
    model: u8,
    /// Whether the model receives self shadows.
    self_shadow: Option<bool>,
    /// Draws the model with additive blending.
    additive: Option<bool>,
    /// Outline thickness, 0 to 2.
    edge_thickness: Option<f32>,
    /// Position in the drawing order, from 1.
    draw_order: Option<u8>,
    /// Position in the physics and outer parent calculation order, from 1.
    calculation_order: Option<u8>,
    outer_parent: Option<OuterParent>,
}

/// Attaches a bone to another model or to the ground, from a frame on.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OuterParent {
    /// Where to write the key.
    frame: u32,
    /// One of the model's `outer_parent_bones`, as listed by `get_model`; by default the
    /// whole model.
    bone: Option<String>,
    parent: Parent,
    /// Also writes a bone key that keeps the bone where it is. Needs `bone`.
    #[serde(default)]
    keep_position: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Parent {
    /// Follows the model as usual.
    None,
    Ground,
    /// Follows a bone of another model.
    Bone {
        model: u8,
        bone: String,
    },
}

/// Moves an entry of an ordered list dialog from one position to another.
fn reorder(from: u8, to: u8, count: usize) -> Result<Vec<Step>> {
    ensure!(to >= 1 && usize::from(to) <= count, "order positions go from 1 to {count}");
    let mut steps = vec![Step::Choose(628, u32::from(from) - 1)];
    let button = if to < from { 630 } else { 631 };
    steps.extend((0..from.abs_diff(to)).map(|_| Step::Command(button)));
    Ok(steps)
}

pub(crate) fn edit_model(mmd: &mut Mmd, input: EditModel) -> Result<Value> {
    let scene = mmd.scene()?;
    let count = scene.models.len();
    let model = scene.models.iter().find(|model| model.slot == input.model);
    let model = model.with_context(|| format!("no model in slot {}", input.model))?;
    let mut run = Run { steps: vec![Step::SelectModel(Some(input.model))], ..Run::default() };
    run.steps.extend(input.self_shadow.map(|on| Step::Check(440, on)));
    run.steps.extend(input.additive.map(|on| Step::Check(441, on)));
    if let Some(thickness) = input.edge_thickness {
        ensure!((0.0..=2.0).contains(&thickness), "edge thickness goes from 0 to 2");
        run.steps.push(Step::Window(253, vec![Step::Type(646, thickness.to_string())]));
    }
    let orders = [
        (input.draw_order, model.draw_order, 288, [804, 805]),
        (input.calculation_order, model.calculation_order, 289, [810, 811]),
    ];
    for (to, from, command, templates) in orders {
        if let Some(to) = to {
            let mut steps = reorder(from, to, count)?;
            steps.push(Step::Command(632));
            run.dialogs.push(DialogAnswer { templates, steps });
            run.steps.push(Step::Command(command));
        }
    }
    if let Some(outer) = input.outer_parent {
        editable(&scene)?;
        check_frame(outer.frame)?;
        let bones = mmd.model(input.model)?.outer_parent_bones;
        // The dialog has nothing to choose then, and crashes.
        ensure!(!bones.is_empty(), "no bone of this model can have an outer parent");
        let entry = match &outer.bone {
            None => 0,
            Some(name) => {
                bones.iter().position(|bone| bone == name).with_context(|| {
                    format!("\"{name}\" cannot have an outer parent; see outer_parent_bones")
                })? + 1
            }
        };
        room::for_keys(
            mmd,
            Some(input.model),
            KeyKind::Display,
            &[(String::new(), outer.frame)].into(),
        )?;
        if let (true, Some(bone)) = (outer.keep_position, &outer.bone) {
            room::for_keys(
                mmd,
                Some(input.model),
                KeyKind::Bone,
                &[(bone.clone(), outer.frame)].into(),
            )?;
        }
        let mut steps = vec![Step::Choose(669, entry as u32)];
        match outer.parent {
            Parent::None => steps.push(Step::Choose(673, 0)),
            Parent::Ground => steps.push(Step::Choose(673, 1)),
            Parent::Bone { model, bone } => {
                let place = scene.models.iter().position(|other| other.slot == model);
                let place = place.with_context(|| format!("no model in slot {model}"))?;
                steps.push(Step::Choose(673, place as u32 + 2));
                steps.push(Step::ChooseBone(677, model, bone));
            }
        }
        steps.push(Step::Command(632));
        if outer.keep_position {
            ensure!(outer.bone.is_some(), "keep_position needs `bone`");
            steps.push(Step::Command(630));
        }
        steps.push(Step::Command(2));
        run.dialogs.push(DialogAnswer { templates: [808, 809], steps });
        // Changing the draw order may leave the camera selected.
        run.steps.extend([
            Step::SelectModel(Some(input.model)),
            go_to(outer.frame),
            Step::Command(442),
        ]);
        run.cleanup = vec![go_to(scene.frame), Step::Frames(1)];
    }
    ensure!(run.steps.len() > 1, "there is nothing to change");
    run.steps.push(Step::Frames(1));
    let outcome = mmd.run(run)?;
    let scene = mmd.scene()?;
    let model = scene.models.iter().find(|model| model.slot == input.model);
    let model = model.with_context(|| format!("no model in slot {}", input.model))?;
    Ok(with_messages(scene::show_model(model), &outcome))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditAccessory {
    /// Accessory slot, as listed by `get_scene`.
    accessory: u8,
    /// Draws the accessory with additive blending.
    additive: Option<bool>,
    /// Position in the drawing order, from 1.
    draw_order: Option<u8>,
}

pub(crate) fn edit_accessory(mmd: &mut Mmd, input: &EditAccessory) -> Result<Value> {
    let scene = mmd.scene()?;
    let item = scene.accessories.iter().find(|item| item.slot == input.accessory);
    let item = item.with_context(|| format!("no accessory in slot {}", input.accessory))?;
    let mut run = Run {
        steps: vec![Step::SelectModel(None), Step::SelectAccessory(input.accessory)],
        ..Run::default()
    };
    run.steps.extend(input.additive.map(|on| Step::Check(477, on)));
    if let Some(to) = input.draw_order {
        let mut steps = reorder(item.draw_order + 1, to, scene.accessories.len())?;
        steps.push(Step::Command(632));
        run.dialogs.push(DialogAnswer { templates: [627, 659], steps });
        run.steps.push(Step::Command(249));
    }
    ensure!(run.steps.len() > 2, "there is nothing to change");
    run.steps.push(Step::Frames(1));
    let outcome = mmd.run(run)?;
    let accessories = scene::show(&mmd.scene()?)["accessories"].take();
    Ok(with_messages(json!({ "accessories": accessories }), &outcome))
}
