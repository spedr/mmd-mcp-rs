# mmd-mcp-rs

An MCP server that drives MikuMikuDance 9.32 x64 from the inside: no visible
dialogs, no synthetic input, and MMD stays usable by the person in front of it.

Coding agents are first-class users. Keep tools few, predictable and
inspectable: typed inputs, exact errors that say what to do next, and answers
small enough to read.

## Layout

- `crates/protocol`: messages between the two halves.
- `crates/bridge`: the DLL that runs inside MMD. Only mechanism: read state, run
  UI steps, answer dialogs.
- `crates/server`: the `mmd-mcp-rs` executable. Policy: tools, validation, units,
  motion files.
- `docs/design.md`: how it works and why. `docs/mmd-9.32.md`: what we know about
  MMD's internals. Update both with the code they describe.
- `README.md`: for people who use the server. `README.ja.md` is its translation; change
  them together.

## Code

- Before 1.0, change APIs freely, update every caller, and
  delete what you replace. No compatibility shims, legacy fallbacks or checks
  for impossible states.
- Validate untrusted input where it enters; trust the types after that.
- Code should read without comments. Write a short one only for what the code
  cannot show, such as an MMD quirk.
- Fix root causes, not symptoms.
- The bridge runs in someone's MMD, next to unsaved work. A panic must not
  unwind into MMD, hooks must pass through outside a run, and state must only be
  touched on the UI thread.
- Edit through MMD's own commands. Write memory directly only where MMD has no
  command for it, and record why in `docs/mmd-9.32.md`.
- Verify an offset or control ID in a running MMD before relying on it.

## Tool descriptions

- Write for an agent that sees nothing else: what the tool does, what it returns, and
  which tool to use instead. Give units, ranges and defaults in words.
- Check every fact and example in a running MMD. Agents copy them.
- Keep schemas below 5,000 bytes and annotations exact; `docs/design.md` says why.

## Tests

Keep the suite small. Each test protects behavior that could plausibly break.

- **Smoke**: fast and self-contained, run by `cargo test`.
- **Regression**: drives a real MMD with the samples that ship with it. Close MMD
  first; the suite starts its own and never touches an open one.

  ```sh
  MMD_EXE='C:\path\to\MikuMikuDance.exe' cargo test --test regression -- --nocapture
  ```

  Run it after any change to the bridge or to the steps the server sends.

Never stop MMD by image name; it may be the user's. Use the process ID you
started.

## Checks

Run `./scripts/check.sh` before finishing any change. If a lint is wrong for a
line, use `#[expect(lint, reason = "...")]` there.

## Releases

1. Set `version` in `Cargo.toml`, run the checks and the regression suite, and push.
2. Push a tag such as `v0.1.0`. The release workflow builds the zip and attaches it to
   a draft release.
3. Download that zip, try it with MMD, then write the notes and publish the draft.

`./scripts/package.sh` builds the same zip in `target/dist`. It needs `cargo-about`,
which collects the licenses of the dependencies.
