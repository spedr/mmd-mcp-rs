<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/spedr/mmd-mcp-rs/main/docs/assets/logo-dark.svg">
    <img src="https://raw.githubusercontent.com/spedr/mmd-mcp-rs/main/docs/assets/logo-light.svg" alt="mmd-mcp" width="440">
  </picture>
</h1>

English | [日本語](https://github.com/spedr/mmd-mcp-rs/blob/main/README.ja.md)

**A fast, low-friction MikuMikuDance driver for AI agents.**

Agents can load models and motions, write keyframes, take pictures and export videos.
The server runs inside MMD:

- **Fast**: Miku loads in about half a second, and 1,000 keyframes are written in 0.15.
- **Low friction**: no dialogs to click through, nothing to install besides two files,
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

## Credits

Inspired by [BeamManP/mmd-mcp](https://github.com/BeamManP/mmd-mcp), a Python MCP server
for MMD that also edits MikuMikuEffect settings.

[MIT license](https://github.com/spedr/mmd-mcp-rs/blob/main/LICENSE). Unofficial; MMD is
not included.
