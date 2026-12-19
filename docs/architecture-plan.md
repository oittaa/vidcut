# Architecture plan

Written on 2026-12-15 for master at `c2856f2da`. Nothing here is measured.

## Goal

- Each part of vidcut has one job, and it is clear which part a fault is in.
- Each fact is kept in one place. What can be worked out from it is not stored again.
- Each piece of the running app's state has one owner. Only the owner changes it.
- A command runs the same way from the window, the command line, scripts and MCP.
- An edit is only a calculation. It does not wait, read files or call AI.
- One part saves everything that vidcut keeps for itself.
- JSON is used only toward the command line, scripts and MCP, and where an outside format or service requires it.
- Files that people edit or share stay text. Everything else is saved in binary.

Speed comes after this plan. A PR may make vidcut slower.

## The parts

A part may use only the parts in its last column. "Data" is the data model, and "plan" is the drawing plan. Every part except the speech library may also use the helpers and the log. Those two use nothing.

| Part | Crate | Its job | May use |
|---|---|---|---|
| Log | `vidcut-log` (new) | Log lines with levels, and where they go | nothing |
| Helpers | `vidcut-base` (new) | Limited caches and errors. It only calculates | nothing |
| System | `vidcut-system` (new) | Threads and safe writing of files | nothing more |
| Data model | `vidcut-project` | Timelines, clips, grades, ids and times, and calculations on them | nothing more |
| Settings | `vidcut-settings` (new) | What preferences, shortcuts, presets, themes and layouts hold, and their text formats | data |
| Commands | `vidcut-commands` | Every command, its answer, undo steps and registers | data, settings |
| Drawing plan | `vidcut-plan` | What is seen and heard at each moment | data |
| Editor | `vidcut-edit` | How a command changes a project, and undo | data, settings, commands |
| Interop edge | `vidcut-interop` (new) | OTIO files, subtitle files, still side files and lists made for the user | system, data |
| Storage | `vidcut-storage` (new) | The project file, the app's own files, cached files, proxies and AI models | system, data, settings, commands |
| Media | `vidcut-media` | FFmpeg, graphics card, sound devices, and reading media files, LUTs and fonts | system, data |
| Audio plugins | `vidcut-plugins` (new) | Finding and running audio plugins and showing their windows, in a process of its own | system, data |
| Speech library | `transcribe-cpp-sys` | The C++ library that turns speech into text | nothing |
| AI | `vidcut-ai` | Running and downloading AI models, and speech services | system, data, media, speech library |
| Drawing | `vidcut-draw` | Drawing layers, titles and grades on the graphics card | system, data, plan, media |
| Renderer | `vidcut-render` (new) | The finished picture and sound of a moment, thumbnails and scopes | system, data, plan, media, audio plugins, AI, drawing |
| Player | `vidcut-play` | Playing the renderer's picture and sound in time | system, data, plan, media, renderer |
| Export | `vidcut-export` (new) | Making videos, sound, stills, proxies and rendered video | system, data, plan, media, renderer |
| Analysis | `vidcut-analysis` (new) | Masks, tracking, stabilization, loudness, waveforms, transcripts and voices | system, data, plan, media, AI, renderer |
| Bridge | `vidcut-bridge` | All that the window sees of the engine | data, settings, commands |
| Engine | `vidcut-engine` | The running app: it runs commands and jobs, and joins the parts | system, data, settings, commands, plan, editor, interop, storage, media, audio plugins, AI, renderer, player, export, analysis, bridge |
| Window | `vidcut-window` | Pages and panels | data, settings, commands, bridge |
| JSON edge | `vidcut-json` (new) | Commands and answers to and from JSON, and the schema | data, settings, commands |
| App | `vidcut` | The command line, MCP and the link to a running vidcut. It starts the window and the engine | system, data, settings, commands, storage, bridge, engine, window, JSON edge |

`vidcut-core` goes. Its parts move to the editor, storage and the interop edge.

### The parts that do something

An arrow means "uses". The parts that are used for data, calculations, files and threads are in later diagrams.

```mermaid
flowchart TD
  APP[App] --> JE[JSON edge]
  APP --> W[Window]
  APP --> B
  APP --> E
  APP --> S
  W --> B[Bridge]
  E[Engine] -->|implements| B
  E --> ED[Editor]
  E --> S[Storage]
  E --> IE[Interop edge]
  E --> PL[Player]
  E --> EX[Export]
  E --> AN[Analysis]
  E --> R
  E --> AU
  E --> AI
  E --> ME
  PL --> R[Renderer]
  PL --> ME
  EX --> R
  EX --> ME
  AN --> R
  AN --> AI
  AN --> ME
  R --> D[Drawing]
  R --> AU[Audio plugins]
  R --> AI[AI]
  R --> ME
  D --> ME[Media]
  AI --> ME
  AI --> SL[Speech library]
```

The window never uses the engine. Its calls go to the bridge, and the engine answers them.

### What is outside vidcut

Each thing outside has one part that deals with it.

```mermaid
flowchart LR
  W[Window] --- US([People])
  APP[App] --- SH([Command line, scripts and MCP])
  S[Storage] --- PF[(Project file)]
  S --- AD[(App database)]
  S --- CD[(Cache database)]
  S --- TF([Preferences and other text files])
  S --- CF([Cached files, proxies and AI models])
  IE[Interop edge] --- OF([OTIO, subtitles, still side files and lists])
  EX[Export] --- VF([Videos, sound and stills])
  ME[Media] --- MF([Media files, LUTs, fonts and Blackmagic RAW side files])
  ME --- HW([Graphics card and sound devices])
  AI[AI] --- SS([Speech services])
  AU[Audio plugins] --- AP([Plugin process and plugin windows])
  LO[Log] --- LF([Log files])
```

### What each part knows

An arrow from a box goes for every part in it.

```mermaid
flowchart TD
  subgraph G1[Know the commands]
    ED[Editor]
    S[Storage]
    B[Bridge]
    W[Window]
    JE[JSON edge]
    APP[App]
  end
  subgraph G2[Knows the commands and the drawing plan]
    E[Engine]
  end
  subgraph G3[Know the drawing plan]
    D[Drawing]
    R[Renderer]
    PL[Player]
    EX[Export]
    AN[Analysis]
  end
  subgraph G4[Know only the data model]
    IE[Interop edge]
    ME[Media]
    AU[Audio plugins]
    AI[AI]
  end
  G1 --> CO[Commands]
  G1 --> SE[Settings]
  G1 --> DA[Data model]
  G2 --> CO
  G2 --> SE
  G2 --> PN[Drawing plan]
  G2 --> DA
  G3 --> PN
  G3 --> DA
  G4 --> DA
  CO --> SE
  CO --> DA
  SE --> DA
  PN --> DA
```

### What almost every part uses

