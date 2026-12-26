//! Project-wide settings and playback.

use anyhow::{Result, ensure};
use mmd_protocol::{DialogAnswer, Run, Scene, Step};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::mmd::{Mmd, check_frame, editable, with_messages};

/// Settings to change; those left out stay as they are.
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Settings {
    #[serde(flatten)]
    toggles: Toggles,
    physics: Option<Physics>,
    fps_limit: Option<FpsLimit>,
    /// What accessories with a screen texture show.
    screen_capture: Option<ScreenCapture>,
    /// Width and height of pictures and videos.
    output_size: Option<[u32; 2]>,
    /// 0 to 2.
    ground_shadow_brightness: Option<f32>,
    /// Edge color of all models, RGB from 0 to 255.
    edge_color: Option<[u8; 3]>,
}

macro_rules! toggles {
    ($($(#[$doc:meta])* $name:ident = $command:literal,)*) => {
        #[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
        #[serde(default)]
        struct Toggles {
            $($(#[$doc])* $name: Option<bool>,)*
        }

        impl Toggles {
            const COMMANDS: &[(&str, u16)] = &[$((stringify!($name), $command)),*];

            fn steps(&self) -> Vec<Step> {
                let mut steps = Vec::new();
                $(steps.extend(self.$name.map(|on| Step::Menu($command, on)));)*
                steps
            }
        }
    };
}

toggles! {
    /// The coordinate axes and floor grid, which also appear in pictures.
    axes = 215,
    /// Frame, bone and other details over the viewport.
    information = 211,
    ground_shadow = 221,
    transparent_ground_shadow = 254,
    self_shadow = 279,
    antialiasing = 277,
    mipmaps = 298,
    wireframe = 287,
    /// Draws models half transparent while editing.
    translucent_models = 214,
    hide_models = 283,
    black_background = 282,
    background_image = 233,
    background_video = 216,
    /// Uses the camera and light keys while a model is selected.
    camera_tracking = 247,
    /// Shows rigid bodies.
    rigid_bodies = 264,
    physics_floor = 285,
    /// Uses the `on_off` physics mode during playback.
    physics_on_off_in_playback = 271,
    /// Plays audio when the frame changes.
    audio_on_seek = 284,
    mute_audio = 297,
    power_saving = 299,
    english_interface = 260,
}

macro_rules! choices {
    ($(#[$doc:meta])* $type:ident { $($(#[$variant_doc:meta])* $name:ident = $command:literal,)* }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
        #[serde(rename_all = "snake_case")]
        enum $type {
            $($(#[$variant_doc])* $name = $command,)*
        }

        impl $type {
            const ALL: &[Self] = &[$(Self::$name),*];
        }
    };
}

choices! {
    /// When physics moves bones.
    Physics {
        /// During playback, following each key's physics switch.
        OnOff = 269,
        Always = 265,
        /// Moves bones and writes keys for them.
        Trace = 270,
        Never = 272,
    }
}

choices! {
    FpsLimit {
        None = 234,
        Fps30 = 235,
        Fps60 = 236,
    }
}

choices! {
    ScreenCapture {
        Off = 243,
        /// The whole screen.
        Mode1 = 244,
        /// The background video.
        Mode2 = 245,
        /// The background picture.
        Mode3 = 246,
    }
}

pub(crate) fn show(scene: &Scene) -> Value {
    let checked = |command: u16| scene.checked_menus.contains(&command);
    let mut shown = Map::new();
    for (name, command) in Toggles::COMMANDS {
        shown.insert((*name).to_owned(), json!(checked(*command)));
    }
    shown.insert("physics".into(), {
        json!(Physics::ALL.iter().find(|choice| checked(**choice as u16)))
    });
    shown.insert("fps_limit".into(), {
        json!(FpsLimit::ALL.iter().find(|choice| checked(**choice as u16)))
    });
    shown.insert("screen_capture".into(), {
        json!(ScreenCapture::ALL.iter().find(|choice| checked(**choice as u16)))
    });
    shown.insert("output_size".into(), json!(scene.output_size));
    shown.insert("ground_shadow_brightness".into(), json!(scene.ground_shadow_brightness));
    shown.insert("edge_color".into(), json!(scene.edge_color));
    shown.into()
}

pub(crate) fn set(mmd: &mut Mmd, input: &Settings) -> Result<Value> {
    let mut run = Run { steps: input.toggles.steps(), ..Run::default() };
    let choices = [
        input.physics.map(|choice| choice as u16),
        input.fps_limit.map(|choice| choice as u16),
        input.screen_capture.map(|choice| choice as u16),
    ];
    run.steps.extend(choices.into_iter().flatten().map(|command| Step::Menu(command, true)));
    if let Some([width, height]) = input.output_size {
        ensure!(
            [width, height].iter().all(|side| (16..=8192).contains(side)),
            "output sizes go from 16 to 8192"
        );
        run.steps.push(Step::Command(212));
        run.dialogs.push(DialogAnswer {
            templates: [607, 653],
            steps: vec![
                Step::Type(621, width.to_string()),
                Step::Type(622, height.to_string()),
                Step::Command(1),
            ],
        });
    }
    if let Some(brightness) = input.ground_shadow_brightness {
        ensure!((0.0..=2.0).contains(&brightness), "brightness goes from 0 to 2");
        run.steps.push(Step::Window(248, vec![Step::Type(626, brightness.to_string())]));
    }
    if input.edge_color.is_some() {
        run.color = input.edge_color;
        run.steps.push(Step::Command(286));
    }
    ensure!(!run.steps.is_empty(), "there are no settings to change");
    run.steps.push(Step::Frames(1));
    let outcome = mmd.run(run)?;
    Ok(with_messages(show(&mmd.scene()?), &outcome))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Timeline {
    /// Frame to go to.
    frame: Option<u32>,
    /// Starts or stops playback.
    playing: Option<bool>,
    repeat: Option<bool>,
    /// First frame of playback.
    first: Option<u32>,
    /// Last frame of playback; 0 plays to the end.
    last: Option<u32>,
    /// Drops pose changes on screen that have no key.
    #[serde(default)]
    discard_poses: bool,
}

pub(crate) fn timeline(mmd: &mut Mmd, input: &Timeline) -> Result<Value> {
    let scene = mmd.scene()?;
    let was_playing = scene.playback.playing;
    let frame = input.frame.filter(|&frame| was_playing || frame != scene.frame);
    if !was_playing && !input.discard_poses && (frame.is_some() || input.playing == Some(true)) {
        editable(&scene)?;
    }
    for frame in [input.frame, input.first, input.last].into_iter().flatten() {
        check_frame(frame)?;
    }
    let frame = frame.or_else(|| input.discard_poses.then_some(scene.frame));
    let mut steps = Vec::new();
    // MMD ignores the other controls during playback.
    let changes = [frame, input.first, input.last].iter().any(Option::is_some);
    let stop = was_playing && (changes || input.repeat.is_some() || input.playing == Some(false));
    if stop {
        steps.push(Step::Command(408));
    }
    let fields = [(417, frame), (409, input.first), (410, input.last)];
    for (id, value) in fields {
        steps.extend(value.map(|value| Step::Type(id, value.to_string())));
    }
    steps.extend(input.repeat.map(|on| Step::Check(411, on)));
    if input.playing.unwrap_or(was_playing) && (stop || !was_playing) {
        steps.push(Step::Command(408));
    }
    steps.push(Step::Frames(1));
    mmd.steps(steps)?;
    let scene = mmd.scene()?;
    Ok(json!({ "frame": scene.frame, "playback": scene.playback }))
}
