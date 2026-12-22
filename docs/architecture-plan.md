# Architecture plan

This plan is from 2026-12-15, for master at `c2856f2da`. It contains no measured values.

The goal, parts, flows and rules are in [architecture.md](architecture.md).

Work on speed comes after this plan. A PR is permitted to make vidcut slower.

## Rules for each PR

- The table of parts shows the result at the end of the plan. Some parts use parts that are not permitted for them, until a step stops this. Until that step is done, `check.sh` gives no error for this. It shows this in a list, with the number of the step.
- Do the steps in their sequence. A step can be more than one PR, and vidcut operates correctly after each PR.
- Before a step starts, compare its section with the code at that time. Where the section is incorrect, correct the plan first.
- The plan tells in easy words the result that a step must give. Put file names, line counts and lists of PRs in the PR, not in the plan.
- Set a step to done only when all its boxes have a tick. Move work that is not done to a subsequent step, as a box in that step.
- Move code in one commit or PR, and change its operation in a different commit or PR.
- The same commands give the same JSON answers before and after a PR. The PR shows each difference in a list.
- A PR that sets a rule for subsequent code adds a check for that rule to `check.sh`. Examples are which part can use which part, and where code can use JSON. Do not add a check that gives an error only for the name of removed code.
- When a PR changes how vidcut operates, a review does not stop it for a difference that a user cannot see or hear. But a review stops it for a defect that can break a project.
- If no program can do a check of a step, the step tells this. The step also tells how the PR author did the check.
- vidcut reads and writes only the newest format of the project file.

## Steps

| Step | The change | Changes the project file | Status |
|---|---|---|---|
| 1 | This plan | no | done |
| 2 | One log | no | done |
| | **The data model** | | |
| 3 | Clip ids are numbers | yes | done |
| 4 | One type of timeline, and one source for each clip | yes | done |
| 5 | The other ids are numbers | yes | done |
| 6 | A track keeps one id permanently | yes | done |
| 7 | One location for the start of a clip | no | done |
| 7b | The frame rate can always change | no | done |
| 7c | One calculation for frames | yes | done |
| 8 | Settings, helpers and system move out of the data model | no | done |
| | **Commands and edits** | | |
| 9 | The engine reads and keeps commands without JSON | yes | done |
| 10 | The window sends commands without JSON | yes | done |
| 11 | One interop edge | no | done |
| 12 | Typed transitions, and closed data from other editors | yes | done |
| 13 | Each command has one location and a typed answer | yes | done |
| 14 | An edit is only a calculation | no | done |
| | **Storage** | | |
| 15 | One interface for the project file | no | done |
| 16 | Undo without JSON | yes | done |
| 17 | The project file without JSON | yes | done |
| 18 | The files of the app in one location | no | done |
| 19 | Cached files, proxies and AI models in one location | no | done |
| | **The engine** | | |
| 20 | Each item of the app's state has an owner | no | done |
| 21 | One method to run a command | no | done |
| 22 | One method to run slow work | no | done |
| 23 | Parts get their settings and do not read them | no | done |
| | **Picture and sound** | | |
| 24 | One renderer, and a dedicated part for audio plugins | no | done |
| 25 | Player, export and analysis are different parts | no | done |
| | **The window and the edges** | | |
| 26 | No panel uses a different panel | no | done |
| 27 | The removal of the last JSON in the app | no | done |
| 28 | One JSON edge, and checks that keep the architecture | yes | done |
| 29 | Cleanup | no | open |

Merge steps 16 and 17 one immediately after the other, because the two steps set how the project file stores its values.

## Step 2: One log

Before this step, vidcut prints warnings to the terminal and does not keep them when there is no terminal. Debug messages are all on or all off. FFmpeg has a dedicated setting. The command log is only in memory.

| Level | Its function |
|---|---|
| Error | A task that a user or a command gave to vidcut had a failure |
| Warning | An error occurred, and vidcut continued with a different method. An example is the CPU when the graphics card had a failure |
| Info | Commands, jobs, and projects that vidcut opened or saved |
| Debug | Data that helps to find a defect, for example which decoder a file uses |
| Trace | Data about each frame |

- [x] The log is a dedicated crate. It uses the `tracing` library.
- [x] Each line has the time, the level, the part that wrote it and the text.
- [x] There is only one log. `gui.log` shows the command lines from it. The window has no list of commands.
- [x] Each vidcut process writes a dedicated log file in vidcut's folder. The files have a size limit with a name. When they are too large, vidcut deletes them in the sequence in which it made them.
- [x] By default, the log writes the levels Info, Warning and Error. One setting, `VIDCUT_LOG`, changes the level for all parts or for one part. This step removes `VIDCUT_DEBUG` and `VIDCUT_AV_LOG`.
- [x] Messages of FFmpeg and the AI libraries go to the same log.
- [x] The terminal continues to show warnings and errors when there is a terminal. The log does not go to standard output, because scripts and MCP read standard output.
- [x] vidcut writes a crash to the log.
- [x] The log records each command and each job with its name, its result and the time from its start to its end.
- [x] vidcut measures these times with the most accurate steady clock of the system and keeps them in nanoseconds. It rounds only the values that it shows.
- [x] The log does not contain the keys of speech services.
- [x] A message that the user must see stays a notice in the window. The log also records an error notice.
- [x] Reset vidcut removes the log files.

