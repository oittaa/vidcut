# Architecture

## Goal

- Each part of vidcut has one task, and it is clear which part contains a defect.
- vidcut keeps each fact in one location. It does not store a value that it can calculate from that fact.
- Each item of the app's state has one owner. Only the owner changes that item.
- A command runs the same from the window, the command line, scripts and MCP.
- An edit is only a calculation. It does not wait, read files or call AI.
- One part saves all the data that vidcut keeps.
- vidcut uses JSON only for the command line, scripts and MCP, and where an external format or service makes it necessary.
- Files that users edit or give to other users stay text. vidcut saves all other data as binary.

## The parts

A part can use only the parts in its last column. "Data" is the data model, and "plan" is the drawing plan. All parts but the speech library can also use the helpers and the log. The helpers and the log use no parts.

| Part | Crate | Its task | Can use |
|---|---|---|---|
| Log | `vidcut-log` | Log lines with levels, and the locations that get them | none |
| Helpers | `vidcut-base` | Caches with a limit, and errors. It only calculates | none |
| System | `vidcut-system` | Threads. It also writes files safely | only the helpers and the log |
| Data model | `vidcut-project` | Timelines, clips, grades, ids and times, and calculations on them | only the helpers and the log |
| Settings | `vidcut-settings` | The contents of preferences, shortcuts, presets, themes and layouts, and their text formats | data |
| Commands | `vidcut-commands` | Each command and its answer, undo steps and registers | data, settings, plan |
| Drawing plan | `vidcut-plan` | The items that the user sees and hears at each moment | data |
| Editor | `vidcut-edit` | How a command changes a project, and undo | data, settings, commands |
| Interop edge | `vidcut-interop` | OTIO files, subtitle files, still side files and lists that vidcut makes for the user | system, data |
| Storage | `vidcut-storage` | The project file, the files of the app, cached files, proxies and AI models | system, data, settings, commands |
| Media | `vidcut-media` | FFmpeg, the graphics card and sound devices. It reads media files, LUTs and fonts | system, data |
| Audio plugins | `vidcut-plugins` | It finds audio plugins, runs them in a dedicated process and shows their windows | system, data |
| Speech library | `transcribe-cpp-sys` | The C++ library that changes speech to text | none |
| AI | `vidcut-ai` | It runs and downloads AI models, and uses speech services | system, data, media, speech library |
| Drawing | `vidcut-draw` | It draws layers, titles and grades on the graphics card | system, data, plan, media |
| Renderer | `vidcut-render` | The completed picture and sound of a moment, thumbnails and scopes | system, data, plan, media, audio plugins, AI, drawing |
| Player | `vidcut-play` | It plays the picture and sound of the renderer at the correct time, and hears an audio input | system, data, plan, media, renderer |
| Export | `vidcut-export` | It makes videos, sound, stills, proxies and rendered video, and the file of a voice-over | system, data, plan, media, renderer |
| Analysis | `vidcut-analysis` | Masks, tracking, stabilization, loudness, waveforms, transcripts and voices | system, data, plan, media, AI, renderer |
| Bridge | `vidcut-bridge` | All that the window sees of the engine | data, settings, commands |
| Engine | `vidcut-engine` | The app in operation: it runs commands and jobs, and connects the parts | system, data, settings, commands, plan, editor, interop, storage, media, audio plugins, AI, renderer, player, export, analysis, bridge |
| Window | `vidcut-window` | Pages and panels | data, settings, commands, bridge |
| JSON edge | `vidcut-json` | It changes commands and answers to JSON and from JSON, and gives the schema | data, settings, commands |
| App | `vidcut` | The command line, MCP and the link to a vidcut process. It starts the window and the engine | system, data, settings, commands, storage, bridge, engine, window, JSON edge |

### The parts that do something

An arrow shows that a part uses a different part. The diagrams that follow show the parts that other parts use for data, calculations, files and threads.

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

The window does not use the engine. Its calls go to the bridge, and the engine gives the answers.

### The items that are external to vidcut

Only one part of vidcut uses each external item.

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

### The parts that each part knows

An arrow from a box applies to each part in that box.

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
  CO --> PN
  CO --> DA
  SE --> DA
  PN --> DA
```

### The parts that almost all parts use

```mermaid
flowchart TD
  ALL([Every other part, except the speech library]) --> HE[Helpers]
  ALL --> LO[Log]
  SYS([App, engine, storage, interop edge, media, audio plugins, AI, drawing, renderer, player, export and analysis]) --> SY[System]
  SY --> HE
  SY --> LO
```

### In the engine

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

### In the window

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

1. The window or the JSON edge sends a command as typed data.
2. The engine gives the command to the part that does it.
3. An edit gets the project, the command and the values that are necessary for it. It gives back the new project, the answer and the undo step.
4. If an edit must have a value that is not known, it stops and tells which value. An example is the loudness of a clip. The engine gets the value with a job and runs the edit again.
5. vidcut calculates the list of changes one time: it compares the project before the edit with the project after it. Checks, undo, the save operation, caches and the window all use that one list.
6. The engine saves the result through storage, and tells the changes to the player and the window.
7. The answer goes back as typed data. Only the JSON edge makes JSON from it.

## How a picture goes to the screen

1. The drawing plan tells which items the user sees at a moment.
2. The renderer gets the frames from the media part, and drawing puts them together on the graphics card.
3. The player controls when the window shows the picture.
4. The window gets the completed picture through the bridge and shows it. The picture stays on the graphics card.

An export does steps 1 and 2 the same. Then it writes the picture to a file.

## Rules of the architecture

1. A part uses only the parts that the section "The parts" permits for it. `check.sh` gives an error if it uses a different part.
2. A part shows only the code that other parts use. All its other code is private.
3. The helpers, the data model, the settings, the commands, the drawing plan and the editor only calculate. They use no files, no threads and no clock.
4. Only storage, the export and the interop edge write files. The media part writes Blackmagic RAW side files, and the log writes the log files. The app writes the small file of each running vidcut process.
5. The renderer, the player, the export and the analysis do not know storage. If one of them must keep data, it has a small dedicated interface for that data. The engine connects that interface to storage.
6. A part gets the settings that it uses. No part below the engine reads them.
7. A value that all of the process uses is permitted only if the process has only one item of that type. Examples are the graphics card, FFmpeg, the log and loaded AI models.
8. The viewer, stills and export get their pictures from the same renderer. Differences, for example a smaller size or a proxy, are settings that they give to the renderer.
9. The renderer is not the owner of project state or app state. It can always make again the data that it keeps between moments.
10. Three JSON formats stay in the parts that read them: speech services, the headers of AI model files, and Blackmagic RAW side files.
11. Code sends an error to its caller or logs it. Code discards an error only when this has no bad effect.
12. A project has one owner at a time, and only the owner writes to its file. A vidcut with a window is the owner while it has the project open. Without a window, a command is the owner only while it reads the project, or makes and saves an edit.

## Rules for each PR

- Move code in one commit or PR, and change its operation in a different commit or PR.
- The same commands give the same JSON answers before and after a PR. The PR shows each difference in a list.
- A PR that sets a rule for subsequent code adds a check for that rule to `check.sh`. Examples are which part can use which part, and where code can use JSON. Do not add a check that gives an error only for the name of removed code.
- When a PR changes how vidcut operates, a review does not stop it for a difference that a user cannot see or hear. But a review stops it for a defect that can break a project.
