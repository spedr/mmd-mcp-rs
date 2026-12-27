//! Checks files before MMD loads them. MMD trusts them, and a damaged one can crash it
//! along with any unsaved work.

use anyhow::{Context, Result, bail, ensure};

use crate::vmd::Contents;
use crate::vpd::Pose;
use crate::vsq;

pub(crate) fn check(extension: &str, bytes: &[u8]) -> Result<()> {
    match extension {
        "pmm" => starts_with(bytes, b"Polygon Movie maker"),
        "vsq" => vsq::check(bytes),
        "wav" => wav(&mut Reader(bytes)),
        "pmx" => pmx(&mut Reader(bytes)),
        "pmd" => pmd(&mut Reader(bytes)),
        "vmd" => Contents::read(bytes).map(drop),
        "vpd" => Pose::read(bytes).map(drop),
        _ => Ok(()),
    }
    .with_context(|| format!("MMD cannot load this .{extension} file"))
}

fn starts_with(bytes: &[u8], magic: &[u8]) -> Result<()> {
    ensure!(bytes.starts_with(magic), "the header is wrong");
    Ok(())
}

pub(crate) struct Reader<'a>(pub(crate) &'a [u8]);

impl<'a> Reader<'a> {
    pub(crate) fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count).context("it is cut short")?;
        self.0 = rest;
        Ok(taken)
    }

    pub(crate) fn u8(&mut self) -> Result<usize> {
        Ok(self.take(1)?[0].into())
    }

    fn u16(&mut self) -> Result<usize> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]).into())
    }

    pub(crate) fn u32(&mut self) -> Result<usize> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize)
    }

    pub(crate) fn records(&mut self, count: usize, size: usize) -> Result<()> {
        self.take(count.checked_mul(size).context("a count is wrong")?).map(drop)
    }

    /// Reads a name that ends at a NUL or fills its field.
    pub(crate) fn name(&mut self, size: usize) -> Result<Vec<u8>> {
        let field = self.take(size)?;
        Ok(field.split(|&byte| byte == 0).next().unwrap_or_default().to_vec())
    }

    pub(crate) fn floats(&mut self, count: usize) -> Result<()> {
        for &bytes in self.take(count * 4)?.as_chunks::<4>().0 {
            let value = f32::from_le_bytes(bytes);
            ensure!(value.is_finite(), "it has values that are not numbers");
        }
        Ok(())
    }

    /// Reads an index of 1, 2 or 4 bytes.
    fn index(&mut self, size: usize) -> Result<usize> {
        match size {
            1 => self.u8(),
            2 => self.u16(),
            4 => self.u32(),
            _ => bail!("the header is wrong"),
        }
    }

    /// Skips byte strings that follow their length.
    fn texts(&mut self, count: usize) -> Result<()> {
        for _ in 0..count {
            let length = self.u32()?;
            self.take(length)?;
        }
        Ok(())
    }
}

/// How many items of a kind a model needs for all indices that refer to them.
#[derive(Default)]
struct Needed(usize);

impl Needed {
    fn add(&mut self, index: usize) {
        self.0 = self.0.max(index.saturating_add(1));
    }

    /// Reads an index that may be -1, for none.
    fn read(&mut self, file: &mut Reader<'_>, size: usize) -> Result<()> {
        let index = file.index(size)?;
        if index != none(size) {
            self.add(index);
        }
        Ok(())
    }

    fn check(&self, count: usize, what: &str) -> Result<()> {
        ensure!(self.0 <= count, "it refers to {what} {}, but has only {count}", self.0);
        Ok(())
    }
}

const fn none(size: usize) -> usize {
    match size {
        1 => 0xff,
        2 => 0xffff,
        _ => 0xffff_ffff,
    }
}

/// MMD draws the bones into a buffer of this size, which it does not check.
const MAX_VISIBLE_BONES: usize = 1_662;

fn check_visible(bones: usize) -> Result<()> {
    ensure!(
        bones <= MAX_VISIBLE_BONES,
        "it has {bones} visible bones, and MMD crashes above {MAX_VISIBLE_BONES}"
    );
    Ok(())
}

