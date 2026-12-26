//! Where `MikuMikuDance` 9.32 x64 keeps its state. `docs/mmd-9.32.md` explains
//! the structures; the server refuses to load the bridge into any other build.

use encoding_rs::SHIFT_JIS;
use windows_sys::Win32::Foundation::HWND;

use crate::hooks;

const MAIN: usize = 0x1445f8;
pub(crate) const SLOTS: u8 = 255;

/// An address inside MMD's state, readable for the documented fields.
#[derive(Clone, Copy)]
pub(crate) struct Address(usize);

/// Types with no invalid bit patterns.
pub(crate) trait Plain: Copy {}
impl Plain for u8 {}
impl Plain for i32 {}
impl Plain for u32 {}
impl Plain for u64 {}
impl Plain for f32 {}
impl Plain for usize {}
impl<T: Plain, const N: usize> Plain for [T; N] {}

impl Address {
    pub(crate) const fn offset(self, bytes: usize) -> Self {
        Self(self.0 + bytes)
    }

    pub(crate) fn get<T: Plain>(self, offset: usize) -> T {
        // SAFETY: callers pass offsets documented for this structure, and the UI
        // thread, which owns it, is the only one that calls this.
        unsafe { ((self.0 + offset) as *const T).read_unaligned() }
    }

    pub(crate) fn set<T: Plain>(self, offset: usize, value: T) {
        // SAFETY: as for `get`; these fields are plain data.
        unsafe { ((self.0 + offset) as *mut T).write_unaligned(value) }
    }

    pub(crate) fn flag(self, offset: usize) -> bool {
        self.get::<u8>(offset) != 0
    }

    pub(crate) fn follow(self, offset: usize) -> Option<Self> {
        let address = self.get::<usize>(offset);
        (address != 0).then_some(Self(address))
    }

    pub(crate) fn wide<const N: usize>(self, offset: usize) -> String {
        let units: [u16; N] =
            std::array::from_fn(|index| u16::from_le_bytes(self.get(offset + index * 2)));
        let length = units.iter().position(|&unit| unit == 0).unwrap_or(N);
        String::from_utf16_lossy(&units[..length])
    }

    pub(crate) fn text<const N: usize>(self, offset: usize) -> String {
        decode(&self.get::<[u8; N]>(offset))
    }
}

/// Decodes a NUL-terminated CP932 buffer.
pub(crate) fn decode(bytes: &[u8]) -> String {
    let length = bytes.iter().position(|&byte| byte == 0).unwrap_or(bytes.len());
    SHIFT_JIS.decode_without_bom_handling(&bytes[..length]).0.into_owned()
}

/// MMD's main structure, or `None` while it is still starting.
pub(crate) fn main() -> Option<Address> {
    Address(hooks::base()).follow(MAIN)
}

