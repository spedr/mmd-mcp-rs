//! Reads MMD's state directly from its structures.

use mmd_protocol::{
    Accessory, AccessoryKey, AccessoryState, Bone, BoneKey, BonePose, Camera, CameraKey, Curves,
    DisplayKey, Gravity, GravityKey, IkState, KeyKind, KeyQuery, Keys, Light, LightKey, Model,
    ModelSummary, Morph, MorphKey, Playback, Read, Response, STARTING, Scene, ShadowKey, Track,
};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetDlgItem, GetMenu, GetMenuItemCount, GetMenuItemID, GetMenuState, GetSubMenu, HMENU,
    MF_BYPOSITION, MF_CHECKED,
};

use crate::layout::{self, Address, SLOTS, model as field, state, stride};
use crate::ui;

/// Fields of accessory objects.
pub(crate) const ACCESSORY_ORDER: usize = 0x4ad;

pub(crate) fn answer(request: &Read) -> Result<Response, String> {
    let main = layout::main().ok_or(STARTING)?;
    Ok(match request {
        Read::Scene => Response::Scene(Box::new(scene(main))),
        Read::Model { slot } => Response::Model(describe(model(main, *slot)?)),
        Read::Pose { slot } => Response::Pose(pose(model(main, *slot)?)),
        Read::Keys(query) => Response::Keys(keys(main, query)?),
        Read::Count(query) => Response::Count(count(main, query)?),
    })
}

pub(crate) fn model(main: Address, slot: u8) -> Result<Address, String> {
    main.follow(state::MODELS + usize::from(slot) * 8)
        .filter(|_| slot < SLOTS)
        .ok_or_else(|| format!("no model in slot {slot}"))
}

pub(crate) fn accessory(main: Address, slot: u8) -> Result<Address, String> {
    main.follow(state::ACCESSORIES + usize::from(slot) * 8)
        .filter(|_| slot < SLOTS)
        .ok_or_else(|| format!("no accessory in slot {slot}"))
}

fn scene(main: Address) -> Scene {
    let window = layout::window(main);
    let mut models: Vec<_> = (0..SLOTS)
        .filter_map(|slot| Some((slot, model(main, slot).ok()?)))
        .map(|(slot, model)| ModelSummary {
            slot,
            name: model.text::<50>(field::NAME),
            name_en: model.text::<50>(field::NAME_EN),
            path: model.wide::<256>(field::PATH),
            visible: model.flag(field::VISIBLE),
            unregistered: model.follow(field::UNREGISTERED).is_some_and(|flags| {
                (0..model.get::<u32>(field::BONE_COUNT) as usize).any(|index| flags.flag(index))
            }),
            draw_order: model.get(field::DRAW_ORDER),
            calculation_order: model.get(field::CALCULATION_ORDER),
            bones: model.get(field::BONE_COUNT),
            morphs: model.get(field::MORPH_COUNT),
            last_frame: model.get(field::LAST_FRAME),
        })
        .collect();
    // MMD counts from 1 when it loads a model and from 0 when it reorders them.
    let orders: Vec<u8> = models.iter().map(|model| model.calculation_order).collect();
    for model in &mut models {
        let before = orders.iter().filter(|&&order| order < model.calculation_order);
        model.calculation_order = before.count() as u8 + 1;
    }
    let accessories: Vec<_> = (0..SLOTS)
        .filter_map(|slot| Some((slot, accessory(main, slot).ok()?)))
        .map(|(slot, item)| Accessory {
            slot,
            name: item.text::<100>(0x248),
            path: item.wide::<256>(0x2ac),
            draw_order: item.get(ACCESSORY_ORDER),
            additive: item.flag(0x4ae),
            state: AccessoryState {
                position: item.get(0x224),
                rotation: item.get::<[f32; 3]>(0x230).map(f32::to_degrees),
                scale: item.get(0x23c),
                opacity: item.get(0x4b0),
                visible: item.flag(0x220),
                shadow: item.flag(0x4ac),
                parent: attachment(main, item.get(0x240), item.get(0x244)),
            },
        })
        .collect();
    let selected_model = main.get(state::SELECTED_MODEL);
    let selected_accessory = main.get(state::SELECTED_ACCESSORY);
    Scene {
        window: window as u64,
        project: main.wide::<256>(state::PROJECT_PATH),
        modified: main.flag(state::MODIFIED),
        recording: main.flag(state::RECORDING),
        frame: if main.flag(state::PLAYING) {
            (main.get::<f32>(state::PLAYBACK_SECONDS) * 30.0) as u32
        } else {
            main.get(state::FRAME)
        },
        output_size: main.get(state::OUTPUT_SIZE),
        selected_model: (!main.flag(state::CAMERA_MODE)).then_some(selected_model),
        selected_accessory: accessories
            .iter()
            .any(|item| item.slot == selected_accessory)
            .then_some(selected_accessory),
        models,
        accessories,
        camera: camera(main),
        light: Light {
            color: panel_color(main.get(state::LIGHT_COLOR)),
            direction: main.get(state::LIGHT_DIRECTION),
        },
        gravity: Gravity {
            acceleration: main.get(state::GRAVITY_ACCELERATION),
            direction: main.get(state::GRAVITY_DIRECTION),
            noise: main.flag(state::GRAVITY_NOISE_ON).then(|| main.get(state::GRAVITY_NOISE)),
        },
        playback: Playback {
            playing: main.flag(state::PLAYING),
            repeat: ui::checked(window, 411),
            first: number(window, 409),
            last: number(window, 410),
        },
        audio: main.wide::<256>(state::AUDIO_PATH),
        background_image: main.wide::<256>(state::IMAGE_PATH),
        background_video: main.wide::<256>(state::VIDEO_PATH),
        ground_shadow_brightness: main.get(state::GROUND_SHADOW),
        edge_color: main.get(state::EDGE_COLOR),
        checked_menus: {
            let mut checked = Vec::new();
            // SAFETY: `window` is MMD's main window.
            collect_checked(unsafe { GetMenu(window) }, &mut checked);
            checked
        },
    }
}

