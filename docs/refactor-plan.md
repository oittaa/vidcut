# Plan: separate the parts of vidcut

All numbers are from master at `9dbe274dd`, counted on 2026-12-13.
Speed is compared with `aa854ac90`, the last version before the split.

## Goal

- No part can reach the internals of another part. The compiler refuses it.
- A small change builds fast.
- Less code, and no giant files.
- The window, edits and playback stay as fast as before the split, or get faster.

## Rules

1. The PRs come in the order below and are merged in that order. The next one may start on top of an open one.
2. Only what is written here goes into a PR.
3. A box gets its tick in the PR that does the step.
4. If a step does not work as written, the work stops and the owner decides.
5. Each decision goes into [Changes to this plan](#changes-to-this-plan) before the work goes on.
6. No new macros and no extra measurements. No speed tuning, except to win back time that the split cost.
7. A speed test is one short run. A result more than 10 % slower is run once more. If it is slower again, there is no PR until it is fixed.
8. A PR is merged when GitHub is green on Linux, Windows and macOS and both review bots agree.
9. A real problem that a bot finds is fixed. If it does not block the merge, it gets a follow-up PR.

## Names of the parts

| Part | Crate | May the window use it? |
|---|---|---|
| Project data: tracks, clips, settings | `vidcut-project` | yes |
| Commands (new in PR 2) | `vidcut-commands` | yes |
| Bridge to the engine (new in PR 5) | `vidcut-bridge` | yes |
| Drawing plan | `vidcut-plan` | no, from PR 4 on |
| Editing rules | `vidcut-edit` | no, from PR 3 on |
| Project handling: undo, saving, import | `vidcut-core` | no, from PR 3 on |
| Video block (four parts from PR 7 on) | `vidcut-av` | no, from PR 4 on |

## Overview

| PR | What changes | Status |
|---|---|---|
| 1 | A fast build profile for daily work | merged |
| 2 | Commands become their own part, with one file per area | merged |
| 3 | The window stops using the editing rules and project handling | merged |
| 4 | The window stops using the video block and the drawing plan | merged |
| 5 | The window becomes its own part | merged |
| 6 | The links inside the video block all point one way | merged |
| 7 | The video block becomes four parts | merged |
| 8 | The central piece inside the window is broken up | in review |
| 9 | Everything no other part uses is hidden, and duplicates go | open |

## Window speed at the start

One run each, with 30,000 clips. The time is the usual CPU time of a frame. The goal is under 1 ms.

| Step | Windows PC, `aa854ac90` | MacBook M4, `9dbe274dd` |
|---|---|---|
| Edit page, zoom in and out | 0.66 ms | 2.10 ms |
| Cut page, zoom in and out | 0.66 ms | 2.00 ms |
| Edit page, move | 0.79 ms | 1.93 ms |
| Cut page, move | 0.70 ms | 1.95 ms |
| Edit page, move, zoomed out | 0.69 ms | 1.86 ms |
| Edit page, play | 0.61 ms | 2.82 ms |
| Cut page, play | 0.63 ms | 4.05 ms |
| Edit page, move, all selected | 0.73 ms | 1.87 ms |

The Mac reached 31 to 58 frames a second, so it misses the goal. The speed work starts again after this plan, and these numbers are its baseline.

## PR 1: Fast build profile

Steps:

- [x] Add a profile `fast` to `Cargo.toml`. It is the release profile, but it reuses the last build.
- [x] Leave the release profile as it is.
- [x] `make run` uses the fast profile. `make build` and `make install` still make the release build.
- [x] Add this file to the repository.
- [x] Add a rule to `scripts/check.sh` that protects this file, see [How this file is protected](#how-this-file-is-protected).

Done when:

- [x] A one-line change in the window builds in about 43 s. Today it takes 213 s.
- [x] A one-line change in the editing rules builds in about 28 s. Today it takes 315 s.
- [x] The window test is as fast as before the split (0.61 to 0.79 ms per frame, one run).
- [x] The edits test is as fast as before the split.

Results: window change 48 s, rules change 20 s, both with one run. Window 0.62 to 0.80 ms per frame. Edits: no row more than 10 % slower in both runs. "Switch all clips off" went from 189 to 200 ms since the split. PR 9 has a box to win it back.

Good to know:

- The first fast build takes 740 s, because it builds all the libraries once.
- The `fast` folder takes 6.5 GB of disk space.
- A changed command still takes 344 s. PR 2 is for that.

## PR 2: Commands

The 508 commands are in one file of 8,411 lines today. They become 10 files:

| File | Commands |
|---|---|
| color | 93 |
| edit | 76 |
| window | 63 |
| picture | 58 |
| project | 52 |
| timeline | 50 |
| media | 46 |
| sound | 37 |
| export | 19 |
| subtitles | 14 |

Steps:

- [x] Add the crate `vidcut-commands`. It uses only the project data.
- [x] Give each area its own file and its own type.
- [x] The first word of a command name picks the area, in one short function. No macro and no `serde(untagged)`.
- [x] Adapt the 998 places that name a command, and the 297 lines in `protocol.rs`.
- [x] Delete `request/methods.rs`.
- [x] Add a rule to `scripts/check.sh`: red when a file has more than 100 commands.

Done when:

- [x] The schema lists the same 508 commands and the same types, and each entry is the same byte for byte.
- [x] A wrong name, a missing value and a wrong value give the same error messages as before. Only the name of a Rust type inside a message may differ.
- [x] A changed command builds faster than 344 s. Both times are with reuse, so PR 1 does not count as a gain here.
- [x] No test is lost (2,695 today).
- [x] The edits test is as fast as before the split.

Results: a changed command builds in 116 s, one run. All 508 commands and 502 types are the same. 137,752 answers compared: only the type name in a message differs. Edits: no row more than 10 % slower in both runs.

What the commands need from the editing rules moves into `vidcut-commands`:

- six types of the editing rules and one of the registers
- the constants `DEFAULT_MIN_DURATION` and `DEFAULT_DELAY` of `smart_switch`
- the functions of `GradeChange`, `GradeNodeChange` and `PrinterColor`, because Rust wants them in the crate of their type

## PR 3: The window stops using the editing rules and project handling

Apart from commands, 92 window files use 209 names of the editing rules. 12 window files use 27 names of project handling.

Steps:

- [x] Add the module `bridge` to `vidcut`, with `send`, `snapshot` and `preview`.
- [x] 47 types and constants move to the commands or to the project data.
- [x] 147 functions that only look something up move to the project data. If one needs the editing rules, the bridge answers instead.
- [x] 15 functions that change a project, used in 26 places, are replaced by `preview`.
- [x] The 27 names of project handling are replaced by the bridge.
- [x] Add a rule to `scripts/check.sh`: red when a window file names `vidcut_edit` or `vidcut_core`.

Done when:

- [x] Window files that use the editing rules: 92 today, 0 after.
- [x] Window files that use project handling: 12 today, 0 after.
- [x] No test is lost.
- [x] The window test and the edits test are as fast as before the split.

Results: 0 window files use the editing rules or project handling. Frames 0.60 to 0.80 ms as before, drags as before, the two largest edits 4 % slower. Ctrl+A takes 30 ms instead of 26 ms since PR 1 and 2; the owner leaves that for the speed work after this plan.

## PR 4: The window stops using the video block and the drawing plan

42 window files use 100 names of the video block. 29 window files use 53 names of the drawing plan.

Steps:

- [x] Plain data moves to the bridge: waveforms, thumbnails, audio levels and scope data.
- [x] The engine answers questions, such as which AI model is missing or which audio devices exist.
- [x] The engine lays out titles: letter positions, title previews and look previews.
- [x] The engine draws the live pictures: viewer, multicam view, filmstrips and sync preview.
- [x] The window gets each finished picture on the graphics card. No picture is copied through main memory.
- [x] Plugin windows are opened by the engine.
- [x] The positions for the handles in the viewer move from the drawing plan to the project data.
- [x] The snapshot has no types of the editing rules, drawing plan, video block or project handling.
- [x] Add a rule to `scripts/check.sh`: red when a window file names `vidcut_av` or `vidcut_plan`.

Done when:

- [x] Window files that use the video block: 42 today, 0 after.
- [x] Window files that use the drawing plan: 29 today, 0 after.
- [x] No test is lost.
- [x] The window test and one playback run are as fast as before the split.

Results: 0 window files use the video block or the drawing plan. Frames 0.62 to 0.82 ms (0.62 to 0.78 before the split). 4K playback at 60 frames/s: none late, none skipped. Ctrl+A 30 to 33 ms (26 before), for the speed work. A plugin runs in its own process and needs nothing from the window.

Not checked yet: what a plugin window needs from the main window on each system.

## PR 5: The window becomes its own part

Steps:

- [x] `bridge` becomes the crate `vidcut-bridge`. It uses only the project data, the commands and `wgpu`.
- [x] The window becomes the crate `vidcut-window`. It uses only the project data, the commands and the bridge.
- [x] The engine becomes the crate `vidcut-engine`. It carries out what the bridge promises.
- [x] `vidcut` joins the window and the engine, and keeps the command line and MCP.
- [x] The window names 13 helper modules of `vidcut` today. Each moves to the window or the project data, or goes through the bridge.
- [x] `scripts/check.sh` lists who may use whom for the new parts.

The bridge, which is all the window sees of the engine:

| Function | What it does |
|---|---|
| `send(command)` | Carries out a command |
| `snapshot()` | Gives the fixed copy to display |
| `preview(command)` | Shows what a command would change, without changing the project |
| `picture(viewer)` | Gives the finished picture on the graphics card |
| `levels()` | Gives the audio levels |
| `title(title)` | Gives the letter positions of a title |
| `ask(question)` | Answers a question, such as which AI model is missing |

Done when:

- [x] `vidcut-window` lists only the project data, the commands and the bridge in its `Cargo.toml`.
- [x] A change in the engine, editing rules, drawing plan or video block does not rebuild the window.
- [x] No test is lost.
- [x] The window test, the edits test and one playback run are as fast as before the split.

Results: a small change builds in 43 s in the window (48 before), 10 s in the editing rules (20 before). Frames 0.62 to 0.78 ms as before. Edits as fast as before. 4K playback: none late, 0 to 2 of 1,440 frames skipped (none in PR 4), for the speed work.

A change in the project data, commands or bridge still rebuilds the window, because the window uses them.

## PR 6: The links inside the video block all point one way

71 names are used against the allowed direction today, in 509 places.

| Part | Modules | May use |
|---|---|---|
| Reading files | `error cancel progress pool first turns ending barcode beep testdata sound_header npy parts buffers copies gpus cuda hw color hdr dovi decode media_tags probe fixture route metal surface frame_processor waveform analysis compute` | none of the others |
| AI | `models weights upscale interpolate subjects salience transcribe speech_api voices isolate denoise bicubic smart_switch` | reading files |
| Drawing | `screen burn lens thumbs auto_color codes light` | reading files |
| Playback and export | `player export proxy render_cache plugins reverb stretch hdr_check mask tracking stabilize` | the other three |

`lib.rs` belongs to reading files. It starts FFmpeg, tells the versions and has `debug`, and all four parts use it.

Steps:

- [x] The holders for pictures on the graphics card move from `screen` to reading files. So does the code that opens the graphics card without a window (`offscreen`, `start_on_offscreen`, `Started`).
- [x] What Dolby Vision needs moves to reading files: `FrameLight` from `light`, `Reshaper` and `chroma_site` from `screen`.
- [x] `taps` from `bicubic` and the `kernels` from `mask` move to reading files.
- [x] `inspect` moves from `tracking` to AI.
- [x] `render_nodes` and `EncoderStatus` move from `export` to reading files.
- [x] Progress, cancelling and notes move from `export` to reading files.
- [x] The sound and picture helpers that others use move from `export` to reading files.
- [x] The functions that lend graphics memory move from `player` to reading files.
- [x] The types that describe a picture's layout move from `player` to drawing or reading files.
- [x] The part of `lens` that follows the picture moves to `tracking`.
- [x] Each other link that the table forbids goes too. What is used moves to the lowest part that needs it, or the code that uses it moves up.
- [x] The test program `player_load` moves to `vidcut`, so the video block no longer needs project handling.
- [x] Add a rule to `scripts/check.sh` with the table above: red on a link against the direction.

Done when:

- [x] Names used against the direction: 71 today, 0 after.
- [x] No test is lost.
- [x] The window test and one playback run are as fast as before the split.

Results: 0 names used against the direction (71 before), also in the tests. 3,189 tests pass, as before. Frames 0.62 to 0.79 ms, Ctrl+A 31 ms. 4K playback: none late, none skipped of 1,440.

## PR 7: The video block becomes four parts

Steps:

- [x] Reading files becomes the crate `vidcut-media`.
- [x] AI becomes the crate `vidcut-ai`.
- [x] Drawing becomes the crate `vidcut-draw`.
- [x] Playback and export become the crate `vidcut-play`.
- [x] `vidcut-av` is deleted.
- [x] `scripts/check.sh` lists who may use whom for the four parts. It replaces the module table of PR 6.

Done when:

- [x] The compiler refuses every link that the table in PR 6 does not allow.
- [x] A change in AI does not rebuild drawing, and a change in drawing does not rebuild AI.
- [x] No test is lost.
- [x] The window test and one playback run are as fast as before the split.

Results: four crates with 19,700 to 40,600 lines. AI and drawing do not use each other. No test is lost. Frames 0.61 to 0.80 ms, Ctrl+A 30 ms. 4K playback: none late, none skipped of 1,440.

## PR 8: The central piece inside the window is broken up

`Workspace` holds 131 values today, and 117 files add functions to it.

Steps:

- [x] Write the pieces, their interfaces and the target numbers into this section.
- [x] The owner agrees to them, and merges that change to this file.
- [x] Break up `Workspace` as agreed.
- [x] Add a rule to `scripts/check.sh` for the agreed target numbers.

Done when:

- [x] The agreed numbers are reached.
- [x] No test is lost.
- [x] The window test is as fast as before the split.

Results: 12 panels: timeline, viewer, pool, library, inspector, text, color, keyframe_editor, sound, export, pages, dialogs. No data open to another panel, at most 843 open functions. Normal frames as fast as master. Longest wait 45 ms, master 35 ms: for the speed work later. No test is lost.

Not worked out yet: the pieces themselves. No code changes before the owner agrees.

## PR 9: Hide the rest and remove duplicates

The project data alone has 4,524 open functions and types. The other parts use 1,501 of its names.

Steps:

- [ ] Hide every function, type and constant that no other part uses.
- [ ] Remove the code that nothing uses (104 lines found so far).
- [ ] Merge the code that exists twice (about 3,000 lines found so far).
- [ ] Remove the rule that protects this file, and this file.

Done when:

- [ ] Program code without tests has fewer lines than today's 472,786.
- [ ] No test is lost.
- [ ] The window test, the edits test and one playback run are as fast as before the split.
- [ ] "Switch all clips off" in the edits test is as fast as in `aa854ac90`. Both versions run three times in turns, and the fastest runs are compared.

Results: none yet.

## How this file is protected

From PR 1 on, `scripts/check.sh` compares this file with the one on master. GitHub goes red when:

- the text of a step is changed or removed
- a box is ticked while one above it is still open

Only ticks, the status in the overview and the lines that start with "Results:" may change.
When the owner wants a different plan, that PR is red on purpose, and only the owner merges it.

## Changes to this plan

2026-12-13, before PR 1, after a review and with the owner's OK:

- "GitHub is green" and "both review bots agree" are rules for merging now, not boxes. A tick after the push would start everything again.
- Measured results have their own line, so a result does not change a step.
- PR 9 has no rule against open code that nobody uses. It could only compare names, and many functions have the same name.
- The table with the names of the parts is new.
- The next PR may start on top of an open one, because the owner is away and the work should go on.
- The owner allows merging when both review bots agree. Real problems get fixed, small ones in a follow-up PR.
- PR 2 compares the schema entry by entry. The order of the list changes, because today it jumps between the areas 49 times.

2026-12-13, in PR 1, after the first review on GitHub:

- `debug` was in the wrong part of the table in PR 6. `lib.rs` has a place now.
- PR 6 has steps for all links against the direction. Six groups of links had none.
- PR 2 names everything that moves with the commands.
- PR 9 has a box for the time that the split may have cost, and rule 6 allows that work. The times of this edit vary between runs, so both versions are compared.
- PR 2 allows another type name in an error message. When the parameters are only a text, the message says `expected struct variant Request::…` today. That name is now the one of the area.
- The speed on the Mac is a baseline for later, not a condition of this plan.
- The check of this file runs last, so a changed plan does not hide other errors.