Checks:

- `check.sh` gives an error if code that is not in the command line, the log, tests or examples uses `println!`, `eprintln!` or `dbg!`.

## Step 3: Clip ids are numbers

- [x] A clip id is a number in the app.
- [x] vidcut makes the text `c12` only for messages, labels, OTIO files, the command line, scripts and MCP.
- [x] vidcut reads a command that comes as text one time. After that, the app uses the number.
- [x] vidcut rejects an incorrect id, for example `c01`, with "no clip c01" and the same error code as before this step.
- [x] In JSON, vidcut writes a clip id as `c12`. In binary formats, it writes the id as a number only. One type writes the two formats.
- [x] When vidcut reads an id, it accepts the two formats in all locations. The cause is that serde cannot always know, in a nested type, which format it reads.
- [x] Keyframes on a subtitle cue operate without a placeholder clip as a replacement for the cue, and without a copy of the clip.
- [x] Where there is no clip, the app keeps "no clip", and not a placeholder id.
- [x] The preview of generated media gives its clip a usual clip id.
- [x] The mask cache identifies each clip without a clip id.
- [x] The project file stores the clip id one time, as a number.
- [x] vidcut sorts clips by id as numbers: `c2` is before `c10`.
- [x] Two clips do not have the same id. vidcut does not compare clip ids with ids of other types.

Checks:

- `check.sh` gives an error if the id column of the clips table is not `INTEGER`.
- `check.sh` gives an error if the id of `Clip` is a `String`.

## Step 4: One type of timeline, and one source for each clip

Before this step, timelines and compound clips are two types. vidcut moves the tracks of the open timeline out of its position and into the project. It also keeps a timeline that plays in a different timeline as a copy that has the structure of a compound clip.

Five fields tell which source a clip plays, and thus a clip can have two sources at the same time.

This step is a minimum of three PRs. First, the open timeline stays in its position. Then the types become one type. Then each clip gets one source.

- [x] The open timeline stays in its position. The project only identifies the open timeline.
- [x] Code that reads or changes tracks gets the timeline of those tracks.
- [x] Timelines, compound clips and multicam clips use one type for the data that they all have: tracks, marks, markers, frame rate and start timecode.
- [x] Data that only one of them has stays in the type of that item. Examples are the buses of a timeline and the angles of a multicam clip.
- [x] A clip that plays a timeline points to that timeline. This step removes the copy.
- [x] The source that a clip plays is one value: media, a timeline, a title, a generator or an adjustment. Compound clips and multicam clips are timelines for this value, and the angle stays with the timeline.
- [x] When a user opens a timeline, that is an undo step. This step does not change that.

Checks:

- `check.sh` gives an error if `Project` has a field `tracks` or `nested`.
- `check.sh` gives an error if `Project` gives tracks, marks, markers or subtitles without a `SheetId`.
- `check.sh` gives an error if `Timeline` or `Compound` has a field `tracks`, `marks`, `markers`, `fps`, `drop_frame` or `start_tc`.
- `check.sh` gives an error if `Clip` has a field `media`, `compound`, `title`, `generator` or `adjustment`.

## Step 5: The other ids are numbers

- [x] The ids of media, timelines, markers, transitions, subtitle cues, sync groups, stills, albums, color groups and render jobs are numbers in the app.
- [x] Timelines, compound clips and multicam clips use one type of id, and two of them do not have the same number.
- [x] Each other type of id has a dedicated type in the code. Thus code cannot use an id of one type as an id of a different type.
- [x] The project check compares ids only when they are of the same type.
- [x] The list of the changes of an edit uses the numbers.

Checks:

- `check.sh` gives an error if one of the types in the list above has a `String` id.

## Step 6: A track keeps one id permanently

Before this step, the id of a track is its position: `V2` becomes `V3` when a user adds a track below it. Special code then corrects ducking, dynamics and the monitor (when the monitor plays an audio track).

- [x] A track has a number that does not change.
- [x] vidcut calculates `V1` and `A1` from the sequence of the tracks, for the window, messages, commands and answers.
- [x] Ducking, dynamics and the monitor point to the number. This step removes the code that corrects their names after a track moves.
- [x] A command that gives `V2` refers to the track that is V2 when the command runs. This step does not change that.
- [x] Subtitle tracks operate the same. Before this step, `S1` is also a position.

Checks:

- `check.sh` gives an error if the id of `Track` or `SubtitleTrack` is a `String`.

## Step 7: One location for the start of a clip

Before this step, the start of a clip is in the clip and in the list of its track. The project file stores it one time.

