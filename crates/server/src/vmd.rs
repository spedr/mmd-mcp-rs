//! Writes motion files, the form in which MMD takes keys in bulk.

use anyhow::{Result, ensure};
use encoding_rs::SHIFT_JIS;
use mmd_protocol::{BoneKey, CameraKey, DisplayKey, KeyKind, LightKey, MorphKey, ShadowKey, Track};

use crate::check::Reader;
use crate::room::Places;

/// The model name that marks camera motions.
pub(crate) const CAMERA_NAME: &str = "カメラ・照明";
/// Stands in for the IK bones of a display key that has none, since MMD frees memory
/// twice when it loads such a key. It ignores bones that the model does not have.
const NO_IK: &str = "(no IK)";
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

    fn ik(&mut self, name: &str, enabled: bool) -> Result<()> {
        self.name(name, 20)?;
        self.0.push(u8::from(enabled));
        Ok(())
    }

    fn no_ik(&mut self) -> Result<()> {
        self.count(1);
        self.ik(NO_IK, true)
    }
}

/// The keys in a motion file, as far as they matter before MMD loads it.
#[derive(Default)]
pub(crate) struct Contents {
    /// Names as they are in the file, cut to 15 bytes.
    pub(crate) bones: Vec<(Vec<u8>, u32)>,
    pub(crate) morphs: Vec<(Vec<u8>, u32)>,
    pub(crate) camera: Vec<u32>,
    pub(crate) light: Vec<u32>,
    pub(crate) shadow: Vec<u32>,
    pub(crate) display: Vec<u32>,
    /// Positions of the IK bone counts that are 0.
    empty_ik: Vec<usize>,
    /// Key counts that older files leave out at the end.
    missing: usize,
}

impl Contents {
    pub(crate) fn read(bytes: &[u8]) -> Result<Self> {
        let file = &mut Reader(bytes);
        let mut contents = Self::default();
        ensure!(file.take(30)?.starts_with(b"Vocaloid Motion Data 0002\0"), "the header is wrong");
        file.take(20)?;
        for section in 0..6 {
            if file.0.is_empty() {
                contents.missing = 6 - section;
                break;
            }
            for _ in 0..file.u32()? {
                contents.key(file, section, bytes.len())?;
            }
        }
        Ok(contents)
    }

    fn key(&mut self, file: &mut Reader<'_>, section: usize, length: usize) -> Result<()> {
        let name = if section < 2 { file.name(15)? } else { Vec::new() };
        let frame = file.u32()? as u32;
        match section {
            0 => {
                file.floats(7)?;
                file.take(64)?;
                self.bones.push((name, frame));
            }
            1 => {
                file.floats(1)?;
                self.morphs.push((name, frame));
            }
            2 => {
                file.floats(7)?;
                file.take(29)?;
                self.camera.push(frame);
            }
            3 => {
                file.floats(6)?;
                self.light.push(frame);
            }
            4 => {
                file.take(1)?;
                file.floats(1)?;
                self.shadow.push(frame);
            }
            _ => {
                file.take(1)?;
                let position = length - file.0.len();
                let count = file.u32()?;
                file.records(count, 21)?;
                if count == 0 {
                    self.empty_ik.push(position);
                }
                self.display.push(frame);
            }
        }
        Ok(())
    }

    pub(crate) fn last_frame(&self) -> u32 {
        let named = self.bones.iter().chain(&self.morphs).map(|(_, frame)| frame);
        let others = [&self.camera, &self.light, &self.shadow, &self.display];
        named.chain(others.into_iter().flatten()).copied().max().unwrap_or(0)
    }

    /// A copy of the file that MMD can load, if the file itself would break it. MMD
    /// saves display keys without IK bones for models without IK, and takes keys from
    /// uninitialized memory where the file has no count.
    pub(crate) fn repaired(&self, bytes: &[u8]) -> Result<Option<Vec<u8>>> {
        if self.empty_ik.is_empty() && self.missing == 0 {
            return Ok(None);
        }
        let mut file = Writer::default();
        let mut copied = 0;
        for &position in &self.empty_ik {
            file.0.extend(&bytes[copied..position]);
            file.no_ik()?;
            copied = position + 4;
        }
        file.0.extend(&bytes[copied..]);
        for _ in 0..self.missing {
            file.count(0);
        }
        Ok(Some(file.0))
    }
}

