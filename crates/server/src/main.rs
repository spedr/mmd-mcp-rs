//! An MCP server that drives `MikuMikuDance` 9.32 x64.

mod actions;
mod capture;
mod check;
mod files;
mod keys;
mod mmd;
mod objects;
mod process;
mod rotation;
mod scene;
mod settings;
mod vmd;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::Result;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::mmd::Mmd;

#[derive(Clone)]
struct Server {
    mmd: Arc<Mutex<Mmd>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Launch {
    /// Process ID, needed only when several MMDs are running.
    pid: Option<u32>,
}

/// Rounds floats to what MMD's panels show, so that 0.1 does not read 0.10000000149.
fn round(value: &mut Value) {
    match value {
        Value::Number(number) if number.is_f64() => {
            let rounded = number.as_f64().map(|float| (float * 1e4).round() / 1e4 + 0.0);
            *value = json!(rounded);
        }
        Value::Array(items) => items.iter_mut().for_each(round),
        Value::Object(fields) => fields.values_mut().for_each(round),
        _ => {}
    }
}

fn text(mut value: Value) -> ContentBlock {
    round(&mut value);
    ContentBlock::text(value.to_string())
}

impl Server {
    /// Runs blocking work on MMD, one tool call at a time.
    async fn with<F>(&self, work: F) -> CallToolResult
    where
        F: FnOnce(&mut Mmd) -> Result<Vec<ContentBlock>> + Send + 'static,
    {
        let mmd = Arc::clone(&self.mmd);
        let result = tokio::task::spawn_blocking(move || {
            work(&mut mmd.lock().unwrap_or_else(PoisonError::into_inner))
        });
        match result.await {
            Ok(Ok(content)) => CallToolResult::success(content),
            Ok(Err(error)) => CallToolResult::error(vec![ContentBlock::text(format!("{error:#}"))]),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(error.to_string())]),
        }
    }

    async fn answer<F>(&self, work: F) -> CallToolResult
    where
        F: FnOnce(&mut Mmd) -> Result<Value> + Send + 'static,
    {
        self.with(|mmd| Ok(vec![text(work(mmd)?)])).await
    }
}

#[tool_router]
impl Server {
    /// Starts MMD, or attaches to it if it is already running. The other tools attach
    /// on their own, so this is only needed to start MMD or to choose among several.
    #[tool(annotations(destructive_hint = false, idempotent_hint = true))]
    async fn launch(&self, Parameters(input): Parameters<Launch>) -> CallToolResult {
        self.answer(move |mmd| {
            let (pid, scene) = mmd.launch(input.pid)?;
            let mut shown = scene::show(&scene);
            shown["pid"] = json!(pid);
            Ok(shown)
        })
        .await
    }

    /// Shows the open project: models and accessories with their slots, current frame,
    /// camera, light, playback, files and settings.
    #[tool(annotations(read_only_hint = true))]
    async fn scene(&self) -> CallToolResult {
        self.answer(|mmd| Ok(scene::show(&mmd.scene()?))).await
    }

    /// Lists a model's bones, morphs, IK bones and the bones that take outer parents.
    #[tool(annotations(read_only_hint = true))]
    async fn model(&self, Parameters(input): Parameters<scene::ModelInput>) -> CallToolResult {
        self.answer(move |mmd| scene::model(mmd, &input)).await
    }

    /// Reads a model's pose at the current frame: bone offsets, rotations in degrees and
    /// final world positions, after IK and physics.
    #[tool(annotations(read_only_hint = true))]
    async fn pose(&self, Parameters(input): Parameters<scene::PoseInput>) -> CallToolResult {
        self.answer(move |mmd| scene::pose(mmd, &input)).await
    }

    /// Reads timeline keys of a model or of the scene.
    #[tool(annotations(read_only_hint = true))]
    async fn read_keys(&self, Parameters(input): Parameters<keys::ReadKeys>) -> CallToolResult {
        self.answer(|mmd| keys::read(mmd, input)).await
    }

    /// Writes any number of timeline keys at once. This is how to pose and animate
    /// models, morphs, visibility, IK, camera, light, shadow, gravity and accessories.
    /// Bone, morph and display keys count as one undo step.
    #[tool(annotations(destructive_hint = true, idempotent_hint = true))]
    async fn write_keys(&self, Parameters(input): Parameters<keys::WriteKeys>) -> CallToolResult {
        self.answer(|mmd| keys::write(mmd, input)).await
    }

    /// Deletes, copies, mirrors, transforms or retimes existing keys in bulk.
    #[tool(annotations(destructive_hint = true))]
    async fn edit_keys(&self, Parameters(input): Parameters<keys::EditKeys>) -> CallToolResult {
        self.answer(|mmd| keys::edit(mmd, input)).await
    }