- [x] Only the list of the track has the start.
- [x] When a clip moves, the clip does not change.
- [x] Code that uses the clip and its start gets the clip together with its position.
- [x] In JSON, a clip continues to have its start.

Checks:

- `check.sh` gives an error if `Clip` has a field `start`.

## Step 7b: The frame rate can always change

Before this step, vidcut locks the frame rate and drop-frame of a project while the project has a timeline. It locks those of a timeline that does not use the project's settings while the timeline has clips. This is the same as in Resolve.

Before this step, vidcut can convert clips to a different rate. It does this when a user pastes clips into a timeline at a different rate.

This step changes how vidcut operates, and thus it is a dedicated PR. Its number is 7b to keep the numbers of the other steps.

- [x] The frame rate and drop-frame of a project or a timeline can always change, also while a compound clip is open.
- [x] All items on the timeline keep their time, to the nearest frame of the new rate. This includes transitions, keyframes, markers, In/Out marks, subtitles, track automation, the timeline grade and the offline reference.
- [x] Clips that touch each other continue to touch. Step 7c gives the conditions in which this is not correct. The playhead stays at the same time, also in timelines that are not open.
- [x] The start timecode keeps its label. A timeline that starts at 01:00:00:00 continues to start there.
- [x] A new project rate converts each timeline that uses the project's settings. Timelines that do not use the project's settings, compound clips and multicam clips keep their rate.
- [x] A timeline that plays in a different timeline keeps its position and length there. vidcut also converts the limit to which a user can trim its clip out.
- [x] When a user sets Use Project Settings to on or off, vidcut converts the timeline if the two rates are different.
- [x] vidcut also converts sync groups, the In/Out marks of the source tape and the ranges of jobs in the render queue. It also converts the marks, the markers and the parts that are left out of stills and sound files.
- [x] Drop-frame changes only how vidcut writes the timecode. No clip moves.
- [x] vidcut removes a clip that is too short for one frame at the new rate. The answer and a notice in the window give the number of removed clips.
- [x] A change is one undo step, and undo puts each frame back to its condition before the change.
- [x] When a user adds a file to a project that has a timeline, the rate stays the same. This step does not change that.
- [x] Paste, import, compound clips and this step use the same conversion.
- [x] This step removes the texts in the window that tell when the rate is locked. The spec tells how vidcut operates after this step, and `docs/gotchas.md` tells that Resolve locks the rate.

Checks:

- No program does a check that all items keep their time. The PR tells how its author did the check, from 25 to 30 fps and from 60 to 24 fps.

## Step 7c: One calculation for frames

Before this step, more than one location calculates which frame a clip shows, and each rounds differently. A frame rate change then must repair the items that are not correct after the change. This step changes how vidcut operates.

- [x] One calculation tells which frame and sound a clip plays at each moment. Playback, edits, export and frame rate changes all use it.
- [x] Picture and sound use the same accurate time, and thus linked sound cannot move away from its picture.
- [x] Clips that touch continue to touch after a frame rate change, with no black frames.
- [x] This step removes the repair code from step 7b.
- [x] The spec gives no special conditions for clips that touch.
- [x] A short design comes before the code, and it must be correct for each condition below.

Before this step, step 7b is incorrect in these conditions:

- Full files at a frame rate different from the project can get a black gap of one frame between them. In slow motion, the gap can be two frames.
- A clip that plays a timeline or compound clip to its end can become one frame shorter. This can cause the same gap.
- A file that plays fully backward can stop some frames before the correct frame. At the end of a nested timeline, this can show as a black frame.

These must stay correct:

- Linked picture and sound stay in sync in J and L cuts, also in compound and multicam clips.
- Sound that was recorded independently stays aligned with its picture when the two are linked or start on the same frame.
- vidcut does not remove backward clips, freeze frames and clips with speed ramps.
- In the conditions that are not in the list above, nested timelines at a different frame rate show the correct frames.
- The initial frame of a picture clip stays the frame of its In after a rate change or a decompose.

Checks:

- No program does a check that clips continue to touch and stay in sync. The PR tells how its author did the check of each condition above.

## Step 8: Settings, helpers and system move out of the data model

- [x] The types, default values and text formats of preferences, shortcuts, presets, themes, looks and layouts move to the settings crate.
- [x] The small number of types that the settings and the data model use stay in the data model. An example is the columns of the Index.
- [x] Caches with a limit, and errors, move to `vidcut-base`.
- [x] Threads and the code that writes files safely move to `vidcut-system`. The helpers for folders and the cache also go there, until steps 18 and 19 move them to storage.
- [x] Rule 9 of `AGENTS.md` gives the new location of `Lru`.
- [x] This step only moves code.

Checks:

- The crate rules in `check.sh`.

## Step 9: The engine reads and keeps commands without JSON