```mermaid
flowchart TD
  ALL([Every other part, except the speech library]) --> HE[Helpers]
  ALL --> LO[Log]
  SYS([App, engine, storage, interop edge, media, audio plugins, AI, drawing, renderer, player, export and analysis]) --> SY[System]
  SY --> HE
  SY --> LO
```

### Inside the engine

The boxes after "Runs commands" are the owners of the engine's state. The result of a job goes back to "Runs commands".

```mermaid
flowchart LR
  CM([A command]) --> RC[Runs commands]
  RC --> PR[Project]
  RC --> WS[Workspace]
  RC --> PB[Playback]
  RC --> JO[Jobs]
  RC --> MF[Media facts]
  RC --> ST[Settings]
  RC --> MS[Messages]
  RC --> CW([Copy for the window])
  PR --> ED([Editor])
  PR --> IE([Interop edge])
  PR --> S([Storage])
  MF --> S
  ST --> S
  PB --> PL([Player])
  JO --> EX([Export])
  JO --> AN([Analysis])
  JO --> R([Renderer])
  JO --> AU([Audio plugins])
  JO --> AI([AI])
  JO --> ME([Media])
```

### Inside the window

```mermaid
flowchart TD
  FR[Frame with menus, shortcuts and dialogs] --> PA[Pages]
  PA --> PN[Panels]
  PN --> CT[Controls]
  FR -->|commands| B([Bridge])
  PN -->|commands| B
  B -->|copy to show| FR
```

## How a command runs

1. A command arrives as typed data, from the window or from the JSON edge.
2. The engine gives it to the part that does it.
3. An edit gets the project, the command and the values it needs. It gives back the new project, the answer and the undo step.
4. If an edit needs something that is not known yet, such as the loudness of a clip, it stops and says what. The engine gets it as a job and runs the edit again.
5. What changed is worked out once, by comparing the project before and after. Checks, undo, saving, caches and the window all use that one list.
6. The engine saves the result through storage, and tells the player and the window what changed.
7. The answer goes back as typed data. Only the JSON edge makes JSON from it.

## How a picture reaches the screen

1. The drawing plan says what is seen at a moment.
2. The renderer gets the frames from the media part, and drawing puts them together on the graphics card.
3. The player decides when the picture is shown.
4. The window gets the finished picture through the bridge and shows it. The picture stays on the graphics card.

An export does steps 1 and 2 the same way, and then writes the picture to a file.

## Rules of the architecture

1. A part uses only the parts listed for it. `check.sh` refuses anything else.
2. A part shows only what others need. The rest is private.
3. The helpers, the data model, the settings, the commands, the drawing plan and the editor only calculate. They use no files, no threads and no clock.
4. Only storage, the export and the interop edge write files. The media part writes Blackmagic RAW side files, and the log writes its own files.
5. The renderer, the player, the export and the analysis do not know storage. If one needs something kept, it says so in a small interface of its own, and the engine connects it to storage.
6. Settings are given to a part. No part below the engine reads them itself.
7. Values that the whole process shares are allowed only for things that exist once. Examples are the graphics card, FFmpeg, the log and loaded AI models.
8. The viewer, stills and export get their pictures from the same renderer. What differs, such as a smaller size or a proxy, is a setting they give it.
9. The renderer owns no project or app state. What it keeps between moments can be rebuilt at any time.
10. Three JSON formats stay where they are read: speech services, the headers of AI model files, and Blackmagic RAW side files.
11. An error is passed on or logged. It is dropped only when nothing is lost by it.
12. A project has one owner at a time, and only the owner writes to its file. A vidcut with a window is the owner while it has the project open. Without a window, a command is the owner only while it reads the project, or makes and saves an edit.

## Rules for each PR

- The table of parts shows the end result. Until the step that removes an old use is done, `check.sh` still allows that use, and lists it with the number of that step.
- The steps are done in order. A step may be several PRs, and vidcut works after each of them.
- Before a step starts, its section is checked against the code as it is then. What is wrong is corrected in the plan first.
- Moving code and changing what it does are separate PRs or separate commits.
- The same commands give the same JSON answers before and after. Each difference is listed in the PR.
- A PR that sets a rule for later code adds a check for it to `check.sh`. Examples are which part may use which, and where JSON is allowed. No check only bans the name of old code.
- When a PR changes what vidcut does, a review doesn't block it over a difference that a user couldn't see or hear. The exception is a fault that can break a project.
- A step that no program can check says so, and says how it was checked.
- Only the current project file format is read and written.

## Steps

| Step | What changes | Changes the project file | Status |
|---|---|---|---|
| 1 | This plan | no | done |
| 2 | One log | no | done |
| | **The data model** | | |
| 3 | Clip ids are numbers | yes | done |
| 4 | One kind of timeline, and one source for each clip | yes | done |
| 5 | The other ids are numbers | yes | done |
| 6 | A track keeps one id for life | yes | done |
| 7 | A clip's start is kept once | no | done |
| 7b | The frame rate can change at any time | no | done |
| 7c | One way to work out frames | yes | done |
| 8 | Settings, helpers and system leave the data model | no | done |
| | **Commands and editing** | | |
| 9 | The engine reads and keeps commands without JSON | yes | done |
| 10 | The window sends commands without JSON | yes | done |
| 11 | One interop edge | no | done |
| 12 | Typed transitions, and closed data from other editors | yes | done |
| 13 | Each command has one home and a typed answer | yes | done |
| 14 | An edit is only a calculation | no | done |
| | **Saving** | | |
| 15 | One interface for the project file | no | open |
| 16 | Undo without JSON | yes | open |
| 17 | The project file without JSON | yes | open |
| 18 | The app's own files in one place | no | open |
| 19 | Cached files, proxies and AI models in one place | no | open |
| | **The engine** | | |
| 20 | Each piece of the running app's state has an owner | no | open |
| 21 | One way to run a command | no | open |
| 22 | One way to run slow work | no | open |
| 23 | Settings are given, not read | no | open |
| | **Picture and sound** | | |
| 24 | One renderer, and audio plugins of their own | no | open |
| 25 | Player, export and analysis are separate parts | no | open |
| | **The window and the edges** | | |
| 26 | No panel uses another panel | no | open |
| 27 | The last JSON inside the app goes | no | open |
| 28 | One JSON edge, and checks that keep the architecture | no | open |
| 29 | Cleanup | no | open |

Steps 16 and 17 are merged right after each other, because both set how the project file stores its values.

## Step 2: One log

Today warnings are printed to the terminal, and they are lost when there is none. Debug messages are all on or all off. FFmpeg has a setting of its own. The command log is only in memory.

| Level | What it is for |
|---|---|
| Error | Something that was asked for failed |
| Warning | Something went wrong, and vidcut went on another way, such as on the CPU when the graphics card failed |
| Info | Commands, jobs, and projects opened and saved |
| Debug | Details for finding a fault, such as which decoder a file uses |
| Trace | What happens for every frame |