fn number(window: HWND, id: i32) -> Option<u32> {
    // SAFETY: `window` is MMD's main window.
    ui::window_text(unsafe { GetDlgItem(window, id) }).trim().parse().ok()
}

fn collect_checked(menu: HMENU, checked: &mut Vec<u16>) {
    // SAFETY: positions stay below the item count of a live menu.
    unsafe {
        for position in 0..GetMenuItemCount(menu) {
            let child = GetSubMenu(menu, position);
            if !child.is_null() {
                collect_checked(child, checked);
            } else if GetMenuState(menu, position as u32, MF_BYPOSITION) & MF_CHECKED != 0 {
                checked.push(GetMenuItemID(menu, position) as u16);
            }
        }
    }
}

fn camera_degrees([x, y, z]: [f32; 3]) -> [f32; 3] {
    [-x, y, z].map(f32::to_degrees)
}

fn panel_color(color: [f32; 3]) -> [f32; 3] {
    color.map(|channel| channel * 256.0)
}

fn camera(main: Address) -> Camera {
    let follow = attachment(main, main.get(state::FOLLOW_MODEL), main.get(state::FOLLOW_BONE));
    let mut position: [f32; 3] = main.get(state::CAMERA_TARGET);
    if follow.is_none() {
        let [x, y]: [f32; 2] = main.get(state::CAMERA_PAN);
        position[0] += x;
        position[1] += y;
    }
    Camera {
        distance: -main.get::<f32>(state::CAMERA_DISTANCE),
        position,
        rotation: camera_degrees(main.get(state::CAMERA_ANGLE)),
        fov: main.get(state::FOV),
        perspective: !main.flag(state::PERSPECTIVE),
        follow,
    }
}

fn attachment(main: Address, slot: i32, bone: i32) -> Option<(u8, String)> {
    let slot = u8::try_from(slot).ok()?;
    let model = model(main, slot).ok()?;
    Some((slot, bone_name(model, u32::try_from(bone).ok()?)?))
}

fn table(owner: Address, pointer: usize, count: u32, stride: usize) -> Vec<Address> {
    let Some(start) = owner.follow(pointer) else {
        return Vec::new();
    };
    (0..count as usize).map(|index| start.offset(index * stride)).collect()
}

fn bones(model: Address) -> Vec<Address> {
    table(model, field::BONES, model.get(field::BONE_COUNT), stride::BONE)
}