- [x] vidcut reads commands directly. It does not make a JSON tree first.
- [x] The engine reads the name of a command directly.
- [x] Jobs, the log and undo labels use the command without a change.
- [x] Each undo step keeps the command. Copy as Command makes the JSON when a user uses it.
- [x] A track with layers finds the clip ids in the command directly.
- [x] An export command and a job in the render queue keep changed settings as typed values, not as text.
- [x] vidcut changes text from `--set` to typed values one time, when it gets the command.

Checks:

- `check.sh` gives an error if `Request::method` uses `serde_json`.
- `check.sh` gives an error if the IPC server reads a command into a `serde_json::Value`.

## Step 10: The window sends commands without JSON

Before this step, the window builds JSON in 2,330 locations in 131 files. Each page or group of panels is a dedicated PR. Until the last of these PRs, the bridge accepts typed commands and JSON.

- [x] The window builds each command as typed data, and the engine uses it without a change.
- [x] Command fields for tracks, subtitle tracks, timelines and compound clips contain an id or a name. The window always sends ids, and the engine uses them directly. The engine finds the item only for a name. A command refers to a track that is not in the project at that time by its slot.
- [x] The ids of tracks and subtitle tracks stay in all locations, also in saved undo history. In JSON an id is, for example, `"tr5"` or `"st2"`, and a name is, for example, `"V1"` or `"S1"`. Copy as Command and `history.get` show ids. Labels, errors and answers continue to show names.
- [x] The bridge does not accept a command name and JSON.
- [x] Some checks run while vidcut reads a command from JSON, for example the check for numbers that are too large. These checks also apply to typed commands where they are necessary.

Checks:

- The number of `json!` in the window decreases with each of these PRs.
- After the last PR, `check.sh` gives an error if `request` of the bridge accepts a `serde_json::Value`. JSON that is not a command stays in the window until steps 13, 18 and 27.
- After the last PR, typed commands from the window give tracks that are in the project as `TrackId` or `SubtitleTrackId`. `check.sh` gives an error if a command gives such a track as text. `TrackSlot` and `SubtitleSlot` stay only for new or relative slots.

## Step 11: One interop edge

Before this step, OTIO code is in `vidcut-core` and `vidcut-project`, OTIO bundles are in `vidcut-engine`, and the subtitle formats are in `vidcut-project`.

- [x] One crate, the interop edge, reads and writes OTIO files, OTIO bundles and subtitle files.
- [x] An edit gives and gets a still side file as typed data. The interop edge reads and writes the JSON.
- [x] The value checks that OTIO import uses from the editor move to the data model.
- [x] The text style of cues, language codes and WebVTT position settings stay in the data model. The export also uses them.
- [x] The window gets the contents of a subtitle file from the engine.
- [x] The media part reads LUT files and fonts. Drawing gets their contents, file sizes and file times, and reads no files.
- [x] The code that reads the LUT folders stays in the data model until step 14. The disk cache of the drawing part stays until step 19.
- [x] All other work in this step only moves code.

Checks:

- The crate rules in `check.sh`: only the engine can use the interop crate. Until step 14, `vidcut-core` can also use it.
- `check.sh` gives an error if the drawing crate uses `std::fs`.

## Step 12: Typed transitions, and closed data from other editors

Before this step, vidcut stores each transition as OTIO JSON and reads its type from that JSON. Clip effects, clip speeds, generators and compound clips also contain OTIO JSON from other editors.

- [x] vidcut stores dissolves, wipes, dips to color, pushes, slides, smooth cuts and audio crossfades as typed data.
- [x] vidcut uses the typed values. Kept data contains only the data that vidcut does not know. When interop writes a file, it puts the typed values into the kept data.
- [x] Kept data contains the OTIO JSON as text and gives no other data. Only the interop edge opens it, and thus OTIO files continue to round-trip.
- [x] Edits continue to move and cut the keyframes in that data. This step does not change that. vidcut keeps the changes that the edits make as typed values with the data, and the interop edge applies them when it writes. This step makes no other code for effects that vidcut cannot show.
- [x] At import, vidcut reads one time the names and facts that its other parts use, and keeps them with the data. These are the name of a transition and the names of kept clip effects. vidcut also keeps the name of a kept generator, and a value that tells if the generator is a clip with no media.
- [x] For a kept compound stack, vidcut reads three facts one time at import and keeps them with the stack. The facts are: if the stack has clips, if it is a timeline, and the Sequence IDs in it.
- [x] For kept clip effects, vidcut reads one time at import the facts about fades that a cut and a join use. These facts stay with the data.
- [x] Sequence IDs keep their values. Only the helper that formats them moves out of the OTIO helper file. New compound clips, multicam clips and nested timelines make them without OTIO JSON.
- [x] Only the interop edge reads or writes OTIO, OTIO bundles or subtitle files.

Checks:

- The check for this is to read the code and make sure that no other part opens OTIO data.

## Step 13: Each command has one location and a typed answer

Before this step, the code of one command is in some very long functions. One does the edit, one writes the undo label, one gives the answers to queries and one prints the answer. Answers are JSON.

