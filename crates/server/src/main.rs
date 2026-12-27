//! An MCP server that drives `MikuMikuDance` 9.32 x64.

mod capture;
mod check;
mod commands;
mod files;
mod keys;
mod mmd;
mod objects;
mod process;
mod room;
mod rotation;
mod scene;
mod schema;
mod settings;
mod vmd;
mod vpd;
mod vsq;

use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use anyhow::Result;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use rmcp::handler::server::router::tool::ToolRouter;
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
    /// Process ID of the MMD to use. Needed only when several are running.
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
    /// Starts MMD, or attaches to it if it is already running, and returns the same as
    /// `get_scene`. The other tools attach on their own but never start MMD.
    #[tool(annotations(
        title = "Start or attach to MMD",
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn launch(&self, Parameters(input): Parameters<Launch>) -> CallToolResult {
        self.answer(move |mmd| {
            let (pid, scene) = mmd.launch(input.pid)?;
            let mut shown = scene::show(&scene);
            shown["pid"] = json!(pid);
            Ok(shown)
        })
        .await
    }

    /// Returns the state of the open project: models and accessories with their slots,
    /// the current frame, camera, light, gravity, playback, files, settings and whether
    /// there are unsaved changes. To see the scene, use `capture`.
    #[tool(annotations(title = "Get the scene", read_only_hint = true, open_world_hint = false))]
    async fn get_scene(&self) -> CallToolResult {
        self.answer(|mmd| Ok(scene::show(&mmd.scene()?))).await
    }

    /// Returns the names that the other tools take for one model: bones as [name, English
    /// name], morphs as [name, English name, panel, current weight], IK bones as [name,
    /// enabled], and the bones that can have an outer parent. Large models have hundreds,
    /// so pass `query` when you know what you are looking for.
    #[tool(annotations(
        title = "Get a model's names",
        read_only_hint = true,
        open_world_hint = false
    ))]
    async fn get_model(&self, Parameters(input): Parameters<scene::GetModel>) -> CallToolResult {
        self.answer(move |mmd| scene::model(mmd, &input)).await
    }

    /// Returns a model's pose at the current frame, after IK and physics: for each bone its
    /// offset, its rotation in degrees and its position in the world. For keys, use
    /// `read_keys`.
    #[tool(annotations(
        title = "Get a model's pose",
        read_only_hint = true,
        open_world_hint = false
    ))]
    async fn get_pose(&self, Parameters(input): Parameters<scene::GetPose>) -> CallToolResult {
        self.answer(move |mmd| scene::pose(mmd, &input)).await
    }

    /// Returns timeline keys of a model or of the scene, in the fields that the write tools
    /// take. Morph keys are [frame, weight]. Curves are left out where they are linear, and
    /// bones and morphs where they were never changed.
    #[tool(annotations(title = "Read keys", read_only_hint = true, open_world_hint = false))]
    async fn read_keys(&self, Parameters(input): Parameters<keys::ReadKeys>) -> CallToolResult {
        self.answer(|mmd| keys::read(mmd, input)).await
    }

    /// Poses and animates a model by writing bone, morph and display keys, any number at
    /// once. MMD can undo bone keys, but not morph and display keys. Example:
    /// {"model": 0, "bones": [{"bone": "頭", "frame": 30, "rotation": [15, 0, 0]}]}.
    ///
    /// A field left out keeps the value of the last key at or before that frame. A key at
    /// the same frame is replaced. MMD blends from each key to the next, so to hold a pose,
    /// write it again where the hold ends. Feet follow the IK bones (右足ＩＫ, 左足ＩＫ),
    /// so move those rather than the legs. Work in small steps, and look at the result with
    /// `capture`.
    #[tool(annotations(
        title = "Write model keys",
        destructive_hint = true,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn write_model_keys(
        &self,
        Parameters(input): Parameters<keys::WriteModelKeys>,
    ) -> CallToolResult {
        self.answer(|mmd| keys::write_model(mmd, input)).await
    }

    /// Animates the camera, light, self shadow, gravity and accessories by writing keys, any
    /// number at once. Example: {"camera": [{"frame": 0, "position": [0, 18, 0],
    /// "distance": 12}]} shows the face of a model of usual height.
    ///
    /// A field left out keeps the value of the last key at or before that frame. A key at
    /// the same frame is replaced. MMD cannot undo these; `read_keys` first if you may need
    /// the old ones.
    #[tool(annotations(
        title = "Write scene keys",
        destructive_hint = true,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn write_scene_keys(
        &self,
        Parameters(input): Parameters<keys::WriteSceneKeys>,
    ) -> CallToolResult {
        self.answer(|mmd| keys::write_scene(mmd, input)).await
    }

    /// Deletes, copies, mirrors, transforms or retimes the existing keys that match a
    /// selection, and returns how many matched. To set values, use the write tools.
    #[tool(annotations(
        title = "Edit keys in bulk",
        destructive_hint = true,
        open_world_hint = false
    ))]
    async fn edit_keys(&self, Parameters(input): Parameters<keys::EditKeys>) -> CallToolResult {
        self.answer(|mmd| keys::edit(mmd, input)).await
    }

    /// Loads a file into MMD: a project, model, accessory, motion, pose, lip-sync, audio or
    /// background. Returns the slot of a new model or accessory. A project, audio or
    /// background replaces the open one; motion, poses and lip-sync replace keys at the
    /// same frames.
    #[tool(annotations(title = "Load a file", destructive_hint = true, open_world_hint = false))]
    async fn load(&self, Parameters(input): Parameters<files::Load>) -> CallToolResult {
        self.answer(|mmd| files::load(mmd, input)).await
    }

    /// Saves the project, a motion or a pose to a file. For pictures use `capture`, and for
    /// videos `export_video`.
    #[tool(annotations(
        title = "Save a file",
        destructive_hint = true,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn save(&self, Parameters(input): Parameters<files::Save>) -> CallToolResult {
        self.answer(|mmd| files::save(mmd, input)).await
    }

    /// Goes to a frame, and starts, stops or limits playback. Returns the frame and the
    /// playback settings. Use it before `get_pose` or saving a pose, which work at the
    /// current frame. Key tools and `capture` take frames themselves and leave the current
    /// one as it was.
    #[tool(annotations(
        title = "Set frame and playback",
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn set_timeline(
        &self,
        Parameters(input): Parameters<settings::SetTimeline>,
    ) -> CallToolResult {
        self.answer(move |mmd| settings::timeline(mmd, &input)).await
    }

    /// Changes display, physics and output settings, and returns all of them. Settings left
    /// out stay as they are; `get_scene` shows the current ones.
    #[tool(annotations(
        title = "Change settings",
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn change_settings(
        &self,
        Parameters(input): Parameters<settings::Settings>,
    ) -> CallToolResult {
        self.answer(move |mmd| settings::set(mmd, &input)).await
    }

    /// Changes how a model is drawn, its place in the drawing and calculation orders, or
    /// what one of its bones is attached to. Properties left out stay as they are. Returns
    /// the model as `get_scene` shows it.
    #[tool(annotations(
        title = "Edit a model",
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn edit_model(
        &self,
        Parameters(input): Parameters<objects::EditModel>,
    ) -> CallToolResult {
        self.answer(|mmd| objects::edit_model(mmd, input)).await
    }

    /// Changes an accessory's blending or its place in the drawing order. For its position,
    /// scale, opacity, parent and visibility, use `write_scene_keys`.
    #[tool(annotations(
        title = "Edit an accessory",
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn edit_accessory(
        &self,
        Parameters(input): Parameters<objects::EditAccessory>,
    ) -> CallToolResult {
        self.answer(move |mmd| objects::edit_accessory(mmd, &input)).await
    }

    /// Returns pictures of the scene as it will be rendered, or of the MMD window, at one or
    /// more frames. Use it to check your work; for exact positions, use `get_pose`.
    /// Pictures stay in the conversation, so keep `max_width` small unless you need detail.
    #[tool(annotations(
        title = "Take pictures",
        destructive_hint = false,
        open_world_hint = false
    ))]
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

    /// Renders a range of frames to an AVI file at the output size. Returns when the export
    /// ends or after `wait_seconds`, with `recording` true if it is still running. MMD
    /// refuses changes until then; `get_scene` shows when it is done.
    #[tool(annotations(
        title = "Export a video",
        destructive_hint = true,
        open_world_hint = false
    ))]
    async fn export_video(
        &self,
        Parameters(input): Parameters<capture::ExportVideo>,
    ) -> CallToolResult {
        self.answer(move |mmd| capture::export_video(mmd, &input)).await
    }

    /// Runs one of MMD's one-shot commands: undo, deleting models, inserting frames, a new
    /// project and others. Pass only the parameters that the command names.
    #[tool(annotations(title = "Run a command", destructive_hint = true, open_world_hint = false))]
    async fn run_command(
        &self,
        Parameters(input): Parameters<commands::RunCommand>,
    ) -> CallToolResult {
        self.answer(move |mmd| commands::run(mmd, &input)).await
    }
}

