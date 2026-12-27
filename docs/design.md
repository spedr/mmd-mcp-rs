# Design

```
MCP client --stdio--> mmd-mcp-rs.exe --named pipe--> mmd_bridge.dll (in MMD) --> MMD's UI thread
```

## Why in process

MMD has no automation interface. Driving it from outside means synthetic clicks,
waiting for dialogs to appear, and reading values back from edit boxes, which is
slow, fragile and takes over the desktop. From inside, a command is a function
call, a dialog is a value to fill in, and state is a memory read.

## Injection

The server checks the SHA-256 of the running executable against the supported
build, then loads the bridge with `CreateRemoteThread(LoadLibraryW)`. It loads a
copy named after the DLL's own hash from `%TEMP%\mmd-mcp-rs`, so a loaded bridge
never blocks a build, and the hash in the pipe name makes sure that a server only
talks to the bridge it was built with. The bridge stays loaded until MMD exits.

## Getting onto the UI thread

MMD's main loop calls `PeekMessageA` once per iteration. The bridge replaces that
import and serves queued requests when the caller is the main loop, which is
between frames, when no command or drawing is in progress. Nested message loops
call the same import from other addresses and are ignored.

If a dialog is open, the main loop does not run. The pipe thread notices that the
request was not picked up, withdraws it and reports the dialog. While it looks, it
must neither hold the queue nor send window messages: the UI thread may be busy,
and waiting for it while it waits for the queue would freeze MMD. Tool windows do
not stop the main loop, so only dialogs that disable their owner count.

## Runs

An edit is a `Run`: a list of UI steps, plus answers for the dialogs they open.
Steps send the same `WM_COMMAND` messages as MMD's menus and buttons, so MMD
applies its own checks, undo and redraws. A disabled control or an unexpected
dialog stops the run with an error. `Frames(n)` pauses the run until MMD has
rendered that many frames, without blocking its UI. A run's `cleanup` steps, such as
going back to the current frame, happen even if an earlier step failed.

While a run is active, these imports are answered in process:

| Import | Behavior |
| --- | --- |
| `GetOpenFileNameW`, `GetSaveFileNameW` | Return the run's next path |
| `DialogBoxParamA` | Create the dialog hidden, perform the answer's steps, return its result |
| `CreateDialogParamA` | Create the dialog hidden for `Step::Window` |
| `MessageBoxA`, `MessageBoxW` | Record the text and accept |
| `ChooseColorA` | Return the run's color |
| `CreateWindowExA`, `ShowWindow` | Keep MMD's export window off the desktop and unfocused |

Everything else passes through, so MMD behaves normally for its user. That holds
between the steps of a run too: when `PeekMessageA` returns a message, what MMD
does next is the user's input, and when it returns none, MMD computes a frame,
which is part of the run.

## Protecting work

- Changing the frame, writing keys and playing all drop a pose that was changed on
  screen but not registered. Tools that do so refuse while there is one.
- Names, frames and files are checked before a run starts, because MMD cannot roll
  back half of one.
- Success is judged by the result, such as the time of a saved file, not by the
  absence of an error.

## Keys

Reads walk the timelines in memory. Writes go through a temporary motion file
and MMD's own loader: one command inserts any number of keys. Three
kinds of data do not fit in a motion file: gravity and accessory keys are entered
in their panels, and the bone that a camera key follows is set in memory.

MMD matches bones and morphs in motion files by the first 15 bytes of their name,
so the server refuses names that would hit another bone. It also counts the keys first,
because MMD corrupts its memory when a table is full.

## Tools

Agents only know what the tool list tells them, and pay for it in every
conversation. The conventions come from Codex, Blender MCP, Playwright MCP and
GitHub's MCP server:

- Names start with a verb. Descriptions say what comes back and which other tool to
  use instead; fields give their unit, range and default in words, because some
  clients drop keywords such as `minimum` and `default`.
- A schema stays below 5,000 bytes. Codex strips all descriptions from larger ones,
  and then their definitions. `schema.rs` removes what the generator repeats, and a
  test enforces the limit.
- Annotations are exact. Codex asks for approval unless a tool is read-only, or is
  neither destructive nor open-world. Deletion is therefore in `run_command`, not in
  the edit tools, and `capture` never replaces a file.
- A parameter that would be ignored is an error.
- Descriptions belong on the tool or its fields. Those on input types are lost.
- Waits end after 45 seconds, before clients give up on the call.

## Limits

- One request runs at a time.
- Paths are limited to 255 characters, MMD's own buffer size.
- Names must exist in Shift-JIS.