- [x] The answer of each command is a type adjacent to its command.
- [x] Commands for which the engine gives the answer also get typed answers. Their code stays in the engine.
- [x] Typed answers contain `TrackId` and `SubtitleTrackId`, and not the text `"V1"`, `"A2"` or `"S1"`. This includes `Span.track`, which vidcut saves with undo history, and thus the project file changes.
- [x] `TrackNames` comes with the answer. It gives the name that each of those track ids has at that time.
- [x] JSON for `--json` and MCP writes track names, for example `"V1"` and `"S1"`. It is the same as the JSON output before this step.
- [x] JSON on the link to a vidcut process keeps track ids and sends `TrackNames` with the answer. The command line reads the two back as typed data.
- [x] The command line uses `TrackNames` to format track ids when it prints.
- [x] Each command that edits or reads the project has one dedicated function in the editor, in the file of its area.
- [x] The editor makes the undo label from the command, not from its JSON. The code for the label is in the same file.
- [x] The function that selects a command does no other work.
- [x] The command line makes the text that it prints from the type of the answer, with one file for each area.
- [x] These are also typed data: playhead, placed clips, bin, copied items, warnings, LUTs, presets, dynamics presets, queues and progress reports.
- [x] The clipboard contains the copied clips.
- [x] Until the last of these PRs, an answer is typed or is JSON. The last PR removes the JSON answers.

Checks:

- After the last of these PRs, `check.sh` gives an error if `Response.result` is a `serde_json::Value`.
- The bridge crate must not use `serde_json`.
- The check for this is to read the code and make sure that the functions are in the correct file.

## Step 14: An edit is only a calculation

Before this step, the editor uses all external items through two interfaces, `Env` and `Sources`, with 70 calls. They are for files, picture statistics, AI, transcripts, voices, PowerGrades, proxies and preferences.

For slow calls, the engine prepares the results before the edit on the project uses them. It runs the edit on a copy of the project first, or measures the values that it thinks the edit will use.

- [x] An edit gets the project, the command, the time, the settings that it uses and the values that are known.
- [x] It gives back the new project, the answer and the undo step.
- [x] If a value is not available, the edit tells which value. The engine gets the value and runs the edit again. A batch of commands operates the same.
- [x] While the engine gets that value, other commands continue to run.
- [x] vidcut does not call a paid service two times for one command. If the sound changed during that time, vidcut rejects the command. This step does not change that.
- [x] If the project closed during that time, there is no change and vidcut rejects the command. This step does not change that.
- [x] The editor does not use the drawing plan. The data model calculates the times that the editor uses. A result that vidcut must measure comes to the editor as a value. Examples are the values for ducking and reframing.
- [x] vidcut calculates the list of the changes of an edit one time: it compares the project before the edit with the project after it. The checks and the save operation use that one list. Undo follows in step 16, and playback and the window follow in step 20.
- [x] The rules that the project must obey after each edit are one list in one location.
- [x] The engine reads an imported file through the interop edge, and the edit gets its contents.
- [x] The editor gives back, as contents, the files that a command makes for the user. Examples are subtitles, the Index and markers as PDF. The engine writes these files until step 19.
- [x] The edit gets the PowerGrade library and the registers, and gives them back with its changes. The engine saves them.
- [x] The data model reads and writes no files. The code that reads folders and media files moves to the media part.
- [x] The editor and its undo history move from `vidcut-core` to `vidcut-edit`.

Checks:

- `check.sh` gives an error if the editor or the data model uses `std::fs`, `std::thread`, the system clock or `vidcut-system`. The data model continues to use some of them until steps 18, 19, 24 and 25, and `check.sh` shows these in a list.
- The crate rules: the editor uses only the data model, the settings, the commands, the helpers and the log.

## Step 15: One interface for the project file

Before this step, three files use the project database: the project tables, the undo history, and the code that runs edits. The code that runs edits keeps the save transaction.

- [x] One interface saves and loads the project and its undo history.
- [x] It gives and gets a project and undo steps, not an editor.
- [x] It saves the items that are in the list of changes. It does not compare projects.
- [x] The types of an undo step and of a register are in the commands part. Storage saves them and must not use the editor.
- [x] The code that calculates the changes is also not in the editor.
- [x] The check of a loaded project stays with the editor.
- [x] The interface opens and completes the save transaction.
- [x] The interface is a dedicated crate, and it shows no SQLite type to other crates.
- [x] The contents of the file stay the same in this step.
- [x] `vidcut-core` is empty, and this step removes it.

Checks:

- The crate rules in `check.sh`.
- No other crate can use `rusqlite`.

## Step 16: Undo without JSON

Before this step, an undo step records each changed field, and a ripple is one entry that moves many clips.