    /// Loads a project, model, accessory, motion, pose, lip-sync, audio or background file.
    /// Projects, audio and backgrounds replace the open ones; motions, poses and lip-sync
    /// replace keys at the same frames.
    #[tool(annotations(destructive_hint = true))]
    async fn load(&self, Parameters(input): Parameters<files::Load>) -> CallToolResult {
        self.answer(|mmd| files::load(mmd, input)).await
    }

    /// Saves the project, a motion or a pose.
    #[tool(annotations(destructive_hint = true, idempotent_hint = true))]
    async fn save(&self, Parameters(input): Parameters<files::Save>) -> CallToolResult {
        self.answer(|mmd| files::save(mmd, input)).await
    }

    /// Moves to a frame and controls playback.
    #[tool(annotations(destructive_hint = false, idempotent_hint = true))]
    async fn timeline(&self, Parameters(input): Parameters<settings::Timeline>) -> CallToolResult {
        self.answer(move |mmd| settings::timeline(mmd, &input)).await
    }

    /// Changes display, physics and output settings, and returns all of them.
    #[tool(annotations(destructive_hint = false, idempotent_hint = true))]
    async fn settings(&self, Parameters(input): Parameters<settings::Settings>) -> CallToolResult {
        self.answer(move |mmd| settings::set(mmd, &input)).await
    }

    /// Changes a model's order, edge, blending or outer parents, or deletes the model.
    #[tool(annotations(destructive_hint = true))]
    async fn edit_model(
        &self,
        Parameters(input): Parameters<objects::EditModel>,
    ) -> CallToolResult {
        self.answer(|mmd| objects::edit_model(mmd, input)).await
    }

    /// Changes an accessory's order or blending, or deletes it. Position, scale, parent
    /// and visibility are keys; use `write_keys`.
    #[tool(annotations(destructive_hint = true))]
    async fn edit_accessory(
        &self,
        Parameters(input): Parameters<objects::EditAccessory>,
    ) -> CallToolResult {
        self.answer(move |mmd| objects::edit_accessory(mmd, &input)).await
    }

    /// Takes pictures of the rendered scene, or of the MMD window, at one or more frames.
    /// Rendering leaves the camera selected in MMD.
    #[tool(annotations(destructive_hint = false, idempotent_hint = true))]
    async fn capture(&self, Parameters(input): Parameters<capture::Capture>) -> CallToolResult {
        self.with(move |mmd| {
            let pictures = capture::capture(mmd, &input)?;
            let blocks = pictures.into_iter().flat_map(|(frame, png)| {
                [
                    ContentBlock::text(format!("frame {frame}")),
                    ContentBlock::image(BASE64_STANDARD.encode(png), "image/png"),
                ]
            });
            Ok(blocks.collect())
        })
        .await
    }

    /// Renders a range of frames to an AVI file. MMD takes no other edits meanwhile.
    #[tool(annotations(destructive_hint = true, idempotent_hint = true))]
    async fn export_video(
        &self,
        Parameters(input): Parameters<capture::ExportVideo>,
    ) -> CallToolResult {
        self.answer(move |mmd| capture::export_video(mmd, &input)).await
    }

    /// Runs one of MMD's one-shot commands, such as undo or a new project.
    #[tool(annotations(destructive_hint = true))]
    async fn action(&self, Parameters(input): Parameters<actions::Act>) -> CallToolResult {
        self.answer(move |mmd| actions::act(mmd, &input)).await
    }
}

#[expect(clippy::unused_async_trait_impl, reason = "generated by the macro")]
#[tool_handler(
    name = "mmd",
    instructions = "Drives MikuMikuDance 9.32. Start with `launch` or `scene`. Models and accessories \
                    are addressed by slot, bones and morphs by their Japanese names (see `model`). \
                    MMD runs at 30 frames per second; 1 unit is about 8 cm, Y is up, and models face -Z. \
                    Everything that changes over time is a key: write it with `write_keys`, then check \
                    the result with `capture`. Tools leave the model or camera they worked on selected."
)]
impl ServerHandler for Server {}

/// Usage: `mmd-mcp [path to MikuMikuDance.exe]`. The path is needed to start MMD, not
/// to attach to a running one.
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let exe = std::env::args_os().nth(1).map(PathBuf::from);
    let server = Server { mmd: Arc::new(Mutex::new(Mmd::new(exe))) };
    server.serve(rmcp::transport::stdio()).await?.waiting().await?;
    Ok(())
}