- [x] The log is its own crate. It uses the `tracing` library.
- [x] Each line has the time, the level, the part it comes from and the text.
- [x] There is only one log. `gui.log` shows the command lines from it. The window has no list of commands.
- [x] Each running vidcut writes a log file of its own in vidcut's folder. The files have a size limit with a name, and the oldest go first.
- [x] Info and worse are written by default. One setting, `VIDCUT_LOG`, changes the level for everything or for one part. `VIDCUT_DEBUG` and `VIDCUT_AV_LOG` go.
- [x] Messages of FFmpeg and the AI libraries go to the same log.
- [x] Warnings and errors still show in the terminal when there is one. The log never goes to standard output, because scripts and MCP read it.
- [x] A crash is written to the log.
- [x] Each command and each job is logged with its name, its result and how long it took.
- [x] How long something took is measured with the system's most exact steady clock and kept in nanoseconds. Only what is shown is rounded.
- [x] Keys of speech services are never logged.
- [x] What the user should see stays a notice in the window. An error notice is also logged.
- [x] Reset vidcut removes the log files.

Checked by:

- `check.sh` fails if `println!`, `eprintln!` or `dbg!` is used outside the command line, the log, tests and examples.

## Step 3: Clip ids are numbers

- [x] A clip id is a number inside the app.
- [x] The text `c12` is made only for messages, labels, OTIO files, the command line, scripts and MCP.
- [x] A command that arrives as text is read once. After that, the app uses the number.
- [x] A wrong id like `c01` is refused with "no clip c01" and the same error code, as today.
- [x] In JSON, a clip id is written as `c12`. In binary formats, it is written as a plain number. One type does both.
- [x] Reading accepts both forms everywhere, because serde cannot always tell inside a nested type which format it reads.
- [x] Keyframes on a subtitle cue work without a fake clip in place of the cue, and without copying the clip.
- [x] Where there is no clip, the app holds "no clip", never a fake id.
- [x] The preview of generated media gives its clip a real id.
- [x] The mask cache tells clips apart without a clip id.
- [x] The project file stores the clip id once, as a number.
- [x] Clips sort by id as numbers: `c2` comes before `c10`.
- [x] Two clips never share an id. Clip ids are not compared with the ids of other kinds.

Checked by:

- `check.sh` fails if the clips table's id column is not `INTEGER`.
- `check.sh` fails if the id of `Clip` is a `String`.

## Step 4: One kind of timeline, and one source for each clip

Today timelines and compound clips are two types. The tracks of the open one are moved out of its place and into the project. A timeline that plays inside another one is also kept as a copy that looks like a compound clip.

What a clip plays is spread over five fields, so a clip could have two sources at once.

This step is at least three PRs. First the open timeline stays in its place, then the types become one, and then each clip gets one source.

- [x] The open timeline stays in its place. The project only says which one is open.
- [x] Code that reads or changes tracks gets the timeline it works on.
- [x] Timelines, compound clips and multicam clips use one type for what they all hold: tracks, marks, markers, frame rate and start timecode.
- [x] What only one of them has stays in its own type, such as a timeline's buses or a multicam clip's angles.
- [x] A clip that plays a timeline points to that timeline. The copy goes.
- [x] What a clip plays is one value: media, a timeline, a title, a generator or an adjustment. Compound and multicam clips count as timelines here, and the angle is kept with the timeline.
- [x] Opening a timeline stays an undo step, as today.

Checked by:

- `check.sh` fails if `Project` has a field `tracks` or `nested`.
- `check.sh` fails if `Project` hands out tracks, marks, markers or subtitles without a `SheetId`.
- `check.sh` fails if `Timeline` or `Compound` has its own field `tracks`, `marks`, `markers`, `fps`, `drop_frame` or `start_tc`.
- `check.sh` fails if `Clip` has a field `media`, `compound`, `title`, `generator` or `adjustment`.

## Step 5: The other ids are numbers

- [x] The ids of media, timelines, markers, transitions, subtitle cues, sync groups, stills, albums, color groups and render jobs are numbers inside the app.
- [x] Timelines, compound clips and multicam clips share one kind of id, and two of them never have the same number.
- [x] Each other kind of id has its own type, so two kinds cannot be mixed up.
- [x] The project check compares ids only within one kind.
- [x] The list of what an edit changed uses the numbers.

Checked by:

- `check.sh` fails if one of the types listed above has a `String` id.

## Step 6: A track keeps one id for life

Today a track's id is its place: `V2` becomes `V3` when a track is added below it. Ducking, dynamics and the monitor, when it plays an audio track, are then corrected by hand.

- [x] A track has a number that never changes.
- [x] `V1` and `A1` are worked out from the order of the tracks, for the window, messages, commands and answers.
- [x] Ducking, dynamics and the monitor point to the number. The code that corrects their names after a move goes.
- [x] A command that names `V2` means the track that is V2 when the command runs, as today.
- [x] Subtitle tracks work the same way. `S1` is also a place today.

Checked by:

- `check.sh` fails if the id of `Track` or `SubtitleTrack` is a `String`.

## Step 7: A clip's start is kept once

Today the start of a clip is in the clip and in its track's list. The project file already stores it once.

- [x] Only the track's list has the start.
- [x] Moving a clip does not change the clip itself.
- [x] Code that needs both gets the clip together with its place.
- [x] In JSON, a clip still has its start.

Checked by:

- `check.sh` fails if `Clip` has a field `start`.

## Step 7b: The frame rate can change at any time

Today the frame rate and drop-frame of a project are locked while it has a timeline. Those of a timeline with its own settings are locked while it has clips. This is copied from Resolve.

vidcut can already convert clips to another rate. It does so when clips are pasted into a timeline at another rate.

This step changes what vidcut does, so it is a PR of its own. It is called 7b so that the other steps keep their numbers.

- [x] The frame rate and drop-frame of a project or a timeline can change at any time, also while a compound clip is open.
- [x] Everything on the timeline keeps its time, to the nearest frame of the new rate. This includes transitions, keyframes, markers, In/Out marks, subtitles, track automation, the timeline grade and the offline reference.
- [x] Clips that touch each other still touch, apart from the cases that step 7c lists. The playhead stays at the same time, also in timelines that are not open.
- [x] The start timecode keeps its label. A timeline that starts at 01:00:00:00 still does.
- [x] A new project rate converts every timeline that uses the project's settings. Timelines with their own settings, compound clips and multicam clips keep their rate.
- [x] A timeline that plays inside another one keeps its place and length there. How far its clip can be trimmed out is converted too.
- [x] Turning Use Project Settings on or off converts the timeline when the two rates differ.
- [x] Sync groups, the In/Out marks of the source tape and the ranges of jobs in the render queue are converted too. So are the marks, markers and left-out parts of stills and sound files.
- [x] Drop-frame changes only how the timecode is written. No clip moves.
- [x] A clip that is too short for one frame at the new rate goes. The answer and a notice in the window say how many went.
- [x] A change is one undo step, and undo brings back every frame as it was.
- [x] Adding a file to a project with a timeline still never changes the rate.
- [x] Paste, import, compound clips and this step use the same conversion.
- [x] The texts in the window that say when the rate is locked go. The spec tells the new behavior, and `docs/gotchas.md` tells Resolve's lock.

