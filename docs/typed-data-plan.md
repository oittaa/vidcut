# Plan: one JSON edge, typed data inside

Read from the code of master at `c2856f2da` on 2026-12-15. Nothing here is measured.

## Goal

- JSON comes in and goes out in one place: the edge to the command line, scripts and MCP.
- The project file keeps proper types, so that other databases than SQLite can be used too.
- Inside the app, data passes as types, ids are numbers, and references replace copies.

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
| Project file | Each row of each table keeps its data as JSON text, with ids as text. | Each save and each open |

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
| 1 | This plan | in review |
| 2 | Clip ids become numbers | open |
| 3 | Each edit adds to the step list without copying it | open |
| 4 | The engine keeps typed requests | open |
| 5 | The window sends typed requests | open |
| 6 | Results the app reads itself become typed | open |
| 7 | The undo history is typed in memory | open |
| 8 | Copies per edit and per frame go | open |
| 9 | The other ids become numbers | open |
| 10 | The last JSON inside the app goes | open |
| 11 | The other results become typed | open |
| 12 | The project file keeps proper types | open |

## PR 2: Clip ids become numbers

Steps:

- [ ] A clip id is a number type. Inside the app, its text `c12` is made only for messages and labels.
- [ ] A command names a clip by its id, or by a track and a time. The command is read once, when it arrives.
- [ ] A misspelled id like `c01` is refused with "no clip c01", as today.
- [ ] Keyframe commands name a clip or a subtitle cue. The keyframe code borrows a view of the clip or the cue, with no stand-in clip and no copy.
- [ ] Something that has no clip holds an empty value, never a made-up id. The generator preview gets a real new id in its copy of the project. The mask fingerprint leaves the id out.
- [ ] The selection keeps clip ids as numbers.
- [ ] The clips table keeps the id in a number column, and the id leaves the row's JSON. The other clip ids in the file's JSON stay text until PR 12.
- [ ] OTIO files keep the text `c12`.
- [ ] Clip ids sort as numbers.

Done when:

- [ ] The PR lists each place where a clip id becomes text or is read from text.
- [ ] Each of them is a message, a label, an OTIO file, or text for the command line, scripts and MCP. A later PR of this plan removes the rest.
- [ ] Commands and answers use the same clip ids as before.

## PR 3: Each edit adds to the step list without copying it

Steps:

- [ ] The step list is kept in shared pages, as the clip table is. A new step goes into the last page, and the other pages are shared.

Done when:

- [ ] `Editor::go` copies no other step.

## PR 4: The engine keeps typed requests

Steps:

- [ ] `Request::method` gives the name with a `match`, without JSON.
- [ ] Jobs, `JobInfo` and the request log keep the typed request. JSON is made only to show it.
- [ ] Step labels are made from the typed request.
- [ ] Each step shares its typed request. Copy as Command makes JSON from it.
- [ ] Layers find the clip ids of a request by type.

Done when:

- [ ] The engine and the editor turn a request into JSON only for the command line, scripts and MCP.

## PR 5: The window sends typed requests

Steps:

- [ ] Drag previews hold typed requests.
- [ ] `send` takes a typed request, and each call in the window builds one.
- [ ] Only the command line, scripts and MCP send JSON to the engine.

Done when:

- [ ] No window code builds a command as JSON.

## PR 6: Results the app reads itself become typed

Steps:

- [ ] The design of a typed result is shown to the owner before the work starts.
- [ ] The results that the engine and the window read become types. They are the playhead, placed clips, the bin, copied items, warnings, LUTs, presets and queues.
- [ ] The clipboard keeps copied items typed and shared. Paste uses them without JSON.

Done when:

- [ ] The engine and the window read no result by key.

## PR 7: The undo history is typed in memory

Steps:

- [ ] A step's change is kept as typed parts: clips, tracks, timelines and the rest.
- [ ] The history file is read once when it is loaded.
- [ ] Undo, redo and going back to a step apply typed changes.

Done when:

- [ ] No undo, redo or save goes through a JSON patch.

## PR 8: Copies per edit and per frame go

Steps:

- [ ] The selection keeps each id once, and rebuilds only when an id has left the project.
- [ ] The engine hands the window the editor's project without a copy when no mask changes.
- [ ] Saving a clip leaves out its start without copying the clip.
- [ ] Sheet keys are a type, not text.

Done when:

- [ ] None of these four copies is left.

## PR 9: The other ids become numbers

Steps:

- [ ] Media, timeline, compound, marker, transition, cue, still, album, color group and track ids get number types, as clip ids do.
- [ ] `Clip.compound` holds a compound or a timeline id as a type.
- [ ] The changes of an edit list typed ids.

Done when:

- [ ] No id is turned into text or read from text inside the app.

## PR 10: The last JSON inside the app goes

Steps:

- [ ] The grade ripple compares node settings by type, not by JSON paths.
- [ ] The name of a normalize mode comes from a `match`.
- [ ] The preferences dialog keeps the typed preferences.
- [ ] The look of a graded thumbnail is hashed from the clip itself, not from its JSON.
- [ ] The mask fingerprint is hashed from the clip itself, not from its JSON.

Done when:

- [ ] Only the edge and the owner decisions below still use JSON.

## PR 11: The other results become typed

Steps:

- [ ] The results of each command area become types: color, edit, window, picture, project, timeline, media, sound, export, subtitles.
- [ ] JSON of a result is made only at the edge.

Done when:

- [ ] `Response.result` is no longer JSON inside the app.

## PR 12: The project file keeps proper types

Steps:

- [ ] The design of the tables is shown to the owner before the work starts.
- [ ] Each table keeps its data in typed columns: numbers as numbers, ids as numbers, no JSON text.
- [ ] The undo history is kept in typed columns too.

Done when:

- [ ] No table of the project file holds JSON text.

## Owner decisions

- **The shared id check (PR 2).** Today no two things in a project may share an id text: clips, clip markers, timeline markers, transitions, cues, media items and groups. It keeps commands and answers that mix kinds clear. It becomes unnecessary when every kind of id has its own type (PR 9).
- **Checks in debug builds.** Some debug checks turn the whole project into JSON on each edit. They cost nothing in the release build, but they slow the debug build. Keep them, put them behind a switch, or remove them.

## Changes to this plan

- 2026-12-15: the owner set the goal: JSON goes only to the command line, scripts and MCP, and the project file keeps proper types.
- 2026-12-15: the owner chose the clip id steps of PR 2.
