//! MMD's key tables have a fixed size. It checks the end of a table only after it has
//! read and written past it, so nothing may add more keys than fit.

use std::collections::BTreeSet;

use anyhow::{Result, ensure};
use mmd_protocol::{KeyKind, KeyQuery, Keys};

use crate::mmd::Mmd;

/// Names and frames of keys; the name is empty for kinds without one.
pub(crate) type Places = BTreeSet<(String, u32)>;

/// The most keys of a kind, counting the one that every bone and morph has at frame 0.
const fn capacity(kind: KeyKind) -> usize {
    match kind {
        KeyKind::Bone => 600_000,
        KeyKind::Morph => 20_000,
        KeyKind::Display => 1_000,
        KeyKind::Camera
        | KeyKind::Light
        | KeyKind::Shadow
        | KeyKind::Gravity
        | KeyKind::Accessory => 10_000,
    }
}

const fn all(model: Option<u8>, kinds: Vec<KeyKind>, names: Option<Vec<String>>) -> KeyQuery {
    KeyQuery { model, kinds, names, accessory: None, first: 0, last: u32::MAX }
}

/// Checks that keys at these places fit, some of which may replace others.
pub(crate) fn for_keys(
    mmd: &mut Mmd,
    model: Option<u8>,
    kind: KeyKind,
    new: &Places,
) -> Result<()> {
    if new.is_empty() {
        return Ok(());
    }
    let existing = mmd.count(all(model, vec![kind], None))?;
    if existing + new.len() <= capacity(kind) {
        return Ok(());
    }
    // Reading all keys is slow, so look for replaced ones only when it matters.
    let names: BTreeSet<&String> = new.iter().map(|(name, _)| name).collect();
    let names = matches!(kind, KeyKind::Bone | KeyKind::Morph)
        .then(|| names.into_iter().cloned().collect());
    let old = places(mmd.keys(all(model, vec![kind], names))?);
    ensure_fits(kind, existing + new.difference(&old).count())
}

/// Checks that this many more keys fit.
pub(crate) fn for_more(
    mmd: &mut Mmd,
    model: Option<u8>,
    kind: KeyKind,
    added: usize,
) -> Result<()> {
    // Every accessory has a table of its own, which only it can fill.
    if added == 0 || kind == KeyKind::Accessory {
        return Ok(());
    }
    ensure_fits(kind, mmd.count(all(model, vec![kind], None))? + added)
}

fn ensure_fits(kind: KeyKind, total: usize) -> Result<()> {
    let capacity = capacity(kind);
    let name = format!("{kind:?}").to_lowercase();
    let owner = match kind {
        KeyKind::Bone | KeyKind::Morph | KeyKind::Display => "a model",
        _ => "a scene",
    };
    ensure!(
        total <= capacity,
        "MMD has room for {capacity} {name} keys in {owner}, and this would make {total}; \
         nothing was changed"
    );
    Ok(())
}

fn places(keys: Keys) -> Places {
    let unnamed = |frame| (String::new(), frame);
    let bones = keys
        .bones
        .into_iter()
        .flat_map(|track| track.keys.into_iter().map(move |key| (track.name.clone(), key.frame)));
    let morphs = keys
        .morphs
        .into_iter()
        .flat_map(|track| track.keys.into_iter().map(move |key| (track.name.clone(), key.frame)));
    bones
        .chain(morphs)
        .chain(keys.display.into_iter().map(|key| unnamed(key.frame)))
        .chain(keys.camera.into_iter().map(|key| unnamed(key.frame)))
        .chain(keys.light.into_iter().map(|key| unnamed(key.frame)))
        .chain(keys.shadow.into_iter().map(|key| unnamed(key.frame)))
        .collect()
}