- [x] An undo step contains the changes as typed data: the values before and after the change.
- [x] vidcut makes an undo step from the list of the changes of the edit. It does not compare the two projects again.
- [x] Clips that moved by the same quantity are one entry. This step does not change that. A ripple edit does not save each clip that it moved.
- [x] Undo and redo apply the changes directly.
- [x] vidcut reads saved steps only when they are necessary, into the same cache with a limit as before this step.
- [x] Media paths in saved steps stay relative to the project. This step does not change that.
- [x] Debug builds continue to do a check that undo gives back the previous project. The check compares typed data.
- [x] vidcut stores values as MessagePack with field names. Formats without field names cannot read the data model back, because the data model does not write fields that have their default value.
- [x] First, a check writes and reads all of the data model one time in this format. This makes sure that it reads the same data back.

Checks:

- `check.sh` gives an error if the code for undo steps uses `serde_json`.
- A check writes the data model of a sample project in the new format, reads it back and compares the two.

## Step 17: The project file without JSON

- [x] Each table keeps its primary values in typed columns: numbers as numbers and ids as numbers.
- [x] vidcut stores each value one time, in a column or in the binary value of the row, and not in the two.
- [x] Nested settings, for example the grade of a clip, are one binary value in the row, in the format of step 16.
- [x] Other programs do not change the project file directly. Scripts use the command line.
- [x] A vidcut with a window is the owner of the project while the project is open. Other vidcut processes send their commands to it, or vidcut rejects their commands. This also applies to `--headless`.
- [x] Without a window, a command is the owner of the project only while it reads the project, or makes and saves an edit. Other commands wait for a maximum of 30 seconds. This step does not change that.
- [x] An export without a window reads the project one time and then releases it.
- [x] This step removes the code that finds changes that other programs made.
- [x] If the owner crashes, a user can open the project again immediately.

Checks:

- The storage crate must not use `serde_json`.
- `check.sh` gives an error if a table has a `data TEXT` column.
- No program does a check that only one vidcut at a time changes a project. The PR tells the manual tests of its author, and their results:
  - vidcut has the project open in its window. The author runs a command for the same project in a terminal.
  - No window is open. The author runs two commands for the same project at the same time.
  - The author kills vidcut while it has the project open. Then the author opens the project again.

## Step 18: The files of the app in one location

Before this step, each part of the app writes JSON files for its data. This step puts their contents through storage into two databases.

The app database contains the items that the user made and the condition of the app when it closed:

- [x] The attribute registers, the PowerGrade library and the known voices.
- [x] The recent projects and the known projects.
- [x] The size and position of each window, the viewer background, the folders, and the options of the pool, the mixer and the timeline.

It is always safe to delete the cache database:

- [x] Which encoders and hardware decoders operate on this computer.
- [x] The list of audio plugins.
- [x] The replies of speech services.
- [x] The data about each cached video.

Other items:

- [x] More than one vidcut process can use the two databases at the same time.
- [x] Reset vidcut removes and keeps the same items as before this plan. The log files are the only difference.
- [x] The file of each vidcut process stays a small dedicated file. `vidcut instances` continues to print JSON.
- [x] Preferences, presets, shortcut sets, dynamics presets, themes, looks and layouts stay files that users can edit or give to other users. Storage reads and writes them.
- [x] Storage sees when a user edits preferences or a theme, and tells the engine.
- [x] The window does not save files. It gets its saved values when it starts, and sends changes through the bridge.
- [x] Storage knows only the data model, the settings and the commands. Storage saves data for the window, the engine and the export. The types of that data move into the data model, the settings or the commands, not into storage. For example, the options of the mixer move to the settings.
- [x] The app gives the log its folder when vidcut starts.

Checks:

- `check.sh` gives an error if code that is not in the storage crate or the start of the app calls `dirs::config()` or `dirs::state()`.
- `check.sh` gives an error if the settings crate uses `std::fs`, `std::thread`, the system clock or `vidcut-system`. It also gives an error if the crate does a check that a file or folder is on the disk.

## Step 19: Cached files, proxies and AI models in one location

Before this step, the cache folder has one helper with six types of files: thumbnails, waveforms, analysis, decoder tests, rendered video and masks. The helper gives file paths, and many parts use it directly.

Playback writes proxies into a folder from the preferences, and the AI crate downloads models into a dedicated folder.

- [x] Storage is the owner of the cache folder, the proxy folder and the AI model folder. No other part makes a path in them.
- [x] Each type of cached file has dedicated calls. A part gives and gets the data, for example the peaks of a waveform, and not a path.
- [x] Video that an encoder writes, for example rendered video and proxies, gets its location from storage. Storage records the video when it is completed.
- [x] The AI part downloads a model, and storage writes it. A part that opens a model gets the location from storage.
- [x] The size limit and the cleanup stay in one location. This step does not change that.
- [x] Reset vidcut uses the same interface.
- [x] The interop edge writes the files that a command makes for the user. Examples are subtitles, the Index and markers as PDF. Before this step, the engine writes them.
- [x] The media part writes the Blackmagic RAW side file that a command saves. Before this step, the engine writes this file.
- [x] The commands `frame.render`, `frame.scope`, `storyboard.render` and `gui.screenshot` each save a PNG file. The export writes that file. Before this step, the engine writes it.
- [x] The caller of the drawing plan tells it which font files are on the disk. Before this step, the drawing plan examines the disk for the files.