fn morphs(model: Address) -> Vec<Address> {
    table(model, field::MORPHS, model.get(field::MORPH_COUNT), stride::MORPH)
}

fn bone_name(model: Address, index: u32) -> Option<String> {
    bones(model).get(index as usize).map(|bone| bone.text::<20>(0))
}

/// The position of a bone in the lists that omit hidden bones.
pub(crate) fn listed_bone(model: Address, name: &str) -> Result<u32, String> {
    let listed = bones(model).into_iter().filter(|bone| !matches!(bone.get::<u8>(0x1ec), 7 | 9..));
    listed
        .map(|bone| bone.text::<20>(0))
        .position(|bone| bone == name)
        .map(|index| index as u32)
        .ok_or_else(|| format!("the model has no visible bone \"{name}\""))
}

pub(crate) fn ik_names(model: Address) -> Vec<String> {
    table(model, field::IK, model.get(field::IK_COUNT), stride::IK)
        .iter()
        .map(|ik| bone_name(model, ik.get(0)).unwrap_or_default())
        .collect()
}

fn ik_states(model: Address, enabled: impl Fn(usize) -> bool) -> Vec<IkState> {
    let states = ik_names(model).into_iter().enumerate();
    states.map(|(index, name)| IkState { name, enabled: enabled(index) }).collect()
}

fn describe(model: Address) -> Model {
    let chains = table(model, field::IK, model.get(field::IK_COUNT), stride::IK);
    let parents = table(
        model,
        field::OUTER_PARENTS,
        model.get(field::OUTER_PARENT_COUNT),
        stride::OUTER_PARENT,
    );
    Model {
        name: model.text::<50>(field::NAME),
        bones: bones(model)
            .iter()
            .map(|bone| Bone {
                name: bone.text::<20>(0),
                name_en: bone.text::<20>(0x14),
                kind: bone.get(0x1ec),
            })
            .collect(),
        morphs: morphs(model)
            .iter()
            .map(|morph| Morph {
                name: morph.text::<20>(0),
                name_en: morph.text::<20>(0x14),
                panel: morph.get(0x60),
                weight: morph.get(0x38),
            })
            .collect(),
        ik: ik_states(model, |index| chains[index].flag(0x1a)),
        outer_parent_bones: parents
            .iter()
            .filter_map(|parent| bone_name(model, parent.get(0)))
            .collect(),
    }
}

fn pose(model: Address) -> Vec<BonePose> {
    let unregistered = model.follow(field::UNREGISTERED);
    bones(model)
        .iter()
        .enumerate()
        .map(|(index, bone)| {
            let matrix: [[f32; 4]; 4] = bone.get(0x3c);
            let rest: [f32; 3] = bone.get(0x13c);
            BonePose {
                name: bone.text::<20>(0),
                position: bone.get(0x148),
                rotation: bone.get(0x154),
                world: std::array::from_fn(|axis| {
                    (0..3).map(|row| rest[row] * matrix[row][axis]).sum::<f32>() + matrix[3][axis]
                }),
                unregistered: unregistered.is_some_and(|flags| flags.flag(index)),
            }
        })
        .collect()
}

/// A timeline: records of one size linked by index, starting at `head`.
struct Timeline {
    name: String,
    records: Address,
    stride: usize,
    head: usize,
    selected: usize,
}

impl Timeline {
    fn iter(&self) -> impl Iterator<Item = Address> + '_ {
        let record = |index: usize| self.records.offset(index * self.stride);
        std::iter::successors(Some(record(self.head)), move |key| {
            let next = key.get::<u32>(8) as usize;
            (next != 0).then(|| record(next))
        })
    }

    fn range(&self, query: &KeyQuery) -> impl Iterator<Item = Address> + '_ {
        let (first, last) = (query.first, query.last);
        self.iter()
            .skip_while(move |key| key.get::<u32>(0) < first)
            .take_while(move |key| key.get::<u32>(0) <= last)
    }
}

fn target(main: Address, query: &KeyQuery) -> Result<Address, String> {
    model(main, query.model.ok_or("bone, morph and display keys need a model")?)
}