static ROUTER: LazyLock<ToolRouter<Server>> =
    LazyLock::new(|| schema::trimmed(Server::tool_router()));

#[expect(clippy::unused_async_trait_impl, reason = "generated by the macro")]
#[tool_handler(
    name = "mmd",
    router = ROUTER,
    instructions = "Drives the MikuMikuDance 9.32 that the user has open, or starts it with `launch`.\n\
                    \n\
                    Start with `get_scene`. Models and accessories go by their slot from there, bones \
                    and morphs by their exact Japanese names from `get_model`. Everything that changes \
                    over time is a key on the timeline: write keys, then look at the result with \
                    `capture`.\n\
                    \n\
                    Time is in frames, 30 per second. A usual model is about 20 units tall, stands at \
                    the origin and faces -Z, towards the default camera. Y is up, and rotations are \
                    in degrees.\n\
                    \n\
                    The user may be working in the same window. Tools leave the model or camera they \
                    worked on selected, and refuse to drop unsaved work unless you say so; ask the \
                    user before you do."
)]
impl ServerHandler for Server {}

/// Usage: `mmd-mcp-rs [path to MikuMikuDance.exe]`. The path is needed to start MMD, not
/// to attach to a running one.
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let exe = std::env::args_os().nth(1).map(PathBuf::from);
    let server = Server { mmd: Arc::new(Mutex::new(Mmd::new(exe))) };
    server.serve(rmcp::transport::stdio()).await?.waiting().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Codex removes every description from a schema above 5,000 bytes, and more
    /// after that.
    #[test]
    fn schemas_stay_small() {
        for tool in ROUTER.list_all() {
            let size = json!(tool.input_schema).to_string().len();
            assert!(size <= 5_000, "the schema of {} has {size} bytes", tool.name);
        }
    }

    #[test]
    fn null_is_offered_only_where_it_matters() {
        let schema = |tool: &str| json!(ROUTER.get(tool).unwrap().input_schema).to_string();
        assert!(!schema("edit_keys").contains("null"));
        assert_eq!(schema("write_scene_keys").matches("\"null\"").count(), 3);
    }
}
