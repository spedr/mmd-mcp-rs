//! One-shot commands of MMD's menus and buttons.

use anyhow::{Context, Result, ensure};
use mmd_protocol::{DialogAnswer, KeyKind, Run, Step};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::mmd::{Mmd, check_frame, editable, go_to, with_messages};
use crate::{files, room};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunCommand {
    command: Command,
    /// Model slot. Required for commands on a model.
    model: Option<u8>,
    /// Accessory slot, for `delete_accessory`.
    accessory: Option<u8>,
    /// For the commands that insert or remove a frame.
    frame: Option<u32>,
    /// Frames to move keys by, for `shift_lip_keys`. Negative is earlier.
    shift: Option<i32>,
    /// Distance [x, y, z] to move by, for `offset_motion`.
    offset: Option<[f32; 3]>,
    /// For `new_project`: drop unsaved changes.
    #[serde(default)]
    discard_changes: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Command {
    /// Undoes the last change to bone keys of `model`. Morph, display and scene keys have no
    /// undo, so this would take back an older change to the bones.
    Undo,
    /// Redoes what was last undone on `model`.
    Redo,
    /// Closes the project and starts an empty one.
    NewProject,
    /// Removes `model` and its keys. Cannot be undone.
    DeleteModel,
    /// Removes `accessory` and its keys. Cannot be undone.
    DeleteAccessory,
    /// Writes keys at the current frame for what the user changed in the pose of `model`.
    RegisterPose,
    /// Drops all changes to poses on screen that have no key.
    DiscardPoses,
    /// Moves physics bodies back to their bones.
    ResetPhysics,
    /// Reads textures again after they changed on disk.
    ReloadTextures,
    /// Inserts an empty frame at `frame`: the bone keys of `model` from there on, or the
    /// camera keys without `model`, move one frame later.
    InsertFrame,
    /// Removes `frame`: the keys that `insert_frame` moves later move one frame earlier.
    RemoveFrame,
    /// Like `insert_frame`, for morph keys of `model`, or light keys without `model`.
    InsertMorphFrame,
    /// Like `remove_frame`, for morph keys of `model`, or light keys without `model`.
    RemoveMorphFrame,
    /// Deletes keys of `model` that repeat both of their neighbors.
    DeleteUnusedKeys,
    /// Deletes the mouth morph keys of `model`.
    DeleteLipKeys,
    /// Deletes the eye morph keys of `model`.
    DeleteEyeKeys,
    /// Deletes the brow morph keys of `model`.
    DeleteBrowKeys,
    /// Moves all mouth morph keys of `model` in time by `shift`.
    ShiftLipKeys,
    /// Moves the whole motion of `model` by `offset`, through its center and IK bones.
    OffsetMotion,
}

impl Command {
    fn step(self, current_frame: u32) -> Step {
        let id = match self {
            // Going to a frame drops them, even if it is the current one.
            Self::DiscardPoses => return go_to(current_frame),
            Self::Undo => 400,
            Self::Redo => 401,
            Self::NewProject => 204,
            Self::DeleteModel => 437,
            Self::DeleteAccessory => 473,
            Self::RegisterPose => 500,
            Self::ResetPhysics => 268,
            Self::ReloadTextures => 278,
            Self::InsertFrame => 255,
            Self::RemoveFrame => 256,
            Self::InsertMorphFrame => 257,
            Self::RemoveMorphFrame => 258,
            Self::DeleteUnusedKeys => 222,
            Self::DeleteLipKeys => 226,
            Self::DeleteEyeKeys => 228,
            Self::DeleteBrowKeys => 231,
            Self::ShiftLipKeys => 225,
            Self::OffsetMotion => 219,
        };
        Step::Command(id)
    }

    const fn takes_frame(self) -> bool {
        matches!(
            self,
            Self::InsertFrame | Self::RemoveFrame | Self::InsertMorphFrame | Self::RemoveMorphFrame
        )
    }

    /// Whether the command acts on the whole scene, so that a model makes no sense.
    const fn of_scene(self) -> bool {
        matches!(
            self,
            Self::NewProject
                | Self::DeleteAccessory
                | Self::DiscardPoses
                | Self::ResetPhysics
                | Self::ReloadTextures
        )
    }

    const fn keeps_poses(self) -> bool {
        self.of_scene() || matches!(self, Self::DeleteModel | Self::RegisterPose)
    }
}

impl RunCommand {
    /// Checks that the command gets the parameters it needs, and no others.
    fn check(&self) -> Result<()> {
        let command = self.command;
        let needs = |name: &str, given: bool, needed: bool| {
            ensure!(given || !needed, "this command needs `{name}`");
            ensure!(!given || needed, "this command does not take `{name}`");
            Ok(())
        };
        if !command.takes_frame() {
            needs("model", self.model.is_some(), !command.of_scene())?;
        }
        needs("frame", self.frame.is_some(), command.takes_frame())?;
        needs("accessory", self.accessory.is_some(), command == Command::DeleteAccessory)?;
        needs("shift", self.shift.is_some(), command == Command::ShiftLipKeys)?;
        needs("offset", self.offset.is_some(), command == Command::OffsetMotion)?;
        ensure!(
            !self.discard_changes || command == Command::NewProject,
            "this command does not take `discard_changes`"
        );
        Ok(())
    }
}

fn dialog(templates: [u16; 2], mut steps: Vec<Step>) -> DialogAnswer {
    steps.push(Step::Command(1));
    DialogAnswer { templates, steps }
}

pub(crate) fn run(mmd: &mut Mmd, input: &RunCommand) -> Result<Value> {
    input.check()?;
    let scene = mmd.scene()?;
    let mut run = Run { cleanup: vec![Step::Frames(1)], ..Run::default() };
    if input.command == Command::NewProject {
        files::unsaved(&scene, input.discard_changes)?;
    } else if !input.command.keeps_poses() {
        editable(&scene)?;
    }
    if !input.command.of_scene() {
        run.steps.push(Step::SelectModel(input.model));
    }
    if let Some(slot) = input.accessory {
        run.steps.extend([Step::SelectModel(None), Step::SelectAccessory(slot)]);
    }
    if let (Command::RegisterPose, Some(slot)) = (input.command, input.model) {
        let changed = mmd.pose(slot)?.into_iter().filter(|bone| bone.unregistered);
        let keys = changed.map(|bone| (bone.name, scene.frame)).collect();
        room::for_keys(mmd, input.model, KeyKind::Bone, &keys)?;
        // Select the bones the pose changed.
        run.steps.push(Step::Command(501));
    }
    if let Some(shift) = input.shift {
        run.dialogs.push(dialog([615, 655], vec![Step::Type(616, shift.to_string())]));
    }
    if let Some(offset) = input.offset {
        ensure!(offset.iter().all(|axis| axis.is_finite()), "offsets must be finite");
        let edits = (601..).zip(offset).map(|(id, axis)| Step::Type(id, axis.to_string()));
        run.dialogs.push(dialog([600, 651], edits.collect()));
    }
    if let Some(frame) = input.frame {
        check_frame(frame)?;
        run.steps.push(go_to(frame));
        run.cleanup.insert(0, go_to(scene.frame));
    }
    run.steps.push(input.command.step(scene.frame));
    let outcome = mmd.run(run).context("the command failed")?;
    Ok(with_messages(json!({ "done": true }), &outcome))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_refuse_parameters_they_would_ignore() {
        let check = |input| serde_json::from_value::<RunCommand>(input)?.check();
        for accepted in [
            json!({ "command": "undo", "model": 0 }),
            json!({ "command": "insert_frame", "frame": 5 }),
            json!({ "command": "insert_frame", "frame": 5, "model": 0 }),
            json!({ "command": "new_project", "discard_changes": true }),
        ] {
            assert!(check(accepted.clone()).is_ok(), "{accepted}");
        }
        for refused in [
            json!({ "command": "undo" }),
            json!({ "command": "undo", "model": 0, "frame": 5 }),
            json!({ "command": "delete_accessory", "model": 0 }),
            json!({ "command": "reset_physics", "model": 0 }),
            json!({ "command": "undo", "model": 0, "discard_changes": true }),
        ] {
            assert!(check(refused.clone()).is_err(), "{refused}");
        }
    }
}
