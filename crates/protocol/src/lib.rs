//! Messages between the MCP server and the bridge DLL inside `MikuMikuDance`.
//!
//! The transport is a named pipe carrying one JSON value per line. Every
//! [`Request`] gets one `Result<Response, String>`.

use serde::{Deserialize, Serialize};

/// The pipe a bridge serves. `module` is the DLL's file stem, which contains a
/// content hash, so a server only ever talks to the bridge it was built with.
pub fn pipe_name(pid: u32, module: &str) -> String {
    format!(r"\\.\pipe\{module}-{pid}")
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Request {
    Read(Read),
    Run(Run),
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Read {
    Scene,
    Model {
        slot: u8,
    },
    Pose {
        slot: u8,
    },
    Keys(KeyQuery),
    /// How many keys match, which is much faster than reading them.
    Count(KeyQuery),
}

/// The error of every request until MMD has created its main structure.
pub const STARTING: &str = "MMD is still starting";

#[derive(Debug, Serialize, Deserialize)]
pub enum Response {
    Scene(Box<Scene>),
    Model(Model),
    Pose(Vec<BonePose>),
    Keys(Keys),
    Count(usize),
    Ran(Outcome),
}

/// UI steps to run back to back on MMD's UI thread, with the answers for any
/// dialog they open. Nothing is shown on screen.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Run {
    pub steps: Vec<Step>,
    /// Steps to run last, even if an earlier one fails.
    pub cleanup: Vec<Step>,
    /// Paths for file dialogs, in order.
    pub files: Vec<String>,
    pub dialogs: Vec<DialogAnswer>,
    /// RGB for the color picker.
    pub color: Option<[u8; 3]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Step {
    /// Sends `WM_COMMAND` for a menu item or button.
    Command(u16),
    /// Types into an edit control and presses Enter.
    Type(u16, String),
    /// Sets a check box if it differs.
    Check(u16, bool),
    /// Selects an entry of a combo or list box.
    Choose(u16, u32),
    /// Selects a model in a list that starts with an entry for none.
    ChooseModel(u16, u8),
    /// Selects a bone of a model in one of the lists that omit hidden bones.
    ChooseBone(u16, u8, String),
    /// Selects a combo box entry by its text, or by a unique part of it.
    ChooseText(u16, String),
    /// Sets a checkable menu item if it differs.
    Menu(u16, bool),
    /// Activates a model, or camera mode for `None`.
    SelectModel(Option<u8>),
    SelectAccessory(u8),
    /// Attaches the camera key at a frame to a bone of a model.
    FollowBone(u32, u8, String),
    /// Replaces the timeline selection. Fails if nothing matches.
    SelectKeys(KeyQuery),
    /// Lets MMD render this many frames.
    Frames(u32),
    /// Opens a modeless window by command, runs steps in it and closes it.
    Window(u16, Vec<Self>),
    /// Marks the project as having unsaved changes.
    MarkModified,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DialogAnswer {
    /// The Japanese and English resource IDs of the expected dialog.
    pub templates: [u16; 2],
    pub steps: Vec<Step>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Outcome {
    /// Message boxes MMD raised, already accepted.
    pub messages: Vec<String>,
    /// Keys matched by the last `SelectKeys`.
    pub selected_keys: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyKind {
    Bone,
    Morph,
    Display,
    Camera,
    Light,
    Shadow,
    Gravity,
    Accessory,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyQuery {
    /// The model for bone, morph and display keys.
    pub model: Option<u8>,
    pub kinds: Vec<KeyKind>,
    /// Bone or morph names; all when absent.
    pub names: Option<Vec<String>>,
    /// Accessory slot; all when absent.
    pub accessory: Option<u8>,
    pub first: u32,
    pub last: u32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Scene {
    pub window: u64,
    pub project: String,
    pub modified: bool,
    pub recording: bool,
    pub frame: u32,
    pub output_size: [u32; 2],
    pub selected_model: Option<u8>,
    pub selected_accessory: Option<u8>,
    pub models: Vec<ModelSummary>,
    pub accessories: Vec<Accessory>,
    pub camera: Camera,
    pub light: Light,
    pub gravity: Gravity,
    pub playback: Playback,
    pub audio: String,
    pub background_image: String,
    pub background_video: String,
    pub ground_shadow_brightness: f32,
    pub edge_color: [u32; 3],
    /// Commands of the checked menu items.
    pub checked_menus: Vec<u16>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ModelSummary {
    pub slot: u8,
    pub name: String,
    pub name_en: String,
    pub path: String,
    pub visible: bool,
    /// Whether the pose on screen has changes without a key.
    pub unregistered: bool,
    /// Positions from 1.
    pub draw_order: u8,
    pub calculation_order: u8,
    pub bones: u32,
    pub morphs: u32,
    pub last_frame: u32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Model {
    pub name: String,
    pub bones: Vec<Bone>,
    pub morphs: Vec<Morph>,
    pub ik: Vec<IkState>,
    /// Bones that can take an outer parent.
    pub outer_parent_bones: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Bone {
    pub name: String,
    pub name_en: String,
    /// The PMD bone type byte MMD keeps at run time.
    pub kind: u8,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Morph {
    pub name: String,
    pub name_en: String,
    /// 1 brow, 2 eye, 3 mouth, 4 other.
    pub panel: u8,
    pub weight: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IkState {
    pub name: String,
    pub enabled: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BonePose {
    pub name: String,
    pub position: [f32; 3],
    /// Quaternion as x, y, z, w.
    pub rotation: [f32; 4],
    /// World position of the bone after IK, append and physics.
    pub world: [f32; 3],
    /// The value differs from the timeline and is lost on a frame change.
    pub unregistered: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Accessory {
    pub slot: u8,
    pub name: String,
    pub path: String,
    pub draw_order: u8,
    pub additive: bool,
    pub state: AccessoryState,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AccessoryState {
    pub position: [f32; 3],
    /// Degrees.
    pub rotation: [f32; 3],
    pub scale: f32,
    pub opacity: f32,
    pub visible: bool,
    pub shadow: bool,
    /// Parent model slot and bone name, or `None` for the ground.
    pub parent: Option<(u8, String)>,
}

/// As shown in the camera panel.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Camera {
    pub distance: f32,
    pub position: [f32; 3],
    /// Degrees.
    pub rotation: [f32; 3],
    pub fov: f32,
    pub perspective: bool,
    pub follow: Option<(u8, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Light {
    /// RGB as shown in the light panel, 0 to 255.
    pub color: [f32; 3],
    pub direction: [f32; 3],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Gravity {
    pub acceleration: f32,
    pub direction: [f32; 3],
    pub noise: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Playback {
    pub playing: bool,
    pub repeat: bool,
    pub first: Option<u32>,
    pub last: Option<u32>,
}

/// One value per interpolation channel, each `[x1, y1, x2, y2]` in 0..=127.
pub type Curves<const N: usize> = [[u8; 4]; N];

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Keys {
    pub bones: Vec<Track<BoneKey>>,
    pub morphs: Vec<Track<MorphKey>>,
    pub display: Vec<DisplayKey>,
    pub camera: Vec<CameraKey>,
    pub light: Vec<LightKey>,
    pub shadow: Vec<ShadowKey>,
    pub gravity: Vec<GravityKey>,
    pub accessories: Vec<Track<AccessoryKey>>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Track<K> {
    pub name: String,
    pub keys: Vec<K>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoneKey {
    pub frame: u32,
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub physics: bool,
    /// X, Y, Z and rotation.
    pub curves: Curves<4>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MorphKey {
    pub frame: u32,
    pub weight: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayKey {
    pub frame: u32,
    pub visible: bool,
    pub ik: Vec<IkState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraKey {
    pub frame: u32,
    pub camera: Camera,
    /// X, Y, Z, rotation, distance and field of view.
    pub curves: Curves<6>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LightKey {
    pub frame: u32,
    pub light: Light,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShadowKey {
    pub frame: u32,
    /// 0 off, 1 mode 1, 2 mode 2.
    pub mode: u8,
    /// As shown in the self shadow panel, 0 to 9999.
    pub distance: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GravityKey {
    pub frame: u32,
    pub gravity: Gravity,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessoryKey {
    pub frame: u32,
    pub state: AccessoryState,
}