Checks:

- `check.sh` gives an error if code that is not in the storage crate calls `dirs::cache()` or `dirs::models()`, or uses the cache helper.
- `check.sh` gives an error if code that is not in the parts below creates, writes, moves or deletes a file or folder. It examines the code for `std::fs` and for `vidcut-system`.
- Those parts are storage, the export, the interop edge, the log, `vidcut-system` and the link to a vidcut process. The code that writes Blackmagic RAW side files is also one of them. The check does not include tests and examples.
- `check.sh` gives an error if the helpers, the commands or the drawing plan use `std::fs`, `std::thread`, the system clock or `vidcut-system`. It also gives an error if one of them does a check that a file or folder is on the disk.
- The commands part continues to start one thread, to build the schema. That thread stays until step 28, and `check.sh` shows it in its list.

## Step 20: Each item of the app's state has an owner

Before this step, all the state of the app is one struct, `Live`, with 151 fields. All of its code can change all of the fields.

| Owner in the engine | Its state |
|---|---|
| Project | The open project, its undo history and the save operations |
| Workspace | Selection, playheads, marks in the source, viewer mode and clipboard |
| Playback | The players and the items that they play |
| Jobs | Jobs that run or wait, their progress, and who waits for them |
| Media facts | Thumbnails, waveforms, files that vidcut cannot find, and transcripts |
| Settings | Preferences, shortcuts, theme, layouts and LUT folders |
| Messages | Notices |

- [x] Each owner is a module with private fields.
- [x] An owner changes only its state. It gives back the result, and the engine sends that result to the other owners.
- [x] The engine makes the copy that the window shows from the data that each owner gives.
- [x] The project owner gives the list of the changes of an edit to playback and to the copy for the window. Playback and that copy do not compare projects.

Checks:

- The compiler: the fields are private to their module.

## Step 21: One method to run a command

Before this step, a command runs through one function of 2,059 lines when the window is open. It runs through a different function of 635 lines when the window is not open. Many commands have code in the two functions.

- [x] The engine is the same with and without a window.
- [x] The code for each command is in one location, in the file of its area.
- [x] A command that cannot run without the window tells this when there is no window. This step does not change that.
- [x] If a vidcut process has the project open, the command line sends the command to that process. This step does not change that.
- [x] The log also gives the name of the part that did each piece of a command. It also gives the time from the start to the end of that piece.

Checks:

- `check.sh` gives an error if more than one engine file has code for the same command.

## Step 22: One method to run slow work

- [x] Measurements, analysis, downloads, proxies, rendered video and exports are all jobs. The task that finds audio plugins is also a job.
- [x] A job gets its input as data when it starts, and gives its result as data at its end. It does not change the project or the state of the engine directly.
- [x] Wait, progress, cancel and the sequence of jobs are the same for all jobs.
- [x] The log gives the name of the part that ran each job, and the command that started the job.

Checks:

- `check.sh` gives an error if code of the engine that is not in the jobs module starts a thread. The check contains a list of the threads that must always run.

## Step 23: Parts get their settings and do not read them

- [x] Only the settings owner of the engine gets preferences from storage.
- [x] Each other part gets the values that it uses when a caller calls it or starts it.
- [x] A changed preference goes to the parts through the engine.
- [x] This step removes the values that all of the process uses. A value stays if the process has only one item of that type. The caches of drawing, the media part, masks and audio plugins stay until step 24.

Checks:

- `check.sh` gives an error if code that is not in the settings owner loads preferences.
- `check.sh` has a list of the permitted values that all of the process uses and that can change. It gives an error for a new one.

## Step 24: One renderer, and a dedicated part for audio plugins

Before this step, the code that makes the picture and mixes the sound is in the export code. The player uses it from there, and the export uses some code of the player.

- [x] The renderer gives the completed picture and sound of a moment. It does not know the player or the export.
- [x] The renderer does titles, subtitles, grades, retime, upscaling, scopes and reverb.
- [x] The viewer, stills, thumbnails of graded clips, rendered video and export all use it.
- [x] The renderer is not the owner of project state or app state. It can always make again open decoders, reverb tails and plugins that run.
- [x] Only the renderer uses drawing.
- [x] Audio plugins are a dedicated part. That part finds them, runs them in a dedicated process and shows their windows.
- [x] The renderer gives sound to a plugin and gets sound back. The window of a plugin comes from the same plugin instance that makes the sound.
- [x] The media part does not know the drawing plan. It gets files, times and sizes.
- [x] The caches of drawing, the media part, masks and audio plugins are not values that all of the process uses. The renderer and the audio plugins part keep them.

Checks:

- The crate rules in `check.sh`.

## Step 25: Player, export and analysis are different parts

- [x] The player keeps time, plays the sound and shows the pictures.
- [x] The export makes videos, sound, stills, proxies and rendered video. It does not know the player.
- [x] Masks, tracking, stabilization, loudness, waveforms, transcripts and voices are in the analysis part.
- [x] The AI part only runs and downloads models, and uses speech services. The engine, the analysis and the renderer control when it does this.
- [x] Each part has a small dedicated interface for the data that it must keep, and the engine connects that interface to storage.

Checks:

- The crate rules in `check.sh`.

## Step 26: No panel uses a different panel

Before this step, the pages and panels of the window use each other in loops.

- [x] The window has four layers: the frame with its menus, the pages, the panels and the controls. Each uses only the layers below it.
- [x] A panel gets the copy from the engine to show, has private state, and sends commands. It does not see other panels.
- [x] An item that two panels use is a control, or a value that their page gives them.
- [x] Calculations on the project are in the data model, not in panels.
- [x] The frame opens dialogs and shortcuts.
- [x] The window starts no threads. Slow work is a job in the engine.

Checks:

- `check.sh` gives an error if a file of one panel refers to a different panel, or if a layer refers to a layer above it.
- `check.sh` gives an error if the window uses `std::thread` or `vidcut-system`.

## Step 27: The removal of the last JSON in the app

- [x] The ripple of a grade to other clips compares the node settings directly.
- [x] vidcut reads the name of a normalize mode directly.
- [x] The preferences dialog does not change the preferences to JSON.
- [x] A copy of clips or subtitles puts a short text on the system clipboard, not JSON. Scripts get the copied clips from `edit.copy`.
- [x] vidcut identifies the pictures of titles and looks in the library without JSON.
- [x] Thumbnails of graded clips and the mask cache identify clips without the JSON of the clip.
- [x] The render cache and the decoder make their keys without JSON.
- [x] vidcut and its audio plugin process communicate in binary.
- [x] Cached transcripts and voice data are binary, and vidcut makes the keys for loudness, speech and voices without JSON.
- [x] The editor and the data model build typed answers directly instead of building JSON and reading it back.
- [x] The editor makes undo labels and other texts from typed values, not from JSON.
- [x] The window uses no JSON for comparing settings, copying commands or checking clips.

Checks:

- `check.sh` has a list of the files that this step changes, and gives an error if `serde_json` is in them.
- `check.sh` gives an error if `json!` is in code of the window that is not a test.

## Step 28: One JSON edge, and checks that keep the architecture

- [x] The JSON edge is a dedicated crate. It reads commands, reads and writes answers, and gives the schema.
- [x] vidcut reads a command from JSON text and binary directly, without building a JSON tree first.
- [x] The JSON edge reads the text of `--set`.
- [x] An export override is typed data in commands and in saved render jobs.
- [x] No answer contains JSON. Before this step, these contain JSON: the render plan of `export.plan`, the command and reply of a job, generator settings and effect values. The project and schema documents also contain JSON.
- [x] An imported timeline document in a command stays text instead of a JSON value.
- [x] The window uses no JSON.
- [x] The link to a vidcut process is in the app and uses the JSON edge. The engine knows no JSON.
- [x] The small file of each running vidcut process is binary.
- [x] The app does not use the media part.
- [x] The code that reads and writes Blackmagic RAW side files moves from the data model to the media crate, adjacent to the BRAW decoder.
- [x] This step makes private the code that a part shows but no other part uses.
- [x] The sections from "Goal" to "Rules of the architecture" become `docs/architecture.md`, and `AGENTS.md` points to it.

Checks:

- `check.sh` gives an error if code that is not in the JSON edge or the interop edge uses `serde_json`. Only the three formats in rule 10 of the architecture can also use it.
- `check.sh` gives an error if a crate uses a part that the table in `docs/architecture.md` does not give for it.

## Step 29: Cleanup

When each part has one task, it is easier to find code that no other code uses or that is in two locations.

- [ ] This step removes code that no other code uses.
- [ ] Code that does the same task in two locations becomes one.
- [ ] This step examines each part. The window comes first, because it is the largest.
- [ ] vidcut operates the same as before this step.
- [ ] A smaller number of lines is good, but it is not a goal.
- [ ] This step removes the plan file, moves the rules for each PR that stay true to `docs/architecture.md`, and moves the list of speed work to `docs/todo`.

No program can do a check of this step. Each PR tells which code it removed and how its author did the check of that.

## Speed work after this plan

- An edit adds its step to the undo list without a copy of the list.
- The selection keeps each id one time, and vidcut makes it again only when an edit deletes a selected item.
- After an edit, the window gets the project without a copy, unless a mask changed.
- The timeline gives names to its parts and builds no text for that.
- A new measurement gives the time of the jump to the start of a long history. If the jump is slow, the history keeps a full copy of the project at regular intervals of steps.