fn pmd(file: &mut Reader<'_>) -> Result<()> {
    const INDEX: usize = 2;
    starts_with(file.0, b"Pmd")?;
    file.take(283)?;
    let [mut vertex, mut bone] = [Needed::default(), Needed::default()];
    let vertices = file.u32()?;
    for _ in 0..vertices {
        file.take(32)?;
        bone.read(file, INDEX)?;
        bone.read(file, INDEX)?;
        file.take(2)?;
    }
    let corners = file.u32()?;
    for _ in 0..corners {
        vertex.add(file.u16()?);
    }
    let mut drawn = 0usize;
    for _ in 0..file.u32()? {
        file.take(46)?;
        drawn = drawn.saturating_add(file.u32()?);
        file.take(20)?;
    }
    ensure!(drawn <= corners, "its materials have more faces than the model");
    let bones = file.u16()?;
    ensure!(bones > 0, "it has no bones");
    let mut visible = 0;
    for _ in 0..bones {
        file.take(20)?;
        bone.read(file, INDEX)?;
        bone.read(file, INDEX)?;
        visible += usize::from(!matches!(file.u8()?, 7 | 9..));
        file.take(14)?;
    }
    check_visible(visible)?;
    for _ in 0..file.u16()? {
        bone.add(file.u16()?);
        bone.add(file.u16()?);
        let links = file.u8()?;
        file.take(6)?;
        for _ in 0..links {
            bone.add(file.u16()?);
        }
    }
    let morphs = file.u16()?;
    let mut base = 0;
    let mut moved = Needed::default();
    for _ in 0..morphs {
        file.take(20)?;
        let count = file.u32()?;
        let is_base = file.u8()? == 0;
        if is_base {
            base = count;
        }
        for _ in 0..count {
            if is_base { &mut vertex } else { &mut moved }.add(file.u32()?);
            file.take(12)?;
        }
    }
    vertex.check(vertices, "vertex")?;
    moved.check(base, "base morph vertex")?;
    pmd_extras(file, bones, morphs, &mut bone)?;
    bone.check(bones, "bone")
}

/// The panels, English names, toon textures and physics. Older files end after any of
/// them.
fn pmd_extras(file: &mut Reader<'_>, bones: usize, morphs: usize, bone: &mut Needed) -> Result<()> {
    if file.0.is_empty() {
        return Ok(());
    }
    let mut morph = Needed::default();
    for _ in 0..file.u8()? {
        morph.add(file.u16()?);
    }
    morph.check(morphs, "morph")?;
    let frames = file.u8()?;
    file.records(frames, 50)?;
    for _ in 0..file.u32()? {
        bone.add(file.u16()?);
        file.take(1)?;
    }
    if file.0.is_empty() {
        return Ok(());
    }
    if file.u8()? == 1 {
        file.take(276 + bones * 20 + morphs.saturating_sub(1) * 20 + frames * 50)?;
    }
    if file.0.is_empty() {
        return Ok(());
    }
    file.take(1_000)?;
    if file.0.is_empty() {
        return Ok(());
    }
    let bodies = file.u32()?;
    for _ in 0..bodies {
        file.take(20)?;
        bone.read(file, 2)?;
        file.take(61)?;
    }
    let mut body = Needed::default();
    for _ in 0..file.u32()? {
        file.take(20)?;
        body.add(file.u32()?);
        body.add(file.u32()?);
        file.take(96)?;
    }
    body.check(bodies, "physics body")
}

/// The index sizes in a PMX header.
struct Sizes {
    vertex: usize,
    texture: usize,
    material: usize,
    bone: usize,
    morph: usize,
    body: usize,
}

#[expect(clippy::too_many_lines, reason = "it follows the file from start to end")]
fn pmx(file: &mut Reader<'_>) -> Result<()> {
    starts_with(file.0, b"PMX ")?;
    file.take(8)?;
    let count = file.u8()?;
    let sizes = file.take(count)?;
    let &[_, uvs, vertex, texture, material, bone, morph, body, ..] = sizes else {
        bail!("the header is wrong");
    };
    let [uvs, vertex, texture, material, bone, morph, body] =
        [uvs, vertex, texture, material, bone, morph, body].map(usize::from);
    let size = Sizes { vertex, texture, material, bone, morph, body };
    let [mut vertex, mut texture, mut material, mut bone, mut morph, mut body] =
        std::array::from_fn(|_| Needed::default());

    file.texts(4)?;
    let vertices = file.u32()?;
    for _ in 0..vertices {
        file.take(32 + uvs * 16)?;
        let (bones, rest) = match file.u8()? {
            0 => (1, 0),
            1 => (2, 4),
            2 | 4 => (4, 16),
            3 => (2, 40),
            _ => bail!("a vertex is wrong"),
        };
        for _ in 0..bones {
            bone.read(file, size.bone)?;
        }
        file.take(rest + 4)?;
    }
    let corners = file.u32()?;
    for _ in 0..corners {
        vertex.add(file.index(size.vertex)?);
    }
    let textures = file.u32()?;
    file.texts(textures)?;
    let materials = file.u32()?;
    ensure!(materials > 0, "it has no materials");
    let mut drawn = 0usize;
    for _ in 0..materials {
        file.texts(2)?;
        file.take(65)?;
        texture.read(file, size.texture)?;
        texture.read(file, size.texture)?;
        file.take(1)?;
        if file.u8()? == 0 {
            texture.read(file, size.texture)?;
        } else {
            file.take(1)?;
        }
        file.texts(1)?;
        drawn = drawn.saturating_add(file.u32()?);
    }
    texture.check(textures, "texture")?;
    ensure!(drawn <= corners, "its materials have more faces than the model");
    let bones = pmx_bones(file, &size, &mut bone)?;

    let morphs = file.u32()?;
    for _ in 0..morphs {
        file.texts(2)?;
        file.take(1)?;
        let (target, index, rest) = match file.u8()? {
            0 | 9 => (&mut morph, size.morph, 4),
            1 => (&mut vertex, size.vertex, 12),
            2 => (&mut bone, size.bone, 28),
            3..=7 => (&mut vertex, size.vertex, 16),
            8 => (&mut material, size.material, 113),
            10 => (&mut body, size.body, 25),
            _ => bail!("a morph is wrong"),
        };
        for _ in 0..file.u32()? {
            target.read(file, index)?;
            file.take(rest)?;
        }
    }
    vertex.check(vertices, "vertex")?;
    material.check(materials, "material")?;

    let frames = file.u32()?;
    ensure!(frames >= 2, "it has fewer than 2 display frames");
    let mut listed = 0;
    for _ in 0..frames {
        file.texts(2)?;
        file.take(1)?;
        for _ in 0..file.u32()? {
            if file.u8()? == 0 {
                bone.read(file, size.bone)?;
            } else {
                morph.read(file, size.morph)?;
                listed += 1;
            }
        }
    }
    morph.check(morphs, "morph")?;
    // MMD counts them in one byte.
    ensure!(listed <= 256, "its display frames list {listed} morphs, and MMD crashes above 256");

    let bodies = file.u32()?;
    for _ in 0..bodies {
        file.texts(2)?;
        bone.read(file, size.bone)?;
        file.take(61)?;
    }
    bone.check(bones, "bone")?;
    for _ in 0..file.u32()? {
        file.texts(2)?;
        file.take(1)?;
        for _ in 0..2 {
            let index = file.index(size.body)?;
            ensure!(index != none(size.body), "a joint has no physics body");
            body.add(index);
        }
        file.take(96)?;
    }
    body.check(bodies, "physics body")
}

