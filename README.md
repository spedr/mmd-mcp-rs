# mmd-mcp

An MCP server that lets AI agents drive MikuMikuDance: load models and motions,
write keys, set up cameras and lights, take pictures and export videos.

It loads a small DLL into MMD and works from there, on MMD's own UI thread. Files
load without a dialog ever appearing, thousands of keys are written in one call,
and undo, validation and the timeline on screen stay MMD's own.

## Requirements

- Windows x64
- MikuMikuDance **9.32 x64** (`MikuMikuDance_v932x64`). Other builds are refused,
  since the bridge depends on this one's memory layout.
- Rust, to build

## Setup

```sh
cargo build --release
```

This makes `target/release/mmd-mcp.exe` and `mmd_bridge.dll`. Keep them in the
same folder. Then register the server with your MCP client, passing the path to
MMD so that it can start it:

```json
{
  "mcpServers": {
    "mmd": {
      "command": "C:\\path\\to\\mmd-mcp.exe",
      "args": ["C:\\path\\to\\MikuMikuDance_v932x64\\MikuMikuDance.exe"]
    }
  }
}
```

An MMD that is already open is used as it is, with whatever is loaded in it. If
MMD runs as administrator, the server must too.

## Tools

| Tool | Purpose |
| --- | --- |
| `launch` | Start MMD, or attach to a running one |
| `get_scene` | Models, accessories, camera, light, playback, files and settings |
| `get_model` | Find a model's bones, morphs, IK and outer parent bones by name |
| `get_pose` | Bone offsets, rotations and world positions at the current frame |
| `read_keys` | Read timeline keys |
| `write_model_keys` | Write bone, morph, visibility and IK keys |
| `write_scene_keys` | Write camera, light, shadow, gravity and accessory keys |
| `edit_keys` | Delete, copy, mirror, transform or retime keys in bulk |
| `load` | Projects, models, accessories, motions, poses, lip-sync, audio and backgrounds |
| `save` | Projects, motions and poses |
| `set_timeline` | Current frame and playback |
| `change_settings` | Display, physics, frame rate and output settings |
| `edit_model`, `edit_accessory` | Order, edge, blending and outer parents |
| `capture` | Pictures of the scene or of the MMD window |
| `export_video` | AVI export with any installed codec |
| `run_command` | Undo, new project, deletion, pose registration, frame insertion and more |

Positions are in MMD units, rotations in the degrees MMD's panels show, and time
in frames at 30 per second.

Not covered: Kinect capture, window layout, and MMD's model authoring menu (English
names, toon textures, physics bodies). MikuMikuEffect is untested.

## Safety

- The server never replaces a file, or drops unsaved changes, unless told to. That
  includes a pose you have changed on screen but not registered.
- Model, motion and pose files are checked before loading, since a damaged one can
  crash MMD.
- MMD's yes/no questions are accepted, and their text is returned to the agent.
- You can keep using MMD. Dialogs that you open are yours to answer; tools report
  them or wait for them.
- MMD closes the open project before it reads another. If that one fails to load,
  nothing is left open.

See [docs/design.md](docs/design.md) for how it works and [AGENTS.md](AGENTS.md)
for development.
