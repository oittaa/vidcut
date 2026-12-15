# Plan: one JSON edge, typed data inside

Read from the code of master at `f1b7c3775` on 2026-12-15. Nothing here is measured.

## Goal

- JSON comes in and goes out in one place: the edge to the command line, scripts and MCP.
- The project file keeps proper types, so that other databases than SQLite can be used too.
- Inside the app, data passes as types, ids are numbers, and references replace copies.

## Rules

1. The PRs come in the order below and are merged in that order.
2. Only what is written here goes into a PR.
3. A box gets its tick in the PR that does the step.
4. If a step does not work as written, the work stops and the owner decides. The decision goes into [Changes to this plan](#changes-to-this-plan).
5. No new tests unless the owner asks for them.
6. A PR is merged when GitHub is green on Linux, Windows and macOS and both review bots agree.

## Where JSON crosses inside the app today

| Path | What happens | How often |
|---|---|---|
| Window to engine | The window sends each command as a name and JSON (`send` in `workspace.rs`). The engine checks the JSON and reads it into a typed request. | Each action, and each frame of a drag |
| Inside the engine | The engine turns the typed request back into JSON for jobs and the request log. `Request::method` turns the whole request into JSON to read its name. | Each request |
| Step labels | The label of a step is made from the JSON of its request. | Each edit |
| Results | Each result is JSON (`Response.result`). The engine reads the playhead, the placed clips, the bin, copied clips and warnings back out of it. The window reads answers by key. | Each edit, copy and paste |
| Undo | A step's change is a JSON patch. Saving builds it from the JSON of both projects. Undo and redo of a step read from the file apply it through JSON. | Each save, and each undo and redo of a step from the file |
| Layers | When a track has layers, each request becomes JSON to find the clip ids in it (`swap_in` in `layers.rs`). | Each edit and preview |
| Preferences | The dialog keeps the preferences as JSON and reads them by key. | Each frame while it is open |

## Copies that grow

| What is copied | How often | Grows with |
|---|---|---|
| The whole step list, because the window holds a second handle to it (`Arc::make_mut` in `Editor::go`) | Each edit, undo and redo | Steps |
| The whole request of each step, as JSON, kept only for Copy as Command | Each edit | Steps |
| Each selected id: the selection keeps every id twice and rebuilds its order | Each change of the project | Selected clips |
| A whole clip in `Project::key_holder`, which the keyframe editor calls | Each frame | Clips in the keyframe editor |
| Text keys like `clip:c12` for sheets | Each frame of the timeline | Nothing; a small cost each time |

## Overview

| PR | What changes | Status |
|---|---|---|
| 1 | Clip ids become numbers | in review |
| 2 | Each edit adds to the step list without copying it | open |
| 3 | The engine keeps typed requests | open |
| 4 | The window sends typed requests | open |
| 5 | Results the app reads itself become typed | open |
| 6 | The undo history is typed in memory | open |
| 7 | Copies per edit and per frame go | open |
| 8 | The other ids become numbers | open |
| 9 | The last JSON inside the app goes | open |
| 10 | The other results become typed, one command area at a time | open |
| 11 | The project file keeps proper types | open |

## PR 1: Clip ids become numbers

Steps:

- [x] A clip id is a number type, `ClipId`. Inside the app, its text `c12` is made only for messages and labels.
- [x] A command names a clip by `ClipRef`: an id, or a track and a time. It is read once when the command arrives.
- [x] Keyframe commands name a clip or a subtitle cue by `HolderRef`.
- [x] Every part of the app takes and returns `ClipId`.
- [x] The selection keeps clip ids as numbers.
- [x] The clips table of the project file keeps the clip id in a number column. The JSON text in the rows still holds `c12` until PR 11.

Done when:

- [x] The PR lists each place where a clip id becomes text or is read from text. Each one is an edge, or a later PR of this plan removes it.
- [x] Commands, answers and the project file use the same clip ids as before.

## PR 2: Each edit adds to the step list without copying it

Steps:

- [ ] The step list is kept in shared pages, as the clip table is. A new step goes into the last page, and the other pages are shared.

Done when:

- [ ] `Editor::go` copies no other step.

## PR 3: The engine keeps typed requests

Steps:

- [ ] `Request::method` gives the name with a `match`, without JSON.
- [ ] Jobs, `JobInfo` and the request log keep the typed request. JSON is made only to show it.
- [ ] Step labels are made from the typed request.
- [ ] Each step shares its typed request. Copy as Command makes JSON from it.
- [ ] Layers find the clip ids of a request by type.

Done when:

- [ ] The engine and the editor turn a request into JSON only for the command line, scripts and MCP.

## PR 4: The window sends typed requests

Steps:

- [ ] Drag previews hold typed requests.
- [ ] `send` takes a typed request, and each call in the window builds one.
- [ ] Only the command line, scripts and MCP send JSON to the engine.
- [ ] If the PR is too big to review, it is split by window folder: timeline, inspector, color, sound, pool, the rest. The split is written here before the work starts.

Done when:

- [ ] No window code builds a command as JSON.

## PR 5: Results the app reads itself become typed

Steps:

- [ ] The design of a typed result is shown to the owner before the work starts.
- [ ] The results that the engine and the window read become types. They are the playhead, placed clips, the bin, copied items, warnings, LUTs, presets and queues.
- [ ] The clipboard keeps copied items typed and shared. Paste uses them without JSON.

Done when:

- [ ] The engine and the window read no result by key.

## PR 6: The undo history is typed in memory

Steps:

- [ ] A step's change is kept as typed parts: clips, tracks, timelines and the rest.
- [ ] The history file is read once when it is loaded.
- [ ] Undo, redo and going back to a step apply typed changes.

Done when:

- [ ] No undo, redo or save goes through a JSON patch.

## PR 7: Copies per edit and per frame go

Steps:

- [ ] The selection keeps each id once, and rebuilds only when an id has left the project.
- [ ] `Project::key_holder` lends the clip. Only a cue makes a stand-in clip.
- [ ] The engine hands the window the editor's project without a copy when no mask changes.
- [ ] Saving a clip leaves out its start without copying the clip.
- [ ] Sheet keys are a type, not text.

Done when:

- [ ] None of these five copies is left.

## PR 8: The other ids become numbers

Steps:

- [ ] Media, timeline, compound, marker, transition, cue, still, album, color group and track ids get number types, as `ClipId`.
- [ ] `Clip.compound` holds a compound or a timeline id as a type.
- [ ] The changes of an edit list typed ids.

Done when:

- [ ] No id is turned into text or read from text inside the app.

## PR 9: The last JSON inside the app goes

Steps:

- [ ] The grade ripple compares node settings by type, not by JSON paths.
- [ ] The name of a normalize mode comes from a `match`.
- [ ] The preferences dialog keeps the typed preferences.
- [ ] The look of a graded thumbnail is hashed from the clip itself, not from its JSON.

Done when:

- [ ] Only the edge and the owner decisions below still use JSON.

## PR 10: The other results become typed

Steps:

- [ ] The results of each command area become types, one area per PR: color, edit, window, picture, project, timeline, media, sound, export, subtitles.
- [ ] JSON of a result is made only at the edge.

Done when:

- [ ] `Response.result` is no longer JSON inside the app.

## PR 11: The project file keeps proper types

Steps:

- [ ] The design of the tables is shown to the owner before the work starts.
- [ ] Each table keeps its data in typed columns: numbers as numbers, ids as numbers, no JSON text.
- [ ] The undo history is kept in typed columns too.

Done when:

- [ ] No table of the project file holds JSON text.

## Owner decisions

- **Checks in debug builds.** Some debug checks turn the whole project into JSON on each edit. They cost nothing in the release build, but they slow the debug build. Keep them, put them behind a switch, or remove them.

## Changes to this plan

- 2026-12-15: the owner ruled that the project file keeps proper types and no numbers as text. The open decision about the file became PR 11.