fn timelines(main: Address, query: &KeyQuery, kind: KeyKind) -> Result<Vec<Timeline>, String> {
    let single = |owner: Address, pointer, stride, selected| {
        let records = owner.follow(pointer);
        records.map(|records| Timeline { name: String::new(), records, stride, head: 0, selected })
    };
    let named = |model: Address, items: Vec<Address>, pointer, stride, selected| {
        let Some(records) = model.follow(pointer) else {
            return Vec::new();
        };
        let wanted = |name: &String| query.names.as_ref().is_none_or(|names| names.contains(name));
        let items = items.iter().map(|item| item.text::<20>(0)).enumerate();
        items
            .filter(|(_, name)| wanted(name))
            .map(|(head, name)| Timeline { name, records, stride, head, selected })
            .collect()
    };
    Ok(match kind {
        KeyKind::Bone => {
            let model = target(main, query)?;
            named(model, bones(model), field::BONE_KEYS, stride::BONE_KEY, 0x38)
        }
        KeyKind::Morph => {
            let model = target(main, query)?;
            named(model, morphs(model), field::MORPH_KEYS, stride::MORPH_KEY, 0x10)
        }
        KeyKind::Display => {
            let model = target(main, query)?;
            single(model, field::DISPLAY_KEYS, stride::DISPLAY_KEY, 0x18).into_iter().collect()
        }
        KeyKind::Camera => {
            single(main, state::CAMERA_KEYS, stride::CAMERA_KEY, 0x48).into_iter().collect()
        }
        KeyKind::Light => {
            single(main, state::LIGHT_KEYS, stride::LIGHT_KEY, 0x24).into_iter().collect()
        }
        KeyKind::Shadow => {
            single(main, state::SHADOW_KEYS, stride::SHADOW_KEY, 0x14).into_iter().collect()
        }
        KeyKind::Gravity => {
            single(main, state::GRAVITY_KEYS, stride::GRAVITY_KEY, 0x21).into_iter().collect()
        }
        KeyKind::Accessory => (0..SLOTS)
            .filter(|slot| query.accessory.is_none_or(|wanted| wanted == *slot))
            .filter_map(|slot| {
                let item = accessory(main, slot).ok()?;
                let pointer = state::ACCESSORY_KEYS + usize::from(slot) * 8;
                let timeline = single(main, pointer, stride::ACCESSORY_KEY, 0x18)?;
                Some(Timeline { name: item.text::<100>(0x248), ..timeline })
            })
            .collect(),
    })
}

fn keys(main: Address, query: &KeyQuery) -> Result<Keys, String> {
    let mut keys = Keys::default();
    for &kind in &query.kinds {
        for timeline in timelines(main, query, kind)? {
            let range = timeline.range(query);
            match kind {
                KeyKind::Bone => push_track(&mut keys.bones, &timeline, range.map(bone_key)),
                KeyKind::Morph => push_track(
                    &mut keys.morphs,
                    &timeline,
                    range.map(|key| MorphKey { frame: key.get(0), weight: key.get(0xc) }),
                ),
                KeyKind::Display => {
                    let model = target(main, query)?;
                    keys.display.extend(range.map(|key| DisplayKey {
                        frame: key.get(0),
                        visible: key.flag(0xc),
                        ik: ik_states(model, |index| {
                            key.follow(0x10).is_none_or(|flags| flags.flag(index))
                        }),
                    }));
                }
                KeyKind::Camera => keys.camera.extend(range.map(|key| camera_key(main, key))),
                KeyKind::Light => keys.light.extend(range.map(|key| LightKey {
                    frame: key.get(0),
                    light: Light { direction: key.get(0xc), color: panel_color(key.get(0x18)) },
                })),
                KeyKind::Shadow => keys.shadow.extend(range.map(|key| ShadowKey {
                    frame: key.get(0),
                    mode: key.get(0xc),
                    distance: 10_000.0 - key.get::<f32>(0x10) * 100_000.0,
                })),
                KeyKind::Gravity => keys.gravity.extend(range.map(|key| GravityKey {
                    frame: key.get(0),
                    gravity: Gravity {
                        acceleration: key.get(0xc),
                        direction: key.get(0x10),
                        noise: key.flag(0x20).then(|| key.get(0x1c)),
                    },
                })),
                KeyKind::Accessory => push_track(
                    &mut keys.accessories,
                    &timeline,
                    range.map(|key| accessory_key(main, key)),
                ),
            }
        }
    }
    Ok(keys)
}