pub(crate) mod state {
    pub(crate) const CAMERA_MODE: usize = 0x328;
    pub(crate) const CAMERA_PAN: usize = 0x340;
    pub(crate) const CAMERA_ANGLE: usize = 0x348;
    pub(crate) const PERSPECTIVE: usize = 0x354;
    pub(crate) const PLAYING: usize = 0x368;
    pub(crate) const CAMERA_TARGET: usize = 0x36c;
    pub(crate) const CAMERA_KEYS: usize = 0x3d0;
    pub(crate) const LIGHT_KEYS: usize = 0x3d8;
    pub(crate) const SHADOW_KEYS: usize = 0x3e0;
    pub(crate) const GRAVITY_KEYS: usize = 0x3e8;
    pub(crate) const ACCESSORY_KEYS: usize = 0x3f0;
    pub(crate) const MODELS: usize = 0xbe8;
    pub(crate) const SELECTED_MODEL: usize = 0x13e0;
    pub(crate) const FRAME: usize = 0x1450;
    pub(crate) const AUDIO_PATH: usize = 0xd8;
    pub(crate) const ACCESSORIES: usize = 0x9e840;
    pub(crate) const SELECTED_ACCESSORY: usize = 0x9f03c;
    pub(crate) const LIGHT_DIRECTION: usize = 0x9f040;
    pub(crate) const LIGHT_COLOR: usize = 0x9f070;
    pub(crate) const PLAYBACK_SECONDS: usize = 0x9f540;
    pub(crate) const FOV: usize = 0x9f0b4;
    pub(crate) const VIDEO_PATH: usize = 0x9f0b8;
    pub(crate) const IMAGE_PATH: usize = 0x9f33c;
    pub(crate) const RECORDING: usize = 0x9fc98;
    pub(crate) const GRAVITY_DIRECTION: usize = 0x9fcc4;
    pub(crate) const GRAVITY_ACCELERATION: usize = 0x9fcd0;
    pub(crate) const GRAVITY_NOISE: usize = 0x9fcd4;
    pub(crate) const EDGE_COLOR: usize = 0xa1108;
    pub(crate) const FOLLOW_MODEL: usize = 0xa1404;
    pub(crate) const FOLLOW_BONE: usize = 0xa1408;
    pub(crate) const WINDOW: usize = 0xa16c8;
    pub(crate) const OUTPUT_SIZE: usize = 0xa18f8;
    pub(crate) const CAMERA_DISTANCE: usize = 0xa1900;
    pub(crate) const PROJECT_PATH: usize = 0xa1924;
    pub(crate) const MODIFIED: usize = 0xa1b31;
    pub(crate) const FRAME_TIME: usize = 0xa1bb8;
    pub(crate) const GRAVITY_NOISE_ON: usize = 0xa1d68;
    pub(crate) const GROUND_SHADOW: usize = 0xa1d88;
}

pub(crate) mod model {
    pub(crate) const NAME: usize = 0x22c0;
    pub(crate) const NAME_EN: usize = 0x22f2;
    pub(crate) const PATH: usize = 0x2548;
    pub(crate) const BONES: usize = 0x2748;
    pub(crate) const IK: usize = 0x2750;
    pub(crate) const MORPHS: usize = 0x2758;
    pub(crate) const BONE_KEYS: usize = 0x2790;
    pub(crate) const MORPH_KEYS: usize = 0x2798;
    pub(crate) const DISPLAY_KEYS: usize = 0x27a0;
    pub(crate) const DRAW_ORDER: usize = 0x3108;
    pub(crate) const CALCULATION_ORDER: usize = 0x3109;
    pub(crate) const MORPH_COUNT: usize = 0x310c;
    pub(crate) const BONE_COUNT: usize = 0x3110;
    pub(crate) const IK_COUNT: usize = 0x3114;
    pub(crate) const VISIBLE: usize = 0x3119;
    pub(crate) const UNREGISTERED: usize = 0x3128;
    pub(crate) const LAST_FRAME: usize = 0x354c;
    pub(crate) const OUTER_PARENTS: usize = 0x96470;
    pub(crate) const OUTER_PARENT_COUNT: usize = 0x96478;
}

pub(crate) mod stride {
    pub(crate) const BONE: usize = 0x270;
    pub(crate) const IK: usize = 0x20;
    pub(crate) const MORPH: usize = 0xc0;
    pub(crate) const OUTER_PARENT: usize = 0x14;
    pub(crate) const BONE_KEY: usize = 0x3c;
    pub(crate) const MORPH_KEY: usize = 0x14;
    pub(crate) const DISPLAY_KEY: usize = 0x28;
    pub(crate) const CAMERA_KEY: usize = 0x54;
    pub(crate) const LIGHT_KEY: usize = 0x28;
    pub(crate) const SHADOW_KEY: usize = 0x18;
    pub(crate) const GRAVITY_KEY: usize = 0x24;
    pub(crate) const ACCESSORY_KEY: usize = 0x3c;
}

pub(crate) fn window(main: Address) -> HWND {
    main.get::<usize>(state::WINDOW) as HWND
}