Checked by:

- No program checks that everything keeps its time. The PR says how it was checked, from 25 to 30 fps and from 60 to 24 fps.

## Step 7c: One way to work out frames

Today several places work out which frame a clip shows, and each rounds in its own way. A frame rate change then has to repair what no longer fits. This step changes what vidcut does.

- [x] One calculation says which frame and sound a clip plays at any moment. Playback, edits, export and frame rate changes all use it.
- [x] Picture and sound use the same exact time, so linked sound can't slip from its picture.
- [x] Clips that touch still touch after a frame rate change, with no black frames.
- [x] The repair code from step 7b is removed.
- [x] The spec no longer lists exceptions for clips that touch.
- [x] A short design comes before any code, and it must handle every case below.

Step 7b still gets these wrong:

- Whole files at another frame rate than the project can get a black gap of one frame between them, or two frames in slow motion.
- A clip that plays a timeline or compound clip to its end can get one frame shorter. This can leave the same gap.
- A file played backward in full can end a few frames early. At the end of a nested timeline, this can show as a black frame.

These must stay right:

- Linked picture and sound stay in sync in J and L cuts, also in compound and multicam clips.
- Sound recorded apart stays lined up with its picture when the two are linked or start on the same frame.
- Backward clips, freeze frames and clips with speed ramps are not removed.
- Nested timelines at another frame rate show the right frames, apart from the cases above.
- A picture clip's first frame stays the frame of its In after a rate change or decompose.

Checked by:

- No program checks that clips still touch and stay in sync. The PR says how each case above was checked.

### Design

- **One source position (`ClipPlay` in `vidcut-project`):** Every clip starts at exact `source_in + phase` at timeline offset `0`. Backward clips anchor at their right edge (`source_in = N`, not `N - 1`). Sub-zero rounded starts use `source_in = -1` with `phase` in `0..1`.
- **One continuous walk (`Pace::walk`):** Speed sections measure change from `0` at `u = 0`. A single tolerance `TIME_EPS = 1e-7` replaces `FRAME_SLACK`, `grid_slack` and the old `1e-6` frame tolerances.
- **Picture frames and edge clamping:** Frame `k` sweeps `walk(k)` to `walk(k + 1)` and samples the lower edge. Media indices clamp to `0..count`, preventing 1–2 frame black gaps.
- **Sound samples:** `ClipPlay::sample_at` uses the exact same anchor and `Pace::walk` as picture. Sound outside `0..file_samples` emits `AudioPiece::Silence` with offset fades and keyframes.
- **Rate changes (`conform.rs`):** A picture clip keeps its exact source In at its rounded start. Linked audio follows its picture's rounding (`conform::pictures`) to stay in sync. Ramps convert `at` and `skip` together.
- **Unlinked sound:** sound that is not linked to its picture moves by its own rounding, as on master. When the two start on different frames, it can move by up to almost one frame against the picture.
- **Freeze frames:** a freeze holds the frame shown where it starts, with no ease. Past the end of its file it shows the edge frame, as every frame there does. A clip that is frozen in every frame moves onto that edge frame (`Project::hold_inside`, called by every speed edit).
- **Fit checks (`pace::Fit`):** an edit that picks frames needs each frame inside the source (`Fit::Every`). A clip in a project needs some part inside it (`Fit::Part`). A trim may keep frames past the source that the clip already reached.
- **Nested timelines (`nesting.rs`, `render/expand.rs`):** Compound lengths stay exact without `at_least` inflation. Cross-rate expansion maps directly without `conform::played`, holding edge frames on overhangs.
- **Removed:** `FRAME_SLACK`, `grid_slack`, `shown_frame`, `source_frame`, `heard_frames`, `frames_from`, `rescale_started`, `nesting::at_least`, `conform::{fitted,joined,grown,fit,cuts,reach,Limits,played}`.

## Step 8: Settings, helpers and system leave the data model

- [x] The types, usual values and text formats of preferences, shortcuts, presets, themes, looks and layouts move to the settings crate.
- [x] The few types that both need, such as the columns of the Index, stay in the data model.
- [x] Limited caches and errors move to `vidcut-base`.
- [x] Threads and safe writing move to `vidcut-system`. The helpers for folders and the cache go there too, until steps 18 and 19 move them to storage.
- [x] Rule 9 of `AGENTS.md` names the new place of `Lru`.
- [x] This step only moves code.

Checked by:

- The crate rules in `check.sh`.

## Step 9: The engine reads and keeps commands without JSON

- [x] Commands are read without a JSON tree in between.
- [x] The engine reads a command's name directly.
- [x] Jobs, the log and undo labels use the command as it is.
- [x] Each undo step keeps the command itself. Copy as Command makes the JSON when it is used.
- [x] A track with layers finds the clip ids in the command directly.
- [x] An export command and a job in the render queue hold changed settings as typed values, not as text.
- [x] Text given with `--set` is turned into typed values once, when the command arrives.

Checked by:

- `check.sh` fails if `Request::method` uses `serde_json`.
- `check.sh` fails if the IPC server reads a command into a `serde_json::Value`.

## Step 10: The window sends commands without JSON

Today the window builds JSON in 2,330 places in 131 files. Each page or group of panels is a PR of its own. Until the last of these PRs, the bridge takes both typed commands and JSON.

- [x] The window builds each command as typed data, and the engine uses it as it is.
- [x] Command fields for tracks, subtitle tracks, timelines and compound clips hold either an id or a name. The window always sends ids, which the engine uses directly. Only names are looked up. A track that does not exist yet still uses its slot.
- [x] Real track and subtitle track ids stay everywhere, including in saved undo history. In JSON they look like `"tr5"` and `"st2"`, alongside names like `"V1"` and `"S1"`. Copy as Command and `history.get` show ids; labels, errors and answers still show names.
- [x] The bridge no longer takes a command name and JSON.
- [x] The checks that run while a command is read from JSON, such as too large numbers, also cover typed commands where they are needed.

Checked by:

- The number of `json!` in the window goes down with each of these PRs.
- After the last one, `check.sh` fails if the bridge's `request` takes a `serde_json::Value`. JSON that is not a command stays in the window until steps 13, 18 and 27.
- After the last one, `check.sh` fails if typed commands from the window name existing tracks as text instead of `TrackId` or `SubtitleTrackId`. `TrackSlot` and `SubtitleSlot` stay only for new or relative slots.

## Step 11: One interop edge

Today OTIO code is in `vidcut-core` and `vidcut-project`, OTIO bundles are in `vidcut-engine`, and the subtitle formats are in `vidcut-project`.

