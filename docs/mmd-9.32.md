# MMD 9.32 x64 internals

Facts about `MikuMikuDance.exe` with SHA-256
`07516fd3bf1e6b1339836b6773a156f61bdd6f848eeb621fdda012375df313a1`, found by
disassembly and verified in a running MMD. Addresses are relative to the module
base. `crates/bridge/src/layout.rs` holds the offsets the bridge uses.

## Code

- `0x1445f8` points to the main structure, null until startup is done.
- The main loop's `PeekMessageA` call returns to `0xdb46b`. The time of the last
  frame is written to main+`0xa1bb8` right before each frame is computed.
- `WM_COMMAND` is handled at `0x3f550`. Menu items and controls share one ID space.
- Numeric edits commit when they receive `WM_KEYDOWN` with `VK_RETURN`. MMD
  subclasses exactly the edits for which this matters.

## Timelines

Every track is a singly linked list in a preallocated array: frame at `+0`,
previous index at `+4`, next index at `+8`, with 0 ending the list. The first
slots are the heads, one per bone or morph, always at frame 0. A model has room for
600,000 bone, 20,000 morph and 1,000 display keys, and a scene for 10,000 of each kind,
all including the heads. MMD reads the slot past the end before it checks the limit, so a
model with one key too many corrupts memory. In scenes, it drops the key. Interpolation is
stored as four rows, x1, y1, x2, y2, with one column per channel.

## Units in memory

| Value | Memory | Panel |
| --- | --- | --- |
| Camera distance | negative | positive |
| Camera X rotation | radians, negated | degrees |
| Light color | 0 to 1, in steps of 1/256 | 0 to 255 |
| Self shadow distance | `(10000 - panel) / 100000` | 0 to 9999 |
| Perspective flag | 1 means orthographic | |
| Bone rotation | quaternion x, y, z, w | `Ry(-y) * Rx(x) * Rz(-z)` in degrees |

## Quirks

- With a model selected, MMD renders from a free editing view without shadows.
  Camera tracking (menu 247) applies the camera keys but not the shadows, so
  pictures need camera mode.
- Selecting a model with a long motion can be slow: 1.6 s for the YYB Miku with a
  6,580-frame motion, but 0.3 s without the motion or for lighter models with more
  keys.
- A camera key that follows a bone uses its position as the camera's offset along
  the view axes and ignores its distance.
- The calculation order counts from 1 after loading and from 0 after the order
  dialog. The draw order always counts from 1, and is the index of a model in
  every model list except the one in the outer parent dialog, which uses slots.
- Bone lists leave out bones of type 7 and those above 8.
- In motion files, a bone key with physics off has `63 0f` in bytes 2 and 3 of its
  interpolation. The values these replace are read from the later copies.
- Motion files are inserted at the current frame.
- A display key in a motion file must list at least one IK bone. For an empty list, MMD
  skips the allocation (`0x6e69c`) but still frees the pointer (`0x6e778`), which is the
  one of the key before, and dies with heap corruption. It saves such files itself for
  models without IK. Bones that the model does not have are ignored, so the server
  lists one of those.
- Motions save the selected keys, and poses the selected bones.
- Exports begin on the frame after their command.
- During playback the current frame is not updated; main+`0x9f540` holds the time
  in seconds.
- Typing a frame number drops unregistered poses, even for the current frame. So do
  loading a motion, undo, and starting playback. Selecting another model, taking a
  picture and changing settings do not.
- MMD clears its modified flag when a save fails. The bridge sets it again in
  memory, since no command does.
- Opening a project closes the current one first. A missing model can be skipped, but
  MMD gives up on the project if a missing accessory is not replaced. A file without
  the right header changes the project path and nothing else.
- Undo covers bone keys only, not morph, display and scene keys.
- Accessory values are read from the panel with at most 7 characters.
- The frame box takes seven digits.

## Files that break MMD

MMD trusts its files, also those from its own dialogs. The server refuses these, or loads
a corrected copy:

- **All**: files that are cut short.
- **Models**: an index past the end of its list. -1 is fine, except for an IK target and
  the bodies of a joint. No bones, no materials, or fewer than two display frames in a
  `.pmx`. More than 1,662 visible bones, or 256 morphs in display frames.
- **Motions**: a missing count at the end, as in camera motions from before self shadow,
  adds a key from uninitialized memory. Values that are not numbers.
- **Poses**: any layout but MMD's own, which has a blank line after the count and `{` after
  the bone number. A `%` in a bone name, which is used as a format string.
- **Lip-sync**: MMD searches the song text for `[EventList]`, `[ID#0001]`, `Length=`,
  `LyricHandle=` and the lyric, in this order, and loops forever if one is missing.
  Lyrics of 8 bytes or with a `%`, and songs with a single note, crash it.
- **Audio**: a block size or sample rate of 0, a length above 2 GiB, or no data. The
  length `ffffffff`, from programs that write to a pipe, is fine.
