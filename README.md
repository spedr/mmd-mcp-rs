# mmd-mcp

English | [日本語](https://github.com/spedr/mmd-mcp-rs/blob/main/README.ja.md)

An MCP server for MikuMikuDance. AI agents can load models and motions, write
keyframes, take pictures and export videos. It runs inside MMD, so no dialogs pop up
and MMD stays usable while the agent works.

## Install

You need 64-bit Windows and [MikuMikuDance](https://sites.google.com/view/vpvp/)
**9.32 x64**. No other version works.

1. Extract the zip from the
   [latest release](https://github.com/spedr/mmd-mcp-rs/releases/latest). Keep both
   files in the same folder.
2. Add the server to your MCP client, with your own paths:

```json
{
  "mcpServers": {
    "mmd": {
      "command": "C:\\mmd-mcp\\mmd-mcp.exe",
      "args": ["C:\\MikuMikuDance_v932x64\\MikuMikuDance.exe"]
    }
  }
}
```

Or in Claude Code:

```powershell
claude mcp add --scope user mmd "C:\mmd-mcp\mmd-mcp.exe" "C:\MikuMikuDance_v932x64\MikuMikuDance.exe"
```

Then ask for something: "Load Miku from UserFile\Model, make her nod twice, and show
me pictures." If MMD is already open, the agent works in that window.

## Tools

- **Look**: `get_scene`, `get_model`, `get_pose`, `read_keys`, `capture`
- **Animate**: `write_model_keys`, `write_scene_keys`, `edit_keys`
- **Files**: `load`, `save`, `export_video`
- **MMD**: `launch`, `set_timeline`, `change_settings`, `edit_model`, `edit_accessory`,
  `run_command`

MikuMikuEffect is untested.

## Good to know

- Save first. MMD cannot undo camera, light, gravity or accessory keyframes.
- Files are not overwritten, and unsaved changes are not dropped, unless the agent
  explicitly says so.
- If MMD runs as administrator, your MCP client must too.
- The server loads `mmd_bridge.dll` into MMD, and the files are not signed. Security
  software may object.

## Build

`cargo build --release` puts both files in `target\release`. See
[how it works](https://github.com/spedr/mmd-mcp-rs/blob/main/docs/design.md) and
[how to contribute](https://github.com/spedr/mmd-mcp-rs/blob/main/AGENTS.md).

[MIT license](https://github.com/spedr/mmd-mcp-rs/blob/main/LICENSE). Unofficial; MMD is
not included.