fn count(main: Address, query: &KeyQuery) -> Result<usize, String> {
    let mut count = 0;
    for &kind in &query.kinds {
        for timeline in timelines(main, query, kind)? {
            count += timeline.range(query).count();
        }
    }
    Ok(count)
}

fn push_track<K>(tracks: &mut Vec<Track<K>>, timeline: &Timeline, keys: impl Iterator<Item = K>) {
    let keys: Vec<K> = keys.collect();
    if !keys.is_empty() {
        tracks.push(Track { name: timeline.name.clone(), keys });
    }
}

/// Curves are stored as `x1`, `y1`, `x2`, `y2` rows with a column per channel.
fn curves<const N: usize>(key: Address, offset: usize) -> Curves<N> {
    let rows: [[u8; N]; 4] = key.get(offset);
    std::array::from_fn(|channel| rows.map(|row| row[channel]))
}

fn bone_key(key: Address) -> BoneKey {
    BoneKey {
        frame: key.get(0),
        position: key.get(0x1c),
        rotation: key.get(0x28),
        physics: !key.flag(0x39),
        curves: curves(key, 0xc),
    }
}

fn camera_key(main: Address, key: Address) -> CameraKey {
    CameraKey {
        frame: key.get(0),
        camera: Camera {
            distance: -key.get::<f32>(0xc),
            position: key.get(0x10),
            rotation: camera_degrees(key.get(0x1c)),
            fov: key.get::<i32>(0x44) as f32,
            perspective: !key.flag(0x40),
            follow: attachment(main, key.get(0x4c), key.get(0x50)),
        },
        curves: curves(key, 0x28),
    }
}

fn accessory_key(main: Address, key: Address) -> AccessoryKey {
    AccessoryKey {
        frame: key.get(0),
        state: AccessoryState {
            position: key.get(0x1c),
            rotation: key.get::<[f32; 3]>(0x28).map(f32::to_degrees),
            scale: key.get(0x34),
            opacity: key.get(0x38),
            visible: key.flag(0xc),
            shadow: key.flag(0xd),
            parent: attachment(main, key.get(0x10), key.get(0x14)),
        },
    }
}

/// Replaces the timeline selection and returns how many keys it now has.
pub(crate) fn select_keys(main: Address, query: &KeyQuery) -> Result<usize, String> {
    let all = KeyQuery { names: None, accessory: None, ..query.clone() };
    for &kind in selectable(query) {
        for timeline in timelines(main, &all, kind)? {
            timeline.iter().for_each(|key| key.set(timeline.selected, 0u8));
        }
    }
    let mut count = 0;
    for &kind in &query.kinds {
        for timeline in timelines(main, query, kind)? {
            for key in timeline.range(query) {
                key.set(timeline.selected, 1u8);
                count += 1;
            }
        }
    }
    Ok(count)
}

/// The kinds that share the panel, and so the delete command, with the query.
fn selectable(query: &KeyQuery) -> &'static [KeyKind] {
    if query.model.is_some() {
        &[KeyKind::Bone, KeyKind::Morph, KeyKind::Display]
    } else {
        &[KeyKind::Camera, KeyKind::Light, KeyKind::Shadow, KeyKind::Gravity, KeyKind::Accessory]
    }
}

/// Attaches a camera key to a bone, which motion files cannot express.
pub(crate) fn follow_bone(main: Address, frame: u32, slot: u8, name: &str) -> Result<(), String> {
    let bone = bones(model(main, slot)?)
        .iter()
        .position(|bone| bone.text::<20>(0) == name)
        .ok_or_else(|| format!("the model has no bone \"{name}\""))?;
    let query = KeyQuery {
        model: None,
        kinds: vec![KeyKind::Camera],
        names: None,
        accessory: None,
        first: frame,
        last: frame,
    };
    for timeline in timelines(main, &query, KeyKind::Camera)? {
        for key in timeline.range(&query) {
            key.set(0x4c, i32::from(slot));
            key.set(0x50, bone as i32);
        }
    }
    Ok(())
}