fn pmx_bones(file: &mut Reader<'_>, size: &Sizes, bone: &mut Needed) -> Result<usize> {
    let bones = file.u32()?;
    ensure!(bones > 0, "it has no bones");
    let mut visible = 0;
    for _ in 0..bones {
        file.texts(2)?;
        file.take(12)?;
        bone.read(file, size.bone)?;
        file.take(4)?;
        let flags = file.u16()?;
        visible += usize::from(flags & 0x8 != 0);
        if flags & 0x1 == 0 {
            file.take(12)?;
        } else {
            bone.read(file, size.bone)?;
        }
        if flags & 0x300 != 0 {
            bone.read(file, size.bone)?;
            file.take(4)?;
        }
        for (flag, length) in [(0x400, 12), (0x800, 24), (0x2000, 4)] {
            file.take(if flags & flag == 0 { 0 } else { length })?;
        }
        if flags & 0x20 != 0 {
            let target = file.index(size.bone)?;
            ensure!(target != none(size.bone), "an IK bone has no target");
            bone.add(target);
            file.take(8)?;
            for _ in 0..file.u32()? {
                bone.read(file, size.bone)?;
                let limited = file.u8()? != 0;
                file.take(if limited { 24 } else { 0 })?;
            }
        }
    }
    check_visible(visible)?;
    Ok(bones)
}

fn wav(file: &mut Reader<'_>) -> Result<()> {
    let header = file.take(12)?;
    ensure!(header.starts_with(b"RIFF") && header.ends_with(b"WAVE"), "the header is wrong");
    let mut formatted = false;
    loop {
        let name = file.take(4)?;
        let size = file.u32()?;
        match name {
            b"data" => {
                ensure!(formatted, "the format is missing");
                // Programs that write to a pipe leave the size at the maximum.
                ensure!(i32::try_from(size).is_ok() || size == u32::MAX as usize, "it is too long");
                return Ok(());
            }
            b"fmt " => {
                let format = &mut Reader(file.take(size)?);
                format.take(4)?;
                let rate = format.u32()?;
                format.take(4)?;
                ensure!(rate > 0 && format.u16()? > 0, "the format is wrong");
                formatted = true;
            }
            _ => drop(file.take(size)?),
        }
        file.take(size % 2)?;
    }
}

#[cfg(test)]
mod tests {
    use super::check;

    #[test]
    fn cut_files_are_refused() {
        let pose = "Vocaloid Pose Data file\r\n\r\nmiku.osm;// parent\r\n1;// bones\r\n\r\n\
                    Bone0{head\r\n  0,0,0;// move\r\n  0,0,0,1;// turn\r\n}\r\n";
        let mut motion = b"Vocaloid Motion Data 0002".to_vec();
        motion.resize(50, 0);
        motion.extend(1u32.to_le_bytes());
        motion.resize(54 + 111, 0);
        for (extension, bytes) in [("vpd", pose.as_bytes()), ("vmd", &motion)] {
            check(extension, bytes).unwrap();
            for length in [0, 10, bytes.len() / 2, bytes.len() - 4] {
                assert!(check(extension, &bytes[..length]).is_err(), "{extension} {length}");
            }
        }
    }
}
