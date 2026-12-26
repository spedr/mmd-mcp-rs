//! Writes motion files, the form in which MMD takes keys in bulk.

use anyhow::{Result, ensure};
use encoding_rs::SHIFT_JIS;
use mmd_protocol::{BoneKey, CameraKey, DisplayKey, LightKey, MorphKey, ShadowKey, Track};

/// The model name that marks camera motions.
pub(crate) const CAMERA_NAME: &str = "カメラ・照明";
const MAGIC: &[u8] = b"Vocaloid Motion Data 0002";

#[derive(Default)]
pub(crate) struct Motion {
    pub(crate) name: String,
    pub(crate) bones: Vec<Track<BoneKey>>,
    pub(crate) morphs: Vec<Track<MorphKey>>,
    pub(crate) camera: Vec<CameraKey>,
    pub(crate) light: Vec<LightKey>,
    pub(crate) shadow: Vec<ShadowKey>,
    pub(crate) display: Vec<DisplayKey>,
}

#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn count(&mut self, count: usize) {
        self.0.extend((count as u32).to_le_bytes());
    }

    fn frame(&mut self, frame: u32) {
        self.0.extend(frame.to_le_bytes());
    }

    fn floats(&mut self, values: &[f32]) {
        self.0.extend(values.iter().flat_map(|value| value.to_le_bytes()));
    }

    /// Writes a CP932 name, cut to the field like MMD does.
    fn name(&mut self, name: &str, size: usize) -> Result<()> {
        let (bytes, _, unmappable) = SHIFT_JIS.encode(name);
        ensure!(!unmappable, "MMD cannot store the name \"{name}\"");
        let kept = bytes.len().min(size);
        self.0.extend(&bytes[..kept]);
        self.0.resize(self.0.len() + size - kept, 0);
        Ok(())
    }
}

/// Whether two names are the same once cut to the 15 bytes of a motion key.
pub(crate) fn same_key_name(a: &str, b: &str) -> bool {
    let cut = |name| {
        let bytes = SHIFT_JIS.encode(name).0;
        bytes[..bytes.len().min(15)].to_vec()
    };
    cut(a) == cut(b)
}

impl Motion {
    pub(crate) fn is_empty(&self) -> bool {
        self.bones.is_empty()
            && self.morphs.is_empty()
            && self.camera.is_empty()
            && self.light.is_empty()
            && self.shadow.is_empty()
            && self.display.is_empty()
    }

    pub(crate) fn encode(&self) -> Result<Vec<u8>> {
        let mut file = Writer(MAGIC.to_vec());
        file.0.resize(30, 0);
        file.name(&self.name, 20)?;

        file.count(self.bones.iter().map(|track| track.keys.len()).sum());
        for track in &self.bones {
            for key in &track.keys {
                file.name(&track.name, 15)?;
                file.frame(key.frame);
                file.floats(&key.position);
                file.floats(&key.rotation);
                file.0.extend(bone_curves(key));
            }
        }
        file.count(self.morphs.iter().map(|track| track.keys.len()).sum());
        for track in &self.morphs {
            for key in &track.keys {
                file.name(&track.name, 15)?;
                file.frame(key.frame);
                file.floats(&[key.weight]);
            }
        }
        file.count(self.camera.len());
        for key in &self.camera {
            let camera = &key.camera;
            file.frame(key.frame);
            file.floats(&[-camera.distance]);
            file.floats(&camera.position);
            let [x, y, z] = camera.rotation.map(f32::to_radians);
            file.floats(&[-x, y, z]);
            for [x1, y1, x2, y2] in key.curves {
                file.0.extend([x1, x2, y1, y2]);
            }
            file.count(camera.fov.round() as usize);
            file.0.push(u8::from(!camera.perspective));
        }
        file.count(self.light.len());
        for key in &self.light {
            file.frame(key.frame);
            file.floats(&key.light.color.map(|channel| channel / 256.0));
            file.floats(&key.light.direction);
        }
        file.count(self.shadow.len());
        for key in &self.shadow {
            file.frame(key.frame);
            file.0.push(key.mode);
            file.floats(&[(10_000.0 - key.distance) / 100_000.0]);
        }
        file.count(self.display.len());
        for key in &self.display {
            file.frame(key.frame);
            file.0.push(u8::from(key.visible));
            file.count(key.ik.len());
            for ik in &key.ik {
                file.name(&ik.name, 20)?;
                file.0.push(u8::from(ik.enabled));
            }
        }
        Ok(file.0)
    }
}

/// Four copies of the curve table, each shifted by one byte. MMD marks keys with
/// physics off in two bytes that it reads back from a later copy.
fn bone_curves(key: &BoneKey) -> [u8; 64] {
    let table: [u8; 16] = std::array::from_fn(|index| key.curves[index % 4][index / 4]);
    let mut bytes = [0; 64];
    for shift in 0..4 {
        bytes[shift * 16..][..16 - shift].copy_from_slice(&table[shift..]);
        if shift > 0 {
            bytes[shift * 16 + 16 - shift] = 1;
        }
    }
    bytes[2..4].copy_from_slice(if key.physics { &[0, 0] } else { &[0x63, 0x0f] });
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::check;

    #[test]
    fn motions_have_the_layout_mmd_reads() {
        let key = BoneKey {
            frame: 7,
            position: [1.0, 2.0, 3.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            physics: false,
            curves: [[1, 2, 3, 4], [5, 6, 7, 8], [9, 10, 11, 12], [13, 14, 15, 16]],
        };
        let motion = Motion {
            name: "初音ミク".into(),
            bones: vec![Track { name: "センター".into(), keys: vec![key] }],
            morphs: vec![Track {
                name: "あ".into(),
                keys: vec![MorphKey { frame: 9, weight: 0.5 }],
            }],
            ..Motion::default()
        };
        let bytes = motion.encode().unwrap();
        check("vmd", &bytes).unwrap();
        let key = &bytes[54..165];
        assert_eq!(key[..15], *b"\x83\x5a\x83\x93\x83\x5e\x81\x5b\0\0\0\0\0\0\0");
        assert_eq!(key[15..19], 7u32.to_le_bytes());
        // Physics off replaces two bytes, which the second copy still holds.
        assert_eq!(key[47..53], [1, 5, 0x63, 0x0f, 2, 6]);
        assert_eq!(key[63..67], [5, 9, 13, 2]);
        assert_eq!(bytes.len(), 50 + 4 + 111 + 4 + 23 + 4 * 4);
    }
}