/// A name as far as motion keys hold it.
pub(crate) fn key_name(name: &str) -> Vec<u8> {
    let bytes = SHIFT_JIS.encode(name).0;
    bytes[..bytes.len().min(15)].to_vec()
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

    /// Where its keys go, by kind.
    pub(crate) fn places(&self) -> [(KeyKind, Places); 6] {
        fn unnamed(frames: impl Iterator<Item = u32>) -> Places {
            frames.map(|frame| (String::new(), frame)).collect()
        }
        let bones = self.bones.iter();
        let bones = bones.flat_map(|track| track.keys.iter().map(|key| (&track.name, key.frame)));
        let morphs = self.morphs.iter();
        let morphs = morphs.flat_map(|track| track.keys.iter().map(|key| (&track.name, key.frame)));
        let owned = |(name, frame): (&String, u32)| (name.clone(), frame);
        [
            (KeyKind::Bone, bones.map(owned).collect()),
            (KeyKind::Morph, morphs.map(owned).collect()),
            (KeyKind::Display, unnamed(self.display.iter().map(|key| key.frame))),
            (KeyKind::Camera, unnamed(self.camera.iter().map(|key| key.frame))),
            (KeyKind::Light, unnamed(self.light.iter().map(|key| key.frame))),
            (KeyKind::Shadow, unnamed(self.shadow.iter().map(|key| key.frame))),
        ]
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
            if key.ik.is_empty() {
                file.no_ik()?;
                continue;
            }
            file.count(key.ik.len());
            for ik in &key.ik {
                file.ik(&ik.name, ik.enabled)?;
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
    use mmd_protocol::IkState;

    use super::*;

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
        assert_eq!(Contents::read(&bytes).unwrap().last_frame(), 9);
        let key = &bytes[54..165];
        assert_eq!(key[..15], *b"\x83\x5a\x83\x93\x83\x5e\x81\x5b\0\0\0\0\0\0\0");
        assert_eq!(key[15..19], 7u32.to_le_bytes());
        // Physics off replaces two bytes, which the second copy still holds.
        assert_eq!(key[47..53], [1, 5, 0x63, 0x0f, 2, 6]);
        assert_eq!(key[63..67], [5, 9, 13, 2]);
        assert_eq!(bytes.len(), 50 + 4 + 111 + 4 + 23 + 4 * 4);
    }

    #[test]
    fn display_keys_always_list_an_ik_bone() {
        let empty = DisplayKey { frame: 1, visible: false, ik: Vec::new() };
        let leg = IkState { name: "左足ＩＫ".into(), enabled: false };
        let full = DisplayKey { frame: 2, visible: true, ik: vec![leg] };
        let motion = Motion { display: vec![empty.clone(), full, empty], ..Motion::default() };
        let written = motion.encode().unwrap();
        let repaired = |bytes: &[u8]| Contents::read(bytes).unwrap().repaired(bytes).unwrap();
        assert!(repaired(&written).is_none());

        // The same file as MMD would save it: without the bones that stand in.
        let stand_in = [&1u32.to_le_bytes()[..], b"(no IK)", &[0; 13], &[1]].concat();
        let mut saved = written.clone();
        while let Some(at) = saved.windows(25).position(|bytes| bytes == stand_in) {
            saved.splice(at..at + 25, [0; 4]);
        }
        assert_eq!(saved.len(), written.len() - 2 * 21);
        assert_eq!(repaired(&saved).unwrap(), written);
    }
    #[test]
    fn missing_sections_are_added() {
        let whole = Motion::default().encode().unwrap();
        let old = &whole[..50 + 3 * 4];
        assert_eq!(Contents::read(old).unwrap().repaired(old).unwrap().unwrap(), whole);
    }
}
