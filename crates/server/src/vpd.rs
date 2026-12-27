//! Pose files. MMD reads them by fixed line positions and crashes on any other layout,
//! so it only gets files that are written here.

use std::fmt::Write;

use anyhow::{Context, Result, ensure};
use encoding_rs::SHIFT_JIS;

const MAGIC: &str = "Vocaloid Pose Data file";

#[derive(Debug, PartialEq)]
pub(crate) struct Pose {
    model: String,
    /// Bone names with position and rotation.
    pub(crate) bones: Vec<(String, [f32; 7])>,
}

impl Pose {
    pub(crate) fn read(bytes: &[u8]) -> Result<Self> {
        let text = SHIFT_JIS.decode(bytes).0;
        let mut rest = text.strip_prefix(MAGIC).context("the header is wrong")?;
        let mut line = || -> Result<&str> {
            rest = rest.trim_start();
            let (line, next) = rest.split_once('\n').context("it is cut short")?;
            rest = next;
            Ok(line.split("//").next().unwrap_or("").trim().trim_end_matches(';'))
        };
        let model = line()?.to_owned();
        let count: usize = line()?.trim().parse().context("the bone count is wrong")?;
        let mut bones = Vec::new();
        for _ in 0..count {
            let (_, bone) = rest.split_once('{').context("it is cut short")?;
            let (name, values) = bone.split_once('\n').context("it is cut short")?;
            let (values, next) = values.split_once('}').context("it is cut short")?;
            rest = next;
            let values: Vec<f32> = values
                .lines()
                .flat_map(|line| line.split("//").next().unwrap_or("").split([';', ',']))
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| value.parse().ok().filter(|value: &f32| value.is_finite()))
                .collect::<Option<_>>()
                .with_context(|| format!("the values of \"{}\" are wrong", name.trim()))?;
            let values = values.try_into().ok();
            let values =
                values.with_context(|| format!("\"{}\" needs 3 and 4 values", name.trim()))?;
            bones.push((name.trim().to_owned(), values));
        }
        Ok(Self { model, bones })
    }

    pub(crate) fn encode(&self) -> Result<Vec<u8>> {
        let count = self.bones.len();
        let mut text = format!("{MAGIC}\r\n\r\n{};\r\n{count};\r\n\r\n", self.model);
        for (index, (name, [x, y, z, rotation @ ..])) in self.bones.iter().enumerate() {
            // MMD uses the name as a format string.
            ensure!(
                !name.contains('%'),
                "MMD crashes on poses with a % in a bone name: \"{name}\""
            );
            let [i, j, k, w] = rotation;
            write!(
                text,
                "Bone{index}{{{name}\r\n  {x:.6},{y:.6},{z:.6};\r\n  \
                 {i:.6},{j:.6},{k:.6},{w:.6};\r\n}}\r\n\r\n"
            )?;
        }
        Ok(SHIFT_JIS.encode(&text).0.into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_layout_becomes_the_one_mmd_reads() {
        let compact = "Vocaloid Pose Data file\nmiku.osm;\n2;\nBone0\n{頭\n1,2,3;0,0,0,1;}\n\
                       Bone1{a;b\n0,0,0; // move\n0,0,1,0;\n}";
        let pose = Pose::read(&SHIFT_JIS.encode(compact).0).unwrap();
        assert_eq!(pose.bones[0], ("頭".into(), [1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0]));
        let written = pose.encode().unwrap();
        let start = "Vocaloid Pose Data file\r\n\r\nmiku.osm;\r\n2;\r\n\r\nBone0{頭\r\n  \
                     1.000000,2.000000,3.000000;\r\n  0.000000,0.000000,0.000000,1.000000;\r\n}\r\n\
                     \r\nBone1{";
        assert!(written.starts_with(&SHIFT_JIS.encode(start).0));
        assert_eq!(Pose::read(&written).unwrap(), pose);

        let percent = compact.replace('頭', "100%");
        assert!(Pose::read(percent.as_bytes()).unwrap().encode().is_err());
    }
}
