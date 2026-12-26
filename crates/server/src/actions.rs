//! One-shot commands of MMD's menus and buttons.

use anyhow::{Context, Result, ensure};
use mmd_protocol::{DialogAnswer, Run, Step};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::files;
use crate::mmd::{Mmd, check_frame, editable, go_to, with_messages};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Act {
    /// Model slot, for actions on a model.
    model: Option<u8>,
    action: Action,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", tag = "type", deny_unknown_fields)]
enum Action {
    /// Closes the project and starts an empty one.
    NewProject {
        /// Drop unsaved changes.
        #[serde(default)]
        discard_changes: bool,
    },
    /// Undoes the last edit of `model`. MMD has no undo for scene keys.
    Undo,
    Redo,
    /// Writes keys at the current frame for the changes to the pose of `model`.
    RegisterPose,
    /// Moves physics bodies back to their bones.
    ResetPhysics,
    /// Reads the textures again after they changed on disk.
    ReloadTextures,
    /// Deletes keys of `model` that repeat both of their neighbors.
    DeleteUnusedKeys,
    /// Inserts an empty frame, moving later bone or camera keys back.
    InsertFrame {
        frame: u32,
    },
    /// Removes a frame, moving later bone or camera keys forward.
    RemoveFrame {
        frame: u32,
    },
    /// Like `insert_frame`, for morphs or lights.
    InsertMorphFrame {
        frame: u32,
    },
    /// Like `remove_frame`, for morphs or lights.
    RemoveMorphFrame {
        frame: u32,
    },
    DeleteLipKeys,
    DeleteEyeKeys,
    DeleteBrowKeys,
    /// Moves all mouth morph keys by a number of frames.
    ShiftLipKeys {
        frames: i32,
    },
    /// Moves the whole motion of `model` by adding to its center and IK bones.
    OffsetMotion {
        offset: [f32; 3],
    },
}

pub(crate) fn act(mmd: &mut Mmd, input: &Act) -> Result<Value> {
    let mut run = Run { steps: vec![Step::SelectModel(input.model)], ..Run::default() };
    let model = || input.model.context("this action needs `model`, a model slot").map(|_| ());
    let mut at = None;
    let command = match input.action {
        Action::NewProject { discard_changes } => {
            files::unsaved(&mmd.scene()?, discard_changes)?;
            run.steps = Vec::new();
            204
        }
        Action::Undo => {
            model()?;
            400
        }
        Action::Redo => {
            model()?;
            401
        }
        Action::RegisterPose => {
            model()?;
            // Select the bones the pose changed.
            run.steps.push(Step::Command(501));
            500
        }
        Action::ResetPhysics => 268,
        Action::ReloadTextures => 278,
        Action::DeleteUnusedKeys => {
            model()?;
            222
        }
        Action::InsertFrame { frame } => {
            at = Some(frame);
            255
        }
        Action::RemoveFrame { frame } => {
            at = Some(frame);
            256
        }
        Action::InsertMorphFrame { frame } => {
            at = Some(frame);
            257
        }
        Action::RemoveMorphFrame { frame } => {
            at = Some(frame);
            258
        }
        Action::DeleteLipKeys => {
            model()?;
            226
        }
        Action::DeleteEyeKeys => {
            model()?;
            228
        }
        Action::DeleteBrowKeys => {
            model()?;
            231
        }
        Action::ShiftLipKeys { frames } => {
            model()?;
            run.dialogs.push(DialogAnswer {
                templates: [615, 655],
                steps: vec![Step::Type(616, frames.to_string()), Step::Command(1)],
            });
            225
        }
        Action::OffsetMotion { offset } => {
            model()?;
            ensure!(offset.iter().all(|axis| axis.is_finite()), "offsets must be finite");
            let edits = (601..).zip(offset).map(|(id, axis)| Step::Type(id, axis.to_string()));
            run.dialogs.push(DialogAnswer {
                templates: [600, 651],
                steps: edits.chain([Step::Command(1)]).collect(),
            });
            219
        }
    };
    let scene = mmd.scene()?;
    let keeps_poses = matches!(
        input.action,
        Action::NewProject { .. }
            | Action::RegisterPose
            | Action::ResetPhysics
            | Action::ReloadTextures
    );
    if !keeps_poses {
        editable(&scene)?;
    }
    if let Some(at) = at {
        check_frame(at)?;
        run.steps.push(go_to(at));
        run.cleanup.push(go_to(scene.frame));
    }
    run.steps.push(Step::Command(command));
    run.cleanup.push(Step::Frames(1));
    let outcome = mmd.run(run)?;
    Ok(with_messages(json!({ "done": true }), &outcome))
}
