//! Checks that model, motion and pose files are complete. MMD trusts them, and a
//! damaged one can crash it along with any unsaved work.

use anyhow::{Context, Result, bail, ensure};
use encoding_rs::SHIFT_JIS;

pub(crate) fn check(extension: &str, bytes: &[u8]) -> Result<()> {
    match extension {
        "pmm" => starts_with(bytes, b"Polygon Movie maker"),
        "vsq" => starts_with(bytes, b"MThd"),
        "pmx" => pmx(&mut Reader(bytes)),
        "pmd" => pmd(&mut Reader(bytes)),
        "vmd" => empty_ik_lists(bytes).map(drop),
        "vpd" => vpd(&SHIFT_JIS.decode(bytes).0),
        _ => Ok(()),
    }
    .with_context(|| format!("this is not a complete .{extension} file"))
}

fn starts_with(bytes: &[u8], magic: &[u8]) -> Result<()> {
    ensure!(bytes.starts_with(magic), "the header is wrong");
    Ok(())
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count).context("it is cut short")?;
        self.0 = rest;
        Ok(taken)
    }

    fn u8(&mut self) -> Result<usize> {
        Ok(self.take(1)?[0].into())
    }

    fn u16(&mut self) -> Result<usize> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]).into())
    }

    fn u32(&mut self) -> Result<usize> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize)
    }

    fn records(&mut self, count: usize, size: usize) -> Result<()> {
        self.take(count.checked_mul(size).context("a count is wrong")?).map(drop)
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

/// Reads a whole motion file, and returns the positions of the IK bone counts that are 0.
pub(crate) fn empty_ik_lists(bytes: &[u8]) -> Result<Vec<usize>> {
    let file = &mut Reader(bytes);
    let mut empty = Vec::new();
    starts_with(file.0, b"Vocaloid Motion Data")?;
    file.take(50)?;
    // Bones, morphs, camera, light and shadow. Older files end after any of them.
    for size in [111, 23, 61, 28, 9] {
        if file.0.is_empty() {
            return Ok(empty);
        }
        let count = file.u32()?;
        file.records(count, size)?;
    }
    if !file.0.is_empty() {
        for _ in 0..file.u32()? {
            file.take(5)?;
            let position = bytes.len() - file.0.len();
            let count = file.u32()?;
            file.records(count, 21)?;
            if count == 0 {
                empty.push(position);
            }
        }
    }
    Ok(empty)
}

fn vpd(text: &str) -> Result<()> {
    starts_with(text.as_bytes(), b"Vocaloid Pose Data file")?;
    let text: String = text.lines().map(|line| line.split("//").next().unwrap_or("")).collect();
    let mut parts = text.splitn(3, ';');
    let (_, Some(count), Some(bones)) = (parts.next(), parts.next(), parts.next()) else {
        bail!("it is cut short");
    };
    let count: usize = count.trim().parse().context("the bone count is wrong")?;
    let mut blocks = bones.split_inclusive('}').filter(|block| block.contains("Bone"));
    let whole = |block: &str| {
        block.ends_with('}') && block.contains('{') && block.matches(';').count() == 2
    };
    ensure!(
        blocks.by_ref().take(count).filter(|block| whole(block)).count() == count,
        "it is cut short"
    );
    Ok(())
}

fn pmd(file: &mut Reader<'_>) -> Result<()> {
    starts_with(file.0, b"Pmd")?;
    file.take(283)?;
    for size in [38, 2, 70] {
        let count = file.u32()?;
        file.records(count, size)?;
    }
    let bones = file.u16()?;
    file.records(bones, 39)?;
    for _ in 0..file.u16()? {
        let links = file.take(11)?[4];
        file.records(links.into(), 2)?;
    }
    for _ in 0..file.u16()? {
        file.take(20)?;
        let vertices = file.u32()?;
        file.take(1)?;
        file.records(vertices, 16)?;
    }
    // English names, toon textures and physics follow, which MMD reads safely.
    Ok(())
}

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
    file.texts(4)?;
    for _ in 0..file.u32()? {
        file.take(32 + uvs * 16)?;
        let weights = match file.u8()? {
            0 => bone,
            1 => bone * 2 + 4,
            2 | 4 => bone * 4 + 16,
            3 => bone * 2 + 40,
            _ => bail!("a vertex is wrong"),
        };
        file.take(weights + 4)?;
    }
    let corners = file.u32()?;
    file.records(corners, vertex)?;
    let textures = file.u32()?;
    file.texts(textures)?;
    for _ in 0..file.u32()? {
        file.texts(2)?;
        file.take(65 + texture * 2 + 1)?;
        let shared_toon = file.u8()? != 0;
        file.take(if shared_toon { 1 } else { texture })?;
        file.texts(1)?;
        file.take(4)?;
    }
    for _ in 0..file.u32()? {
        file.texts(2)?;
        file.take(12 + bone + 4)?;
        let flags = file.u16()?;
        file.take(if flags & 0x1 != 0 { bone } else { 12 })?;
        let extras = [(0x300, bone + 4), (0x400, 12), (0x800, 24), (0x2000, 4)];
        for (_, size) in extras.iter().filter(|(flag, _)| flags & flag != 0) {
            file.take(*size)?;
        }
        if flags & 0x20 != 0 {
            file.take(bone + 8)?;
            for _ in 0..file.u32()? {
                file.take(bone)?;
                let limited = file.u8()? != 0;
                file.take(if limited { 24 } else { 0 })?;
            }
        }
    }
    for _ in 0..file.u32()? {
        file.texts(2)?;
        file.take(1)?;
        let size = match file.u8()? {
            0 | 9 => morph + 4,
            1 => vertex + 12,
            2 => bone + 28,
            3..=7 => vertex + 16,
            8 => material + 113,
            10 => body + 25,
            _ => bail!("a morph is wrong"),
        };
        let count = file.u32()?;
        file.records(count, size)?;
    }
    for _ in 0..file.u32()? {
        file.texts(2)?;
        file.take(1)?;
        for _ in 0..file.u32()? {
            let of_morph = file.u8()? != 0;
            file.take(if of_morph { morph } else { bone })?;
        }
    }
    for size in [bone + 61, body * 2 + 97] {
        for _ in 0..file.u32()? {
            file.texts(2)?;
            file.take(size)?;
        }
    }
    Ok(())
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