- [x] Reading and writing OTIO files, OTIO bundles and subtitle files happens in one crate, the interop edge.
- [x] An edit gives and gets a still side file as typed data. The interop edge reads and writes the JSON.
- [x] Value checks that OTIO import takes from `vidcut-edit` move to the data model. Those are `ops::NewMarker`, `values`, `ops::subtitles::within`, `ops::picture::checked` and `ops::titles::checked`.
- [x] Cue text styling, language codes (`three_letter`) and WebVTT position settings (`vtt::settings`) stay in the data model. The export uses them too.
- [x] The window asks the engine for the contents of a subtitle file.
- [x] LUT files and fonts are read by the media part. Drawing gets their contents, plus file sizes and times, and reads no files.
- [x] The LUT folder list (`LutList::read`) and `cube::stamp` stay in the data model until step 14. The disk cache in `light.rs` stays until step 19.
- [x] Apart from that, this step only moves code.

Checked by:

- The crate rules in `check.sh`: only the engine may use the interop crate. Until step 14, `vidcut-core` may use it too.
- `check.sh` fails if the drawing crate uses `std::fs`.

## Step 12: Typed transitions, and closed data from other editors

Today every transition is stored as OTIO JSON, and its kind is read from that JSON. Clip effects, clip speeds, generators and compound clips also hold OTIO JSON from other editors.

The five places holding `Kept` are `Transition.otio` (`model/transitions.rs`), `Effects.list` (`model/track.rs`), `Speed.effect` (`model/clip.rs`), `Generator::Carried.reference` (`model/titles.rs`) and `Compound.kept_otio` (`model/track.rs`).

- [x] Dissolves, wipes, dips to color, pushes, slides, smooth cuts and audio crossfades are stored as typed data.
- [x] Typed values are what vidcut uses. Kept data holds only what vidcut does not know. When interop writes a file, it puts the typed values into the kept data.
- [x] Kept data holds the OTIO JSON as text and gives out nothing else. Only the interop edge opens it, so OTIO files still round-trip.
- [x] Edits still move and cut the keyframes in that data, as today. What they do is kept as typed values beside it, and the interop edge applies it when writing. Nothing more is built for effects that vidcut can't show.
- [x] Names and facts that the rest of vidcut needs are read once at import and kept beside the data. Those are the name of a transition and the names of kept clip effects. Also kept are the name of a kept generator and whether it is a clip with no media.
- [x] For a kept compound stack, three facts are read once at import and kept beside it. Those are whether it has clips, whether it is a timeline, and the Sequence IDs inside it.
- [x] For kept clip effects, what a cut and a join need to know about their fades is read once at import. It stays beside the data.
- [x] Sequence IDs keep their values. Only the helper that formats them moves out of the OTIO helper file. New compound clips, multicam clips and nested timelines make them without OTIO JSON.
- [x] No other part than the interop edge reads or writes OTIO, OTIO bundles or subtitle files.

Checked by:

- That no other part opens OTIO data is checked by reading.

## Step 13: Each command has one home and a typed answer

Today one command is spread over several very long functions. One does the edit, one writes the undo label, one answers questions and one prints the answer. Answers are JSON.

There are 507 commands in ten areas. The large ones are color 93, edit 76, window 63, picture 58, project 51 and timeline 50. The small ones are media 46, sound 37, export 19 and subtitles 14.

- [x] The answer of each command is a type beside its command.
- [x] Commands answered by the engine itself get typed answers too. Their code stays in the engine.
- [x] Typed answers carry `TrackId` and `SubtitleTrackId` instead of `"V1"`, `"A2"` or `"S1"` text. This includes `Span.track` saved with undo history, so the project file changes.
- [x] `TrackNames` sits beside the answer. It maps those track ids to their current names.
- [x] JSON for `--json` and MCP writes track names like `"V1"` and `"S1"`. It matches the JSON output from before.
- [x] JSON over the link to a running vidcut keeps track ids and sends `TrackNames` beside the answer. The command line reads both back as typed data.
- [x] Command-line printing formats track ids with `TrackNames`.
- [x] Each command that edits or reads the project has one function of its own in the editor, in the file of its area.
- [x] The undo label is made from the command, not from its JSON, and is in the same file.
- [x] The function that picks a command does nothing else.
- [x] The text that the command line prints is made from the answer's type, with one file for each area.
- [x] These are plain data too: playhead, placed clips, bin, copied items, warnings, LUTs, presets, dynamics presets, queues and progress reports.
- [x] The clipboard holds the copied clips themselves.
- [x] Until the last of these PRs, an answer is either typed or still JSON. The last PR removes that.

The step runs as eleven PRs in this order:

1. Plan updates (this section and the steps table).
2. Groundwork and subtitles. Plain data: warnings.
3. Export and sound. Plain data: queues, progress reports, dynamics presets.
4. Media. Plain data: bin.
5. Timeline. Plain data: placed clips.
6. Project. Plain data: presets, LUTs.
7. Picture.
8. Window. Plain data: playhead.
9. Edit. Plain data: placed clips, copied items (clips, cues, keyframes).
10. Color. Plain data: copied items (nodes, grades, windows).
11. Final cleanup and `check.sh` rules.

Checked by:

- After the last of these PRs, `check.sh` fails if `Response.result` is a `serde_json::Value`.
- `serde_json` is banned in the bridge crate.
- That the functions are in the right file is checked by reading.

A few answer fields still carry `serde_json::Value` for open-ended JSON shapes. Step 28 removes them when JSON leaves the core:

- `PlannedOutput.plan`: the full render plan JSON for `export.plan`.
- `JobReport.params` and `JobReport.result`: the job's command parameters and reply JSON.
- `GeneratorListRow.generator` and `PlacedClip.generator`: generator parameter objects.
- `EffectShown.values`: per-effect parameter maps.
- `ProjectAnswer::Get` and `ProjectAnswer::Schema`: raw project and JSON Schema documents.

## Step 14: An edit is only a calculation

Today the editor reaches outside it through two traits. `Env` has 53 calls in `vidcut-core/src/editor/env.rs`. `Sources` has 17 calls in `vidcut-project/src/sources.rs`. Together they are called on 150 non-test lines across `vidcut-core`, `vidcut-edit` and `vidcut-plan`.

They cover files, picture statistics, AI, transcripts, voices, PowerGrades, proxies and preferences. For slow ones, the engine prepares results before the real edit asks for them. It runs the edit on a copy of the project first, or measures what it expects the edit to need.

Current outside uses and dependencies:

- `vidcut-project` uses files in 8 source files, plus `Path::is_file` in `masks.rs` and `model/project.rs`.
- `vidcut-project` uses the clock in 4 files (`fingerprint.rs`, `playback.rs`'s `Instant` field, `time.rs`, `when.rs`). It uses threads in 1 file (`generators.rs`), and `vidcut-system` in 6 files.
- `vidcut-edit` uses files and `vidcut-system` in `ops/looks.rs` and `registers.rs`, and `Path::is_dir` in `ops/gallery.rs`.
- `vidcut-core/src/editor/env.rs` uses `std::fs` and `vidcut-system`. It searches folders, loads, saves and locks PowerGrades, copies stills, and checks or deletes proxy files. Default methods move to `vidcut-engine` in PRs 5 to 7.
- `vidcut-core`'s editor uses `vidcut-plan` on 48 non-test lines in 11 files, and `vidcut-interop` on 10 non-test lines in 5 files.

A few `vidcut-project` uses stay for later steps and are allowlisted by file and step number in `check.sh`:

- `voices.rs` and `luts.rs::dir` (Step 18).
- `plugins.rs` (Steps 18 and 24).
- `catalog.rs` and `masks.rs` (Step 19).
- `playback.rs`'s `Instant` field (Step 25; never reads a clock).

PR 2 has seven integration points outside `vidcut-project`:

- `vidcut-window/src/pool/import.rs` asks the engine for folders and sequences through `vidcut-bridge`.
- `vidcut-window/src/export/thumbnail_timeline.rs` calls `fingerprint::picture_look` and gets LUT stamps through `vidcut-bridge`.
- `vidcut-core/src/editor/env.rs` called `folder::read`, which moves to `vidcut-engine`'s `AvEnv`.
- `vidcut-plan` gets LUT stamps passed in instead of calling `cube::stamp`.
- `vidcut-plan` calls `Project::fonts()` in `render/clip.rs`, `render/plan.rs` and `render_cache.rs`. A font-existence check is passed in instead of calling `Path::is_file` in `vidcut-project`.
- `vidcut-commands/src/answer/stats.rs` takes `now_ms` as an argument.
- `vidcut-project/src/lookup/clip_filter.rs` takes `now_ms` instead of reading the clock. `thumbnail_timeline.rs` passes it in. `vidcut-edit/src/ops/clip_filter.rs` uses `vidcut_system::time::now_ms()` until PRs 4 to 7.

- [x] An edit gets the project, the command, the time, the settings it uses and the values that are already known.
- [x] It gives back the new project, the answer and the undo step.
- [x] If a value is missing, it says which one. The engine gets the value and runs the edit again. A batch of commands works the same way.
- [x] While the engine gets a missing value, other commands run as usual.
- [x] A paid service is never asked twice for one command. If the sound changed in the meantime, the command is refused, as today.
- [x] If the project was closed in the meantime, nothing changes and the command is refused, as today.
- [x] The editor does not use the drawing plan. The timing it needs is worked out in the data model. What must be measured, such as for ducking and reframing, comes to it as a value.
- [ ] What changed is worked out once, by comparing the project before and after. `store.rs` closes in Step 15 and `Delta::between` closes in Step 16. `vidcut-engine/src/live/playback.rs` closes in Step 20, when the project owner hands the change list to playback and the window snapshot.
- [x] What must hold after every edit is one list in one place.
- [x] An imported file is read by the engine through the interop edge, and the edit gets its contents.
- [ ] Files that a command makes for the user, such as subtitles, the Index or markers as PDF, come back as bytes. `vidcut-engine` still writes them through `write_file` (`env.rs:305`), not `vidcut-interop`.
  Step 19 closes this by banning safe writes outside storage, export, interop and BRAW side files.
- [x] The PowerGrade library and the registers are given to the edit and come back changed. The engine saves them.
- [x] The data model reads and writes no files. Reading folders and media files moves to the media part.
- [x] The editor and its undo history move from `vidcut-core` to `vidcut-edit`.

This step runs as 9 PRs:

- PR 1: Correct the plan (docs only).
- PR 2: `vidcut-project` uses no files, threads or clock. Reading folders and media files moves to `vidcut-media`. Add the `vidcut-project` half of the `check.sh` rule.
- PR 3: Timing the editor needs moves from `vidcut-plan` to the data model. Measured values come in as values.
- PR 4: One edit function and the missing-value round in the engine, with the first group of `Env` calls.
- PR 5 to 7: Remaining `Env` and `Sources` calls, grouped. Groups are files and imports; picture, sound and AI; transcripts and voices; PowerGrades, registers, proxies and preferences.
- `vidcut-edit/src/ops/looks.rs` file IO moves to `vidcut-engine`. Looks are passed into edits as values and returned changed, like PowerGrades and registers, until Step 18.
- PR 8: One list of changes and one list of what must hold.
- PR 9: Move the editor to `vidcut-edit` (move only). Ban `std::fs` and `vidcut-system` in all of `vidcut-edit` with no allowlist. Add the remaining `check.sh` rules, tick Step 14 checkboxes and set status to `done`.

Checked by:

- `check.sh` fails if the editor or the data model uses `std::fs`, `std::thread`, the system clock or `vidcut-system`.
- The crate rules: the editor uses only the data model, the settings and the commands, besides the helpers and the log.
- Each PR records what was run and observed for the missing-value round, batches and concurrent commands. It also covers single paid-service calls and refusal after sound changes or project close.
- The same commands give the same JSON and printed text, and existing tests keep their expected values.

## Step 15: One interface for the project file

Today `vidcut-core` has three source files that use `rusqlite`: `store.rs` (3,412 lines), `history.rs` (1,269 lines) and `live_file.rs` (523 lines), plus `lib.rs` (70 lines).

Methods that give or take `Editor` are `Store::load`, `load_project`, `transact`, `project_at` and `version_at`. `LiveFile` exposes `open`, `edit`, `read`, `refresh`, `saved` and `close`.

`vidcut-core` uses these items from `vidcut-edit`. Undo types are `Moved`, `Added`, `HistoryMeta`, `HistoryStore`, `History`, `Entry`, `Entries`, `EntryCache`, `Chain`, `Delta`, `HISTORY_CAP` and `HISTORY_ENTRIES_BYTES`.
It also uses `past::Past`, register types in `registers.rs`, `validate::violations` (`store.rs:1463`) and `ops::clip_filter::copy_rendered` (`store.rs:817`).

`Store::write` (`store.rs:924`) compares two projects itself. One save in `live_file.rs` can hold several edits.

`vidcut-core` holds 64 test files (25,846 lines). Six files use `Store`: `past_tests.rs`, `versions_tests.rs`, and five round-trip tests across `buses_tests.rs`, `clip_filter_tests.rs`, `editor_tests.rs` and `edit_tests/gallery.rs`.
The rest test `vidcut-edit`, `vidcut-plan`, `vidcut-interop`, `vidcut-project` and `vidcut-settings`.

`vidcut-core` is used by seven files in `vidcut-engine`: `queue.rs`, `registers.rs`, `session.rs`, `live/handle.rs`, `live/mod.rs`, `live/project.rs` and `live/tests.rs`.
It is also used by `crates/vidcut/src/mcp.rs`, three examples (`gui_speed.rs`, `gui_speed/edits.rs`, `player_load.rs`) and three file paths plus crate rules in `scripts/check.sh`.

- [ ] One interface saves and loads the project and its undo history.
- [ ] It gives and takes a project and undo steps, not an editor.
- [ ] It saves what the list of changes names. It does not compare projects itself.
- [ ] The types of an undo step and of a register are in the commands part, because storage saves them and may not use the editor.
- [x] The code that works out what changed is outside the editor too. `ProjectDiff` and `compare` are already in `vidcut-commands` (Step 14). `editor/diff.rs` and `editor/delta.rs` move there with `Entry` and `Delta` in PR 2 until Step 16 replaces JSON undo.
- [ ] Checking a loaded project stays with the editor.
- [ ] The save transaction is opened and finished inside the interface.
- [ ] The interface is its own crate, and no SQLite type shows outside it.
- [ ] What the file holds stays the same in this step.
- [ ] `vidcut-core` is empty and goes.

This step runs as 6 PRs:

- PR 1: Correct the plan (docs only).
- PR 2: Move undo step types, JSON undo diff/apply and register types to `vidcut-commands`.
- PR 3: Remove all `vidcut-edit` usage from `store.rs`, `history.rs` and `live_file.rs`. Move `vidcut-edit` to `[dev-dependencies]`.
- PR 4: Save precomputed `WriteSlice` diffs instead of comparing projects in `Store::write`.
- PR 5: Move `test_support.rs` and the non-storage test files out of `vidcut-core`.
- PR 6: Create `vidcut-storage`, delete `vidcut-core`, enforce the `rusqlite` ban in `check.sh` and mark Step 15 done.

Checked by:

- The crate rules in `check.sh`.
- `rusqlite` is banned in every other crate.
- PR 4 records a headless CLI multi-edit sequence (add media, append clips, edit audio layer clip, undo, redo, mark, reopen) compared with `master`.
- PR 6 records cross-version open, inspect and edit round-trips between `master` and Step 15, plus the inconsistent-file error message.

## Step 16: Undo without JSON

Today an undo step records each changed field, and a ripple is one entry that shifts many clips.

- [ ] An undo step holds what changed as typed data: the values before and after.
- [ ] Clips that moved by the same amount are one entry, as today. A ripple edit does not save each clip it moved.
- [ ] Undo and redo apply the changes directly.
- [ ] Saved steps are read only when needed, into the same limited cache as today.
- [ ] Media paths in saved steps stay relative to the project, as today.
- [ ] Debug builds still check that undo gives back the earlier project, by comparing typed data.
- [ ] Values are stored as MessagePack with field names. Formats without field names cannot read the data model back, because it leaves out fields that have their usual value.
- [ ] First, the whole data model is written and read once in this format, to see that nothing is lost.

Checked by:

- `check.sh` fails if the code for undo steps uses `serde_json`.
- A check writes the data model of a sample project in the new format, reads it back and compares.

## Step 17: The project file without JSON

- [ ] Each table keeps its main values in typed columns: numbers as numbers and ids as numbers.
- [ ] Each value is stored once, in a column or in the row's binary value, never in both.
- [ ] Nested settings, like a clip's grade, are one binary value in the row, in the format of step 16.
- [ ] Other programs no longer change the project file directly. Scripts use the command line.
- [ ] A vidcut with a window owns the project while it is open. Others send their commands to it, or are refused. This also goes for `--headless`.
- [ ] Without a window, a command owns the project only while it reads it, or makes and saves an edit. Others wait for their turn, up to 30 seconds as today.
- [ ] An export without a window reads the project once and then lets it go.
- [ ] The code that looks for changes made by others goes.
- [ ] If the owner crashes, the project can be opened again right away.

Checked by:

- `serde_json` is banned in the storage crate.
- `check.sh` fails if a table has a `data TEXT` column.

## Step 18: The app's own files in one place

Today each part of the app writes its own JSON files. They go through storage into two databases.

The app database holds what the user made and how the app was left:

- [ ] The attribute registers, the PowerGrade library and the known voices.
- [ ] The recent projects and the known projects.
- [ ] The size and position of each window, the viewer background, the folders, and the options of the pool, the mixer and the timeline.

The cache database can be deleted at any time:

- [ ] Which encoders and hardware decoders work on this computer.
- [ ] The list of audio plugins.
- [ ] The replies of speech services.
- [ ] The record of each cached video.

The rest:

- [ ] Several running vidcuts can use both databases at the same time.
- [ ] Apart from the log files, Reset vidcut removes and keeps the same things as today.
- [ ] The file of each running vidcut stays a small file of its own. `vidcut instances` still prints JSON.
- [ ] Preferences, presets, shortcut sets, dynamics presets, themes, looks and layouts stay files that people can edit or share. Storage reads and writes them.
- [ ] Storage notices when someone edits such a file, and tells the engine.
- [ ] The window never saves files. It gets its saved values when it starts, and sends changes through the bridge.
- [ ] Storage knows only the data model, the settings and the commands. The types of what it saves for the window, the engine and the export move into one of those three parts, not into storage. The options of the mixer, for example, move to the settings.
- [ ] The app gives the log its folder when vidcut starts.

Checked by:

- `check.sh` fails if code outside the storage crate and the start of the app calls `dirs::config()` or `dirs::state()`.
- `check.sh` fails if the settings crate uses `std::fs` or `vidcut-system`.

## Step 19: Cached files, proxies and AI models in one place

Today the cache folder has one helper with six kinds of files: thumbnails, waveforms, analysis, decoder tests, rendered video and masks. The helper gives out file paths, and many parts use it directly.

Playback writes proxies into a folder from the preferences, and the AI crate downloads models into a folder of its own.

- [ ] Storage owns the cache folder, the proxy folder and the AI model folder. No other part builds a path in them.
- [ ] Each kind of cached file has its own calls. A part gives and takes the data, such as the peaks of a waveform, not a path.
- [ ] Video that an encoder writes, such as rendered video and proxies, gets its place from storage. Storage records it when it is finished.
- [ ] The AI part downloads a model, and storage writes it. A model is opened from the place that storage gives.
- [ ] The size limit and the cleanup stay in one place, as today.
- [ ] Reset vidcut uses the same interface.

Checked by:

- `check.sh` fails if code outside the storage crate calls `dirs::cache()` or `dirs::models()`, or uses the cache helper.
- `check.sh` fails if code outside storage, the export, the interop edge and the writer of Blackmagic RAW side files uses the safe writing of `vidcut-system`.

## Step 20: Each piece of the running app's state has an owner

Today the whole state of the running app is one struct, `Live`, with 151 fields. Any of its code can change any of them.

| Owner in the engine | What it owns |
|---|---|
| Project | The open project, its undo history and saving |
| Workspace | Selection, playheads, marks in the source, viewer mode and clipboard |
| Playback | The players and what they play |
| Jobs | Running and waiting jobs, their progress, and who waits for them |
| Media facts | Thumbnails, waveforms, missing files and transcripts |
| Settings | Preferences, shortcuts, theme, layouts and LUT folders |
| Messages | Notices |

- [ ] Each owner is a module with private fields.
- [ ] An owner changes only its own state. It gives back what happened, and the engine passes that on to the others.
- [ ] The copy that the window shows is put together from what each owner gives.

Checked by:

- The compiler: the fields are private to their module.

## Step 21: One way to run a command

Today a command runs through one function of 2,059 lines when the window is open, and through another of 635 lines when it is not. Many commands are handled in both.

- [ ] The engine is the same with and without a window.
- [ ] Each command is handled in one place, in the file of its area.
- [ ] A command that needs the window says so when there is none, as today.
- [ ] If a running vidcut has the project open, the command line sends the command to it, as today.
- [ ] The log also names the part that did each piece of a command, and how long that piece took.

Checked by:

- `check.sh` fails if a command is handled in more than one engine file.

## Step 22: One way to run slow work

- [ ] Measuring, analysis, downloads, proxies, rendered video, finding audio plugins and exports are all jobs.
- [ ] A job gets its input as data when it starts, and gives its result as data when it ends. It never changes the project or the engine's state itself.
- [ ] Waiting, progress, cancel and the order of jobs work the same way for all of them.
- [ ] The log names the part that ran each job, and the command that started it.

Checked by:

- `check.sh` fails if the engine starts a thread outside the jobs module. Threads that must run all the time are listed in the check.

## Step 23: Settings are given, not read

- [ ] Only the engine's settings owner asks storage for preferences.
- [ ] Every other part gets the values it needs when it is called or started.
- [ ] A changed preference reaches the parts through the engine.
- [ ] Values that the whole process shares are removed, except for things that exist once.

Checked by:

- `check.sh` fails if preferences are loaded outside the settings owner.
- `check.sh` has a list of the shared changeable values that are allowed, and fails on a new one.

## Step 24: One renderer, and audio plugins of their own

Today the code that makes the picture and mixes the sound is inside the export code. The player uses it from there, and the export uses parts of the player.

- [ ] The renderer gives the finished picture and sound of a moment. It knows neither the player nor the export.
- [ ] Titles, subtitles, grades, retime, upscaling, scopes and reverb are done there.
- [ ] The viewer, stills, thumbnails of graded clips, rendered video and export all use it.
- [ ] The renderer owns no project or app state. Open decoders, reverb tails and running plugins can be rebuilt at any time.
- [ ] Only the renderer uses drawing.
- [ ] Audio plugins are a part of their own. It finds them, runs them in a process of its own and shows their windows.
- [ ] The renderer gives a plugin sound and gets sound back. A plugin's window belongs to the same running plugin that makes the sound.
- [ ] The media part does not know the drawing plan. It gets files, times and sizes.

Checked by:

- The crate rules in `check.sh`.

## Step 25: Player, export and analysis are separate parts

- [ ] The player keeps time, plays the sound and shows the pictures.
- [ ] The export makes videos, sound, stills, proxies and rendered video. It knows nothing of the player.
- [ ] Masks, tracking, stabilization, loudness, waveforms, transcripts and voices are in the analysis part.
- [ ] The AI part only runs and downloads models, and talks to speech services. The engine, the analysis and the renderer decide when.
- [ ] Each part says in a small interface of its own what it needs kept, and the engine connects it to storage.

Checked by:

- The crate rules in `check.sh`.

## Step 26: No panel uses another panel

Today the window's pages and panels use each other in circles.

- [ ] The window has four layers: the frame with its menus, the pages, the panels and the controls. Each uses only the layers below it.
- [ ] A panel gets the engine's copy to show, has its own private state, and sends commands. It does not see other panels.
- [ ] What two panels both need is a control, or a value that their page gives them.
- [ ] Calculations on the project are in the data model, not in panels.
- [ ] Dialogs and shortcuts are opened by the frame.
- [ ] The window starts no threads. Slow work is a job in the engine.

Checked by:

- `check.sh` fails if a file of one panel names another panel, or if a layer names one above it.
- `check.sh` fails if the window uses `std::thread` or `vidcut-system`.

## Step 27: The last JSON inside the app goes

- [ ] Rippling a grade to other clips compares the node settings directly.
- [ ] The name of a normalize mode is read directly.
- [ ] The preferences dialog keeps the preferences as they are.
- [ ] Copying clips or subtitles puts a short plain text on the system clipboard, not JSON. Scripts get the copied clips from `edit.copy`.
- [ ] The pictures of titles and looks in the library are told apart without JSON.
- [ ] Thumbnails of graded clips and the mask cache tell clips apart without the clip's JSON.
- [ ] The render cache and the decoder make their keys without JSON.
- [ ] vidcut and its audio plugin process talk in binary.
- [ ] Cached transcripts and voice data are binary, and the keys for loudness, speech and voices are made without JSON.

Checked by:

- `check.sh` lists the files this step changes, and fails if `serde_json` appears in them.
- `check.sh` fails if `json!` appears in the window outside tests.

## Step 28: One JSON edge, and checks that keep the architecture

- [ ] The JSON edge is its own crate. It reads commands, reads and writes answers, and gives the schema.
- [ ] The text of `--set` is read there.
- [ ] The link to a running vidcut is in the app and uses the JSON edge. The engine knows no JSON.
- [ ] The code that reads and writes Blackmagic RAW side files moves from the data model to the media crate, beside the BRAW decoder.
- [ ] What a part shows but no other part uses is made private.
- [ ] The sections from "Goal" to "Rules of the architecture" become `docs/architecture.md`, and `AGENTS.md` points to it.

Checked by:

- `check.sh` fails if `serde_json` is used outside the JSON edge and the interop edge. The only exceptions are the three formats in rule 10 of the architecture.
- `check.sh` allows each crate only the parts that the table in `docs/architecture.md` lists for it.

## Step 29: Cleanup

Once each part has one job, code that is unused or exists twice is easier to find.

- [ ] Code that nothing uses goes.
- [ ] Code that does the same job in two places becomes one.
- [ ] Every part is looked through. The window comes first, because it is the largest.
- [ ] vidcut works the same as before.
- [ ] Fewer lines are welcome, but they are not a goal.
- [ ] The list of steps goes from the document.

No program can check this. Each PR says what it removed and how that was checked.

## Speed work after this plan

- An edit adds its step to the undo list without copying the list.
- The selection keeps each id once, and is rebuilt only when a selected item is deleted.
- After an edit, the window gets the project without a copy, unless a mask changed.
- The timeline names its parts without building text.
- The jump to the start of a long history is timed again. If it is slow, the history keeps a full copy of the project every so many steps.
