# The running GUI

- With a window open, the UI thread draws egui and turns gestures into requests.
- The `vidcut-session` thread is the live core. It owns the open project, the viewer's player and all that the viewer shows.
- The UI never waits for the core. It sends messages and reads the latest snapshot.
- [requests](requests.md) has the routing and the editor. [playback](playback.md) has the player and the viewer's drawing. [threads](threads.md) has the priorities.

The core and the threads around it:

```mermaid
flowchart LR
  UI["main thread<br>eframe App, Workspace"]
  S["vidcut-session<br>Live::run"]
  ASK["vidcut-ask<br>Ask::send"]
  IPC["vidcut-ipc<br>accepts clients"]
  CONN["vidcut-ipc-conn<br>one per connection"]
  STEP["vidcut-task, vidcut-make,<br>vidcut-measure"]
  JOB["vidcut-j1, vidcut-j2, …<br>export, proxy or transcription jobs"]
  WORK["vidcut-worker-N<br>pool thumbnails, waveforms"]
  MISS["vidcut-missing-media"]
  WATCH["notify callbacks, vidcut-look<br>project, preferences, themes, OS look, Omarchy"]
  TILES["vidcut-tiles-N<br>timeline tiles"]

  UI -->|"Msg::Request"| S
  S -->|"Snapshot, request_repaint"| UI
  S -->|"UiTask in Port"| UI
  UI -->|"spawns"| ASK
  ASK -->|"Msg::Request with a Reply"| S
  IPC -->|"spawns"| CONN
  CONN -->|"Msg::Request with a Reply"| S
  S -->|"ReplyEvent"| CONN
  S -->|"spawns per Step"| STEP
  STEP -->|"Msg::TaskDone, Made, Measured"| S
  S -->|"its turn: gate channel"| JOB
  JOB -->|"Msg::JobPlanned, JobProgress, JobDone"| S
  S -->|"Workers::run"| WORK
  WORK -->|"Msg::Thumbs, Waveform"| S
  MISS -->|"Msg::Missing"| S
  WATCH -->|"Msg::FileChanged, PreferencesChanged"| S
  UI -->|"queue: Mutex, Condvar"| TILES
  TILES -->|"pictures: mpsc"| UI
```

The viewer and the players:

```mermaid
flowchart LR
  S["vidcut-session<br>live::player::Player"]
  UI["main thread<br>App::ui, Viewer::sync"]
  V["vidcut-viewer<br>Screen::draw"]
  subgraph engine ["engine: vidcut_av::player::Player"]
    PV["vidcut-play-video<br>decodes pictures"]
    PA["vidcut-play-audio<br>mixes into the Ring"]
    AO["vidcut-audio-out<br>holds the cpal stream"]
  end
  CELLS["two-up engines<br>vidcut-play-video, -audio, -windows"]

  S -->|"set_plan, seek, play"| engine
  PV -->|"on_picture: Msg::Picture"| S
  PV -.->|"on_picture calls notify, then ViewerHandle::wake"| V
  S -->|"Renderer::attach, present, capture_viewer (Condvar)"| V
  V -->|"Msg::Presented, Msg::Captured"| S
  V -->|"Player::present(now)"| engine
  PA -->|"Ring, pulled by the cpal callback"| AO
  V -->|"Gate::pass waits for a UI frame"| UI
  V -->|"target texture, request_repaint"| UI
  UI -->|"Cells::show, follow"| CELLS
  CELLS -->|"on_picture: request_repaint"| UI
```

## The UI thread

- `gui::run` runs eframe with `App` on the main thread.
- `App::new` starts the viewer thread, the core (`live::start`) with `Port` as its `Renderer`, and the IPC server.
- In each frame, `App::logic` runs the `UiTask`s that the core queued in `Port`: captures, window and GUI changes, trims, quit.
- `App::ui` takes the viewer's target (`Viewer::sync`) and calls `Workspace::ui`, which reads `Handle::snapshot` once and draws from it.
- Both hold the `Gate` open for the viewer's GPU submissions. After each frame, the UI leaves its `GuiState` in `Port`.

Redraws:

- The window presents with vsync (`PresentMode::AutoVsync`). It redraws on demand: input, a new snapshot, a new viewer picture.
- While the timeline plays, its playhead moves between whole frames. With Fixed Playhead, the strip under the playhead does too.
  - The engine gives the fraction of the frame on the audio clock, and the rate (`Status::glide`). The snapshot carries it (`PlayerSnap::glide`).
  - `Workspace::glided_playhead` runs it on to the moment of drawing.
  - `Workspace::glide_repaint` asks for the next redraw when the timeline moves a physical pixel. It does not ask while the window is minimized or covered.
- Why: in whole frames, the timeline jumps a frame's width at a time. Vsync puts each redraw on a refresh, so the steps are even.
- When playback stops, nothing redraws on its own. The Smart Indicator is the exception (`smart::Idle`):
  - After a time without input, it bobs. Then its edit flashes.
  - It asks for redraws only while it moves. It asks for none while the window is minimized or covered.

Requests:

- A gesture is one request. `Workspace::send` calls `Handle::request`: a `Msg::Request` with `Origin::Gui` and no reply. A failure comes back as a notice.
- Where the UI needs the answer (presets, export plans, preferences), `Ask::send` calls `Handle::call` on a `vidcut-ask` thread. It leaves the result in a slot.
- Where the UI needs to know that its edit went in, `Handle::request_answered` sends the request from the UI thread and gives an `Answer`. Why: the request keeps its place among the other gestures.

Looks:

- The Subtitle Track and Title sections of the Inspector share their style rows (`TextFields`) and one look picker (`Workspace::look_picker`, `Picker`).
- The GUI reads the looks itself (`Looks`, `looks::all`), again after a short time and after a save or a delete.
- A pick of a look fills the fields of the section. Save as Look… and Delete send `looks.save` and `looks.delete`.
- Apply Look on a track (`track.set`), Create Subtitles from Audio (`subtitles.transcribe`) and the Titles tab (`titles.add`) send the name of the look.

Ducking:

- `Workspace::ducking_controls` puts Ducking, its sources and its Amount on each strip of the Mixer.
- Each change is one `track.set` with `duck`, thus one undo step. The Amount goes when its drag ends.
- Advanced opens the Ducking window (`Workspace::ducking_windows`). Apply sends its values in one `track.set`.
- The graph of that window sends `analyze.ducking` with the values of the window (`Workspace::ask_graph`). It asks again when the values or the project change, or when the playhead leaves the frames that it has.
- Alt+D turns ducking on or off for the track of the selected clip (`Workspace::toggle_duck`).
- Before a change that needs the speech detector, the GUI asks to download it (`Workspace::duck`).

Dialogue Leveler of a track:

- `Workspace::leveler_controls` puts the FX row with the slot "Dial Lev" on each strip of the Mixer. A track of more than two channels has no slot.
- The dot of the slot sends `track.set` with `dialogue_leveler` and `on`. Controls opens the window (`Workspace::track_leveler_window`).
- `Workspace::audio_track_inspector` shows the audio track controls and the track Dialogue Leveler section in the Inspector. `Workspace::inspect_audio_track` switches between Track mode and Clip mode.
- Volume, Mute and Pan in `Workspace::audio_track_inspector` read active track automation and write to `Recorder` during recording passes.
- Each change in the window or the Inspector is one `track.set`, thus one undo step. Output Gain goes when its drag ends.

Buses:

- The Audio menu opens the Bus Format window (`Workspace::bus_format_window`). It shows the buses of the project as they are now.
  - Each change sends one request at once: `bus.add`, `bus.remove`, or `bus.set` with a name, a format or a color. Thus each change is one undo step.
  - `BusFormat` tracks multi-row selection (`select_bus_row`), the name that is typed, and the in-use removal prompt. OK closes the window.
  - `remove_command` and `duplicate_command` batch multi-row actions with `apply`. Removing an in-use bus (`bus_in_use`) opens a modal guarded by `BusFormat::asking` in `Workspace::asking`.
- `Workspace::bus_assign_window` draws the Bus Assign window (`BusAssign`) in List or Icon view.
  - It sends `track.set`, `bus.set`, `send.add` and `send.remove`, and batches Assign All and Unassign All with `apply`.
  - `Workspace::audio_header_outputs` and `Workspace::audio_header_bus_menu` put Bus Outputs and Bus Assign on Audio page track headers.
- `Workspace::bus_sends_window` draws the Bus Sends window (`BusSendsUi`) for one audio track or bus (`SendOwner`).
  - `Workspace::strip_sends_row` opens it on click, lists the buses in `Workspace::send_menu`, and creates shared sends from Ctrl+Click picks in the plus menu.
  - Each send button shows `BusSend::strip_label`, level (`send_button_text`) and primary bus tint (`bus_accent`).
- `Workspace::vca_assign_window` draws the VCA Assign window (`VcaAssign`) for VCA 1 to 128 in List or Icon view, with `unassign_all_vca_commands`.
- `Workspace::vca_tracks_panel` draws the timeline track rows for VCAs on the Audio page (`VcaTracksUi`), with fader, S, M, Arm and automation lanes.
- `MixerOptions` persists the Mixer VCA row toggle (`gui.mixer`). `vca_assign_targets` and `vca_assign_command` handle plain, Alt and Ctrl+Alt picks in one undo step.
- `select_strip` tracks Mixer strip selection for `Copied::paste_selected_request` and Alt VCA assignment. `CopiedEffect` backs Options Copy and Paste across effect windows.
- `Workspace::monitor_menu` puts the monitor label in the toolbar of the timeline on the Audio page. Its menu sends `timeline.set` with `monitor`.
- `Workspace::bus_strip` puts a strip for each bus at the right of the Mixer. It has the color header (`ops::bus_color`), the fader, the mute, Bus Outputs, VCA and Bus Sends.
  - A bus with outputs or sends also has the pan bar of a track strip. `PanOf` holds the pan of a track or a bus for the bar and the Pan window.
- Each fader and each meter of the Mixer gets the height that the rows under it leave (`mixer_panel`).
  - Each strip measures its rows under the fader. `Mixer` keeps the tallest of them, and all faders end on one line.
  - The rows stop above the horizontal scrollbar. Thus the bar does not cover the last row.
  - When the tallest changes, egui lays out the frame again (`request_discard`). Thus wrapped rows of outputs or sends do not overflow.
  - A fader is at least `BARS_LEAST` tall. In a panel that is too low, the Mixer scrolls.
- A strip of a track and a strip of a bus share the fader (`Fader`). The fader sends `mixer.preview` while it moves, and `track.set` or `bus.set` when it stops.
- The handle of the fader has a click and drag area of its own over the slider. A drag of it moves the level from where it was, and a double-click sets 0 dB.
- `Workspace::outputs_row` shows the outputs of a strip. Its plus menu sends `track.set` or `bus.set` with `outputs`, one bus more or less.
- The Export page has a row for each Output Track (`output_track`). When `AudioSettings::loudness` is on, each row also shows a Normalize box.

Solo:

- `solo_look` draws the Solo button of a Mixer strip and of the header of an audio track. It is green with `solo`, and blue with `solo_safe`.
  - `Workspace::solo_button` puts it in the headers of the Edit page and of the Audio page.
- `Workspace::solo_clicked` handles a click on it. Ctrl+Shift+click sends `track.set` with `solo_safe`. A click sends `solo` with `exclusive`.
  - `exclusive` is the Exclusive Solo switch of the Mixer menu. It is in the timeline `Options`, and it stays between runs.
- `ops::set_track` takes the solo off the other tracks for `exclusive`. Thus the change is one undo step.
- `Track::in_mix` hears a Solo Safe track while other tracks are soloed. The playback, the export and the meters use it.

Loudness meter:

- `Workspace::loudness_meter` draws the loudness meter at the right of the Mix strip. It reads `Snapshot::loudness` each frame ([playback](playback.md#sound)).
- The meter shows LU from the `target_loudness` of the project, or LUFS with `Snapshot::loudness_absolute`. Its bars span the `loudness_scale` of the project.
- Start, Pause and Resume send `loudness.set` with `running`. Reset sends `loudness.reset`. Absolute Scale sends `loudness.set` with `absolute`.

AI models:

- Before a change that makes the timeline use an AI model that this computer does not have, the GUI asks to download it (`Workspace::send_asking`).
- `editor::models_after` applies the change to a copy of the project. It gives the models that the timeline uses only after the change.
- The change then goes with `download`. The core downloads the models in a `Measure` step before the change (`fetches`).

## The core

- `live::start` runs `Live::run` on `vidcut-session`.
- Each input reaches the core as a `Msg` on one channel.
- `Handle` is cheap to clone. It holds the sender and the latest snapshot.

Each pass:

1. `Live::tick`: a due timeline reload, a due present, the playhead while playing, the waits.
2. `Live::publish`: a new immutable `Snapshot` if anything changed, swapped into the mutex of the `Handle`. Then `notify` repaints the UI and wakes the viewer.
3. The answers of the pass go out, after the snapshot that shows them.
4. The core waits for messages, at most until the next timer.

**Why:**

- The project, the player and the selection change on one thread. Thus nothing locks them.
- The UI only reads finished snapshots.
- A client that looks right after its answer sees the result.

The snapshot:

- The `Snapshot` carries the project, players, selection, notices, waveforms, missing media and jobs. It also lists the media whose pool thumbnails are on disk.
- It also carries the timecode count (`TimecodeDisplay`) and the Timer 1 zeros (`Timer1Origin`) of this session.
- Each change of the project calls `Live::forget_removed`. The waveforms, the thumbnail list and the ducking measurements of removed media leave memory.
- The `Waveform` of a file is its first audio stream in the channels of the project. Its `sources` hold each audio stream in its own channels.
  - A stream that does not decode gives an empty source. The other streams still show.
  - The timeline draws a clip, and each lane of the Audio page, from `sources` (`paint::lanes`). The Mixer meters read them too.
  - Why: a clip can hold one channel of a stream, and a lane shows one channel.
- An undo that brings the media back makes them again.
- `Port` passes `Renderer::attach`, `Renderer::present` and `Renderer::capture_viewer` to the viewer thread, and the rest to the UI.

## Steps and waits

`Live::request` checks the expected project and `if_rev`, and starts media exports as jobs. Then `Live::dispatch` returns a `Step`:

| Step | Runs | Then |
|---|---|---|
| `Now` | here: edits (`Live::edit`), queries, play, pause | the answer |
| `Wait` | nothing: seeks, steps, screenshots and `jobs.wait` join the waits | `Live::tick` finds its `Until` met |
| `Task` | `vidcut-task`, at its `Work`: plans, frames, storyboards, analyses, project-less requests, UI answers | `Msg::TaskDone` |
| `Make` | `vidcut-make`: a project from an OpenTimelineIO file | `Msg::Made`; the core opens it |
| `Measure` | `vidcut-measure`, at job priority: measures for Ripple Delete Silence, Detect Scene Cuts, `motion.find`, Normalize Audio Levels and ducking; the picture of a still; model downloads; `.otioz` unpacking | `Msg::Measured`; the edit runs here |
| `Encode` | a job: proxies, transcriptions, word timings, Re-time to Speech | `Msg::Measured`; the edit uses the result |

Work off the core uses a copy of the project from the time that the request arrived.

`Until` names what a request waits for:

- `Shown`: a seek, step, load or switch is on screen at its frame. A seek elsewhere first fails it with CONFLICT. A wait that the GUI itself asked for only ends.
- `Settled`, then `Capture`: a viewer screenshot waits for the latest motion, then for the picture (`Msg::Captured`).
- `Job`: `jobs.wait`, until the job ends.

Each wait has a deadline, except an untimed `jobs.wait`.

## The open project

- `OpenProject` keeps `Store`, `Editor`, `FileId`, and the SQLite `data_version` from the last read or write.
- `OpenProject::reload` and `OpenProject::refresh` read again through `Store::reload_if_changed` when `FileId` or `data_version` changes.
  - On Unix, `FileId` is the device and the inode of the file. Thus a file that another file replaces reads again.
  - On Windows, `FileId` only tells that the file exists.
  - A new connection always reads again (`Store::live_conn`). Why: the `data_version` of one connection does not compare with that of another.
- `OpenProject::apply` runs mutations inside `Store::mutate_live`. History compaction (`Store::compact`) runs on `vidcut-history`.
- A `notify` watcher on the folder watches the project file, `-wal`, and `-journal`, and sends `Msg::FileChanged`.
- A write failure keeps the change in memory until the next edit or `OpenProject::close` (`OpenProject::save_left`). `OpenProject::close` then calls `Store::close`.
- The file is the source of truth. [requests](requests.md) tells about outside changes and undo.
- Each timeline keeps its playhead. When another timeline opens, `Live::switch_playhead` keeps the playhead of the one before, and seeks to the playhead of the new one.
  - `playheads` holds them by timeline id, for the open project only. It loses the ids of deleted timelines at each change.

## Jobs

- These requests are jobs:
  - `export.start` to a media file
  - each job that `render.start` renders ([export](export.md#the-guis-exports))
  - `proxy.generate`
  - `subtitles.transcribe`, `media.transcribe`, and `analyze.words` when it hears the timeline
  - `subtitles.retime` and `subtitles.time_words`
- A job is a `JobInfo` in the snapshot, a cancel flag and a thread (vidcut-j1, vidcut-j2, …).
- `jobs::Turns` lets one job run at a time. An export goes before the proxies and transcriptions that wait.
- A job waits at its gate channel for its turn. An export waits after its files are planned (`Msg::JobPlanned`). The other jobs wait before they start.
- A `background` request has its answer when the files are planned. Other requests have it when the job ends. The GUI's requests are `background`.
- Automatic proxies are the core's own `proxy.generate` (`Origin::Session`).
- An `apply` with a request that runs long (`runs_long`) runs first on a copy, on a thread. Then the core applies it. It takes what the copy measured and made. Both runs use the playhead of the request's start.
  - The copy runs every command of the batch with the full environment. Thus a command that writes a file also writes it during the copy.

Transcriptions:

- A transcription hears the timeline on a copy. A re-timing also measures its speech there.
- Then the edit adds the cues with `AvEnv::heard_only`. It takes what the job heard, and does not transcribe on the core's thread ([analysis](analysis.md#transcription)).
- If the sound of the timeline changed in the meantime, the edit fails with CONFLICT.
- While a job that hears speech waits or runs (`HEARS`), `Live::follow_budget` lowers the GPU budget of the kept pictures. The rest comes down to memory. Why: a speech model then has the GPU memory.
  - On Apple silicon, the budget stays.
- The budget of the preference comes back when the last such job ends.

Cancel:

- `jobs.cancel` sets the flag, and closes the gate of a waiting job. Thus the job wakes, cancelled.
- A client that disconnects sets the flag of its foreground job, but does not close the gate. Thus a waiting job waits for its turn, and then stops.

Notes and progress:

- The job thread installs a `vidcut_av::progress::Noting`, which turns each note of the engine into a `Msg::JobNote`.
- The notes tell the encoders that opened or failed, the colors, the source files and their decoders, the upscaling and the downloads.
- For a transcription, they also tell its model, device, language and speaker model, as each becomes known.
- The progress of a job carries the frames made and decoded on the GPU, and the copies between GPU and memory. Only a job that encodes has a frame rate.
- `JobDetails` collects the notes in the `JobInfo`. Thus `jobs.get` and the Jobs window show the same.

The bar and the Jobs button:

- The bar fills from `JobInfo::fraction` when the step counts its work: a download, an upload, listening, transcribing, frames, light measurement.
- Loading a model (`Stage::Loading`), a speaker pass (`Stage::Speakers`) and waiting for a reply (`Stage::Waiting`) have no fraction.
  - For these, the bar runs a light from end to end and shows the time elapsed, and `eta` is null. A terminal prints a spinner.
- The Jobs window never opens by itself.
- The Jobs button in the top bar counts the running jobs. It glows a moment when a job starts or ends. After a failure, it keeps the error color until Jobs opens.
- The details of a job copy as text, or as the `vidcut` command that runs it again.
- A finished job opens. A failed or cancelled job runs again as the same request.

## Missing media

- `MissingWatch` runs `vidcut-missing-media`. It looks at the paths of the pool media and of their proxies after each project change, and at a fixed interval.
  - Why a thread: a stalled network drive can hold a file check for long.
- It sends `Msg::Missing` when either set changes. The end of a proxy job makes it look again at once.
- Missing means absent, or a path from another system.
- The UI marks missing media in the pool and the timeline. It offers Relink Media (`media.relink`), and the viewer shows Media Offline ([spec §3](../spec/media-pool.md#3-media-pool-ch-34-pp-653675)).
- The clips of removed media (`Media::removed`) are offline in the same way. Their files are not watched.
  - The timeline paints them in the offline color.
  - The plan plays them with no sound, and their picture is Media Offline (`render::flatten`).
  - The timeline viewer shows that picture with no label on it. A source viewer shows their name (`offline_name`).
- The pool marks a lost proxy LOST PROXY.
- While proxies play, a proxy that is lost or back reloads the plans of the viewers. Thus they play the original or the proxy again.
- `Live::make_proxies` makes a lost proxy again when the automatic rules pick its media ([spec D41](../spec/media-pool.md#decisions)).

## IPC and the registry

- `App::new` calls `ipc::server::start` on `ipc::registry::socket_path`.
- Each JSON-RPC line goes to `Handle::call` with `Origin::Ipc`. Progress goes back as notifications.
- `Live::register` writes the entry of this GUI (pid, socket, open project) at start and at each project open. `Live::shutdown` removes it.
- The CLI and MCP find the GUI there ([requests](requests.md#routing)).

## The command log

- `Live::finish` ends each request. It adds a `LogEntry`, except for quiet requests: state queries, the GUI's lookups, dry runs, scrubbing, drags, search as typed.
- A `LogEntry` holds the origin, the method and params, a summary, success or error, the revision, and whether the project changed.
- The summary (`vidcut_core::describe::describe`) comes from the project before the edit runs.
- The log is capped. `gui.log` gives it to scripts.

## What the GUI computes itself

**Trims in progress.**

- The UI runs `vidcut_core::ops` on a clone of the snapshot's project. It does this to draw Dynamic Trim and its two-up frames (`dynamic_preview`), and to try a trim before it sends it.
- `Workspace::trim_sent` shows that copy until the revision of the core catches up (`Workspace::shown_project`).
- The timeline draws the playhead where the seek of a trim goes (`landing`), until the playhead moves. Why: a Dynamic Trim run that stops does not scroll back.
- Meanwhile, Space, Up/Down, ruler drags and swipes start from the playhead as drawn (`drawn_playhead`).

**The window.**

- `window.json` in the state folder keeps the window as each system keeps a window (`Window::watch`). Windows keeps the placement, macOS the saved frame of AppKit, and Linux the size and the maximized state.
- The placement goes back in the first frame, while eframe still hides the window.
- The file is written only after the window changes and stays still, and when the GUI closes. Thus a reset that deletes the file stays done.
- `gui.window` sets the size, position (not on Wayland), maximized, minimized and fullscreen state of a running GUI.

**Separate windows.**

- The Transcription, Jobs, History, Keyboard Customization, Sync Clips, Keyframe Editor and Second Screen windows are system windows of their own (`dialog::separate_window`). They can go to another screen.
- They are immediate viewports of egui. Thus eframe draws them each time that it draws the main window.
  - Why: they use the state of the `Workspace`, which a deferred viewport cannot borrow.
- A window opens without the keyboard focus. With no kept place, it opens at the center of the main window.
- On Windows, `Tool::watch` finds the window by its title among the windows of the UI thread ([gotchas](../gotchas.md#wgpu-and-egui)).
- The main window then owns it. Thus it stays above the main window and has no taskbar button.
- `window-transcription.json`, `window-jobs.json`, `window-history.json`, `window-keys.json`, `window-sync-clips.json` and `window-keyframes.json` keep the windows as `window.json` keeps the main window.
  - Windows keeps the placement.
  - macOS and Linux keep the size, the maximized state, and the position that egui reports. Wayland reports no position.
- The keys that a separate window does not use go to the main window in the next frame (`dialog::take_forwarded_keys`). Thus the shortcuts work there too.
  - Held keys do not go. Thus K with J or L works only in the main window.

**The Audio page** ([spec §9.1](../spec/audio-page.md#91-audio-page-pp-37483753-37673772)).

- `audio_page_ui` draws the panels of the page. `AudioPage` holds the switches of its Mixer, meters, Media tab and Inspector.
  - While the page shows, `gui.show` and `gui.close` set these switches (`AudioPage::panel`). On the other pages, they act on the panels of those pages.
- The rows are the lower timeline of the Cut page, with no upper timeline (`timeline_panel`). Thus the clicks, the drags and the keys of the Cut page work on them.
  - `Rows::audio_page` gives a row to each audio track, from the top. Each sound clip is on its own row, with no band (`Bands`).
  - On these rows, a drag on the edge of a linked sound clip is a trim, not a J/L roll (`hit_clips`).
- `audio_headers` draws the headers. The fader value (`fader_field`) sends what the fader of the Mixer sends.
- `meter_row` draws the meters of the meter panel, and the loudness meter (`loudness_meter`) at their right.
  - In the Mixer, the loudness meter is as tall as the Mix strip (`master_strip`).
  - While the meter panel shows, `mixer_panel` leaves out the loudness meter. Thus the page shows it once.
  - The headers, the meter panel and the Mixer read their levels from `timeline_levels`.
  - They share one peak hold for each track.
- A resizable panel keeps the size that its content had in the frame before. Thus content that is larger than its panel makes the panel grow on each frame.
  - `loudness_meter` gets the height of the whole meter. It lays out its buttons from the bottom first, and gives the rest to the bars.
  - The buttons align to the bottom of their room. A row from the bottom up gets one control height and grows down past the bottom.
  - The label over each loudness bar counts in the height of that bar.
  - `viewer_meter` puts its mute button past the right edge of the meter. The button takes no space in the panel.
- The Export page and the Audio page hold the viewer on the timeline (`hold_timeline_viewer`). A switch to another page sets the earlier mode again (`free_viewer`).

**The Edit page** ([spec §2.1](../spec/layout.md#21-the-edit-page-pp-794795-810815-822823-1258-1260)).

- `edit_page_ui` draws the panels of the page. `EditPage` holds the switches of its Inspector, Source Viewer and Keyframes tab.
  - `EditPage::left` holds the one browser at the left: the Media Pool, the Effects Library or the Index (`EditLeft`). `EditPage::flip` gives the buttons of the top bar.
  - While the page shows, `gui.show` and `gui.close` set these switches (`EditPage::show`, `EditPage::close`). `EditPage::open` gives `gui.state`.
  - `Workspace::open_inspector` opens the Inspector of the page that shows.
- `EditPage::screens` gives the screens of the layout (`Screen`). `Workspace::edit_screen` draws one screen.
  - `EditPage::dual` and `EditPage::full_timeline` hold the Workspace menu. `Workspace::primary_display` holds the chosen monitor. `Workspace::set_screens` sets them for the menu and for `gui.workspace`.
  - `EditPage::visible` tells if a browser shows. With `EditPage::dual`, `EditPage::second` holds the switches of the browsers on the second screen (`Browsers`).
  - `Workspace::second_bar` draws the buttons of the second screen. `Workspace::edit_row` draws a row of panels. The last panel of a row fills the space, so the panels grow when one is off.
  - `screens::split` looks at the monitor of the main window. On a monitor more than twice as wide as it is high, the two screens are the two halves of the main window.
  - Else `Workspace::second_screen` draws the second screen in the Second Screen window. It also reads the files dropped on that window (`take_dropped`).
  - `screens::displays` lists the monitors with their names and places: the display configuration on Windows, and `NSScreen` on macOS.
  - Primary Display moves the main window to a monitor (`move_window`). When the Second Screen window is on that monitor, `swap_windows` swaps the places of the two windows.
  - Why: pointer events go only from the Second Screen window to the main window. Thus the main window always has the first screen.
- The window with the press of a drag gets all pointer events until the release. A drag from the Second Screen window ends in the main window by these steps:
  - `Workspace::hand_to_root` copies the moves and the release of the drag into the input of the next frame of the main window (`screens::take_pointer`, in `raw_input_hook`).
  - `screens::Map` changes a point of the Second Screen window into a point of the main window.
  - `hand_to_root` also changes the drop targets of the pool and the viewers, and the press of a new drag.
  - Why: `run_drag` runs with the timeline in the main window. It then sees one pointer and one set of targets.
- `Workspace::library_panel` draws the Effects Library. `EditPage::bin` holds the bin, and `EditPage::bins` shows or hides the bin list.
  - Each `Bin` has its parts. A bin with one part shows the browser of the Cut page tab.
  - The Toolbox shows its parts one under the other, in one scroll area. Each browser then draws with `flat` on, with no scroll area of its own (`cards_area`).
  - `transitions_cards`, `titles_cards`, `generators_cards` and `effect_cards` are the bodies of the Cut page tabs.
- `Workspace::index_panel` draws the Index, with the tab in `EditPage::index` (`IndexTab`). `IndexView` holds its state.
  - `edit_index::table` draws each tab. `Columns` holds the order, the width and the switch of each column.
  - The Edit Index gets its rows from `ops::index::rows`, as `timeline.index` does. `IndexView` keeps the rows of a revision in an `Lru` (`INDEX_ROWS_KEPT`).
  - The Edit Index highlights and scrolls to the row at the playhead, preferring `Project::shown_clip` outside Show Audio Track Items.
  - Saved `IndexColumnLayout` presets sync from `Snapshot` and send `index.layouts.save`, `index.layouts.use` and `index.layouts.delete`.
  - Export Edit Index sends `timeline.index` with `out` and the shown columns.
  - The Tracks tab sends `track.set`, `track.move` and `track.remove`.
  - The Markers tab reads `ops::index::marker_rows`, supports List and Thumbnails views, and sends `markers.set`, `markers.export` and `player.seek`.
- `edit_viewers` draws the viewer with the focus as the Cut page draws its viewer (`viewer_panel`).
  - `idle_viewer` draws the other viewer from a copy of the `Snapshot` with the mode of that viewer. Thus its controls show its own position and marks.
  - With `idle`, `viewer_body` sends no request and changes no state of the viewer with the focus. The picture is `Workspace::other_picture`.
  - A cover over the idle viewer is its last widget. Thus it takes each click and drag, and the controls under it do not act.
  - A press on the cover sends `viewer.set`. Why: the requests of the controls act on the viewer with the focus.
- `Workspace::implied_mark` gives the point that three marked points imply (`ops::implied::implied`). It reads the source clip of the Source Viewer, also while the timeline has the focus.
  - It gives no point outside the media or before frame 0. Go to In and Go to Out use `ops::implied::reached`, also with Show Preview Marks off. It moves such a point to the nearest frame.
  - `Workspace::preview_mark` gives it only with `preview_marks` on. `paint::ruler` and the scroll area of the Source Viewer draw it with `paint::preview_mark`.
  - A drag of a preview mark (`Gesture::PreviewMark`, `Drag::PreviewMark`) sends one mark request for the opposite point. `ops::implied::retimed` gives that point.
  - In the jog bar, the preview mark comes before an In or Out handle at the same distance. Without a set mark, a handle is at frame 0 or at the end of the media, where a preview mark often is.
  - `marks.get` with `media` gives the same point from `ops::implied::implied`.
- `Workspace::mark_split` and `Workspace::mark_split_menu` send split marks: the marks requests with `part`. They act only on the Edit page.
  - `paint::ruler` draws a line for each part on the Timeline Ruler. `split_line` draws them in the jog bar.
  - `Gesture::Mark` and `Drag::SourceMark` hold the `MarkPart` of a split mark. The half of the ruler or of the jog bar under the pointer gives the part.
- `audio_track_view` draws the Audio Track mode of the Source Viewer. `EditPage::audio_track` holds the mode, and `EditPage::audio_zoom` holds the zoom.
  - The mode is not a `ViewerMode`. The player keeps the source mode, and only the drawing changes. Why: the mode shows the sound of the same open clip.
  - The waveforms come from `Snapshot::waveforms`, as on the timeline.
- `offline_view` draws the Offline mode of the Source Viewer. `EditPage::offline` holds the mode, and `OfflineRefUi` holds the comparison state (`OfflineCompare`).
  - It decodes the timeline's linked offline reference frame (`Project::offline_ref_frame`) with `Cells` and `Screens`, synced to the timeline playhead during scrubbing and playback.
  - `Workspace::viewer_wipe_targets` passes `WipeSource::Frame` (`Workspace::offline_wipe_target`) to `Viewer::show_wipe` on the Edit page. `WipeStills` composites Wipe, Mix and Difference on the active or idle Timeline Viewer on the GPU.
  - `Workspace::offline_wipe_controls` handles horizontal drag on the Timeline Viewer for Wipe and Mix. `gui.offline_ref`, `gui.show` and `gui.close` script the mode.
- `viewer_body` keeps the picture area of the Timeline Viewer in `Workspace::overlay_area`. `edit_viewers` clears it on each frame.
- During a drag of a media item or a compound clip over that area, `edit_overlay` draws the edit items at its right side.
  - `overlay_item` gives the item under the pointer. On the rest of the picture, it gives Overwrite.
  - On release, `run_drag` calls `overlay_drop`. It sends the request of the item with `Workspace::edit_from`, as the edit buttons do.
  - Why: the edit then goes at the playhead with the source controls. The playhead moves to the end of the new clip, and a script sends the same request.
- The timeline is the lower timeline of the Cut page, with no upper timeline (`timeline_panel`, `upper_height`).
- The Cut page and the Edit page each keep their own clip selection (`PageClips`).
  - `set_page` calls `Workspace::keep_page_clips`. It keeps the clips of the page that closes, and sends `selection.set` with the clips of the page that opens.
  - A clip that is gone is left out. Another project clears both lists.

**The Effects page** ([spec §8.19](../spec/compositions.md#819-compositions-pp-1332-1385-1403-1420-21082111-2472-2480-2483-24902492-2500)).

- `EffectsPage` holds the page that shows, the selected nodes and the nodes of the two viewers of each clip (`viewed`). It also holds the state of the Node Editor and of a mask drag.
- The Node Editor is `node_editor::show`. The Color page uses it too.
  - A page gives it a `Graph`: the tiles, the wires and the selection. It keeps its pan, zoom and drags in a `NodeView`.
  - It gives back a `Done`: the picks, the moves, the drops of a link, the box and the clicks. Each page makes them into its own requests.
- `Workspace::effects_clip` finds the clip of the page: the topmost visible clip at the playhead that takes effects (`placing::topmost_by`, `takes_effects`). Thus it skips a generator and a title, as the Color page does.
- Each viewer renders that clip alone through `render::node_output` and `Cells::show_plan`, at the size of its own picture (`Workspace::one_viewer`).
  - Each viewer has its own cell and screen: 0 is the left viewer and 1 is the right viewer.
  - `Composition::cut_at` cuts the composition at the viewed node. A mask gets a white `Background` with the mask as its effect mask. A composition with no MediaOut node gets one.
  - `Workspace::viewers_now` gives the nodes of the viewers of the clip. `EffectsPage` keeps them for each clip in an `Lru` (`VIEWERS_KEPT`). A switch to another project clears them (`EffectsPage::switch_project`).
  - A clip with no entry shows its MediaOut node in the right viewer. A node that is gone leaves its viewer.
  - `gui.viewers` sets the viewers. The dots, the keys, View On and a drop of a node on a viewer send it.
  - `Tile::views` gives the dots of a node. `Done::viewed` is a click on a dot. `Done::flung` is a drop of a node on a viewer. The page gives the places of the viewers in the `Graph`.
  - The plan covers the whole source of the clip, at the frame rate of its file. Each frame of the plan is a frame of the file.
  - `composition::Frames` gives the frames of the composition: the first and the last frame of the source, the In and the Out.
  - The plan has no speed change of the clip. Its motion paths are on the frames of the file (`FileClock::file`).
- The playhead of the page is `Workspace::page_at`, a frame of the composition. Between the In and the Out, it is the frame at the timeline playhead (`Frames::at`).
  - In the head and the tail, `EffectsPage` keeps it (`Away`). The timeline playhead stays where it was.
  - Between the In and the Out, a frame of the file that no frame of the timeline shows is kept as `Away` too. The timeline playhead goes to the nearest frame (`Frames::time`).
  - Play in the head and the tail runs on the clock of the GUI, at the frame rate of the file, with no sound (`Run`).
  - At the In or the Out, `Workspace::page_tick` seeks the timeline there and plays it on.
  - A clip with a speed change plays on the clock of the GUI from the In to the Out too (`Run`). Thus each frame of the file shows at the frame rate of the file.
    - The timeline does not play. Thus there is no sound.
    - When play stops, the timeline playhead goes to the frame (`Workspace::page_go`).
  - Between the In and the Out of a clip with no speed change, the timeline plays. `player.bounds` holds it to the clip, with the Loop and the Ping Pong of the composition (`Workspace::sync_bounds`).
  - With Ping Pong, `Player::bounce` plays back from the edge where play stopped (`Wrap::PingPong`). The tick of the live thread calls it.
  - Each move and each play goes through `gui.page_time`. Thus a script and the GUI take one path.
- The Inspector of the page is `Workspace::node_inspector`. It shows each selected node with the rows of its tool.
  - The last node of `EffectsPage::nodes` is the active node. After a box select, `gui.nodes` with `active` false leaves no active node (`EffectsPage::loose`). The Inspector then shows only the header of each node.
  - A drag holds the value (`Inspector::held`) and sends one `comp.set` when it stops. `Workspace::node_preview` shows the held value until then.
  - Each value has its Keyframe button. It sends `comp.key` with the `value`.
  - The header of a locked node (`Node::locked`) shows its rows disabled. `comp.set` refuses a change of its values, and `comp.key` and `comp.reset` refuse the node.
    - A drag in the viewer does not take its handles or the boxes of its patterns.
    - The `motion` requests refuse a locked Tracker (`ops::motion::unlocked`).
  - An effect tool uses the rows of the effect sections. `effect_main` adds its rows to the one grid of the node, and `effect_folds` puts its folds below that grid.
  - A value of an effect tool has its Keyframe button also before its first keyframe (`knob_axis`).
  - A Text+ shows one shading element at a time. `EffectsPage::element` holds it, and `gui.nodes` with `element` sets it. A click on the row of elements sends that request.
- `Workspace::node_handles` draws the handles of each selected mask with `show_view_controls` on, of each selected Merge and of each selected Text+.
  - For a selected Background with Type Gradient, it draws Start and End (`Grip::Start`, `Grip::End`) and the line between them.
  - A drag of a handle changes a copy of the composition (`Held`). It sends one `comp.set` when it stops.
  - A drag of the ring adds the turn of the pointer about the center on each frame (`swept`). Thus the angle can go past 360. The line of a Merge (`Grip::Spoke`) does the same.
  - `merge_outline` gives the line around the foreground of a Merge, from the map that the render uses (`Merge::lookup`).
  - A press takes the nearest handle (`reach`). A press inside the center square is at no distance from it. On a tie, the first handle in the list wins.
  - `merge_spots` gives the handles of a Merge, with the center and the arrows before the line and the ring. Its center and its arrows (`Grip::Across`, `Grip::Up`) move the Center by the move of the pointer (`merge_moved`). A mask's center goes to the pointer.
  - A Center that follows a tracker pattern shows its handles. A drag of them moves nothing and sends nothing (`pinned`).
  - A Text+ has the handles of a Merge. `text_edge` also gives the box of a Text Box or the circle of a Circle (`TextEdge`).
    - `edge_spots` gives the point of each side, or of the circle, that is nearest to the pointer (`Grip::Side`, `Grip::Rim`). A corner wins near its point.
    - `text_sized` changes the Width and the Height by the move of the pointer in the turned box. A corner changes both in one `comp.set`.
    - `text_edge` gives no edge with Angle X or Y, or with Center Z and Perspective. Why: it draws the box in the plane of the picture.
- With a Text+ selected, a double-click in the viewer starts a `Typing::node` (`Workspace::text_plus_typing`).
  - It works as the `Typing` of a title, with these differences:
    - Each key is a step. Tab types a tab, and Esc does nothing.
    - A press anywhere in the viewer moves the caret. Only a press outside the viewer ends the edit.
    - A click whose press and release come in one frame also moves the caret (`Response::clicked`).
    - The caret does not blink. Brackets show the selected letters.
  - `burn::text_plus_letters` gives the box of each letter from the layout that the render uses (`arranged`).
    - Its key is an `Arrangement`: the `Lettering` of the text with a plain shading element.
    - It gives no letters for a Circle or a Path, for Angle X or Y, or for a level Transform that is not still. Why: each letter is a box in the plane of the picture.
  - `Workspace::typed_text_plus` puts the typed text in the page composition and in the Inspector. When the edit ends, each step goes as its own `comp.set`.
  - `gui.show` during an edit starts a new edit with the typed text. Why: the `comp.set` of the old edit is not in the project yet.
- A tool from the Effects Library goes in with `comp.add`. The new node then becomes the selection through `gui.nodes`.
  - The Select Tool window (`GuiPanel::SelectTool`) adds its tool in the same way. `found_tools` puts the names that start with the text first.
    - While the window is open, its Find box keeps the keyboard focus. `Workspace::asking` stops the keys of the page behind it.
    - The arrow keys scroll the list to the selected tool.
- On the page, the keys go to `Workspace::effects_keys`: play, stop, J, K, L, the steps of a frame and a second, and the jumps.
  - The keys of `Panel::Effects` work only on the page: Pass Through, Lock, Rename, Original Size and the keyframe steps of the active node.
  - They also jump to the ends of the source and of the clip.
  - A key of `Panel::Effects` wins over the same key of `Panel::App`. Thus Shift+Left goes to the start of the source, not one second back.
  - Delete, Copy, Cut, Paste and the selection keys act on the nodes there.
- The copied nodes are values in `EffectsPage`. Paste sends them in `comp.paste` as `copy`. Thus a node that changes after Copy pastes as it was.
  - With no active node, Paste sends the `place` of the last click on the empty Node Editor (`spot`). The menu of the empty Node Editor pastes at its place.
  - Paste in the menu of a node opens `replace_window`. Replace sends `comp.paste` with `replace`.
- A drag of a selected node moves all the selected nodes (`Moving`). The new places go as one `apply`.
- A drag from a knot, or from a half of a join, makes a `Linking`. The drop sends `comp.connect` for the new join, and parts the join that the drag took.
- Several edits of one key go as one `apply`. Thus one undo step takes them back.
- A connected mask has its handles in its box at the frame (`MaskBase::all`). It has no center handle. A drag works in that box (`MaskBase::own`).
- A right-click on the Center of a mask opens Connect To (`center_row`, `connect_menu`). It lists each Tracker and its patterns (`hooks`).
  - A connected Center shows the Tracker and the pattern. Follow Size is under it.
- The viewer draws the box of each pattern of a selected Tracker, with its name (`Workspace::pattern_handles`).
  - A drag of the cross in the middle moves the box of the path on that frame. A drag of an edge resizes the box from its middle (`Boxed`, `Edge`).
  - A `point` pattern has a handle at the top left of its box (`handle_of`). A drag of it moves the box, as the cross does.
  - The release sends one `comp.set` with the box and the `frame` of the playhead. The release of the handle also sends `pattern_handle`.
  - Each box is where `Pattern::shown_at` puts it on the frame. The cross is at Tracked Center (`Pattern::tracked_at`, `Marked`).
    - While `Pattern::leads`, the cross and the box can be at two places on each frame of the path. The drag of the cross changes the path.
    - Where the path has no box on the frame, the box follows a drag of the cross.
    - While `Pattern::leads`, the release of an edge also sends `pattern_handle`. Thus the box and the start of a track show the drag.
    - The dashed line to the offset point starts at the cross. On a pattern with no path, it starts at the own box.
    - Why: nodes follow the box of the path, or the own box, plus the offsets. A drag of the point moves the offsets from there.
  - A press on a box picks its pattern in the Inspector (`pattern_picked`).
  - A pattern with an offset has a dashed line to the point that masks follow.
  - Move Offsets in the transport row shows when a Tracker is selected (`EffectsPage::move_offsets`).
    - While it is on, each pattern shows its offset point, also with no offset. A press near the point takes it before the boxes.
    - The release sends one `comp.set` with `pattern_offset`.
- The viewer draws the path of each pattern of a selected Tracker (`Workspace::tracker_paths`).
  - A click on a tracked part of a path selects the path (`EffectsPage::path_pick`). A click on a gap does not. A click on nothing ends the selection. `gui.nodes` with `path` also selects it.
  - The selected path shows its tracked parts in red and its gaps in white. Its bends are squares. The frame point nearest to the pointer is a white dot.
  - Insert and Modify and Modify Only show in the transport row while a path is selected (`EffectsPage::path_tool`). Shift+I and Shift+M pick them then.
  - A drag of a bend moves it. A drag on a tracked part moves the nearest frame (`Bending`).
  - With Insert and Modify, a click or a drag on a gap adds a bend there. A drag near a sample at the end of a gap moves that sample.
  - A click on a bend or on a frame point inside a tracked part selects it (`PathPoint`, `MotionPath::inner_point`). Ctrl+click adds it or takes it out (`EffectsPage::path_points`). A yellow square shows a selected point.
  - The selection keeps the path that it is on (`EffectsPage::path_points_on`). Any change of that path, for example an undo, clears the selection.
  - Delete and the Delete Points button send one `motion.set` (`Workspace::delete_path_points`). It has the other bends, and the frames of the selected frame points in `remove`.
    - Why: `remove` takes away a key, and the frames next to it keep their places (`MotionPath::without`). `clear` cuts the tracked part, which makes a gap.
    - With no point selected, Delete takes away the selected nodes.
  - The release sends one `motion.set`: all the bends, or the moved frame and the tracked frames next to it (`MotionPath::moved`).
    - Why: then no other tracked frame moves, and one undo step takes the drag back.

**View state.**

- The view state is the selected edit points (`TimelineView::edit`, `TimelineView::edits`) and the selected dissolve (`TimelineView::transition`). It is also the target track, the zoom, the Timeline Options and the open windows.
- It is also the page and the selected nodes of the Effects page and of the Color page.
- `timeline.json` keeps the target track, the zoom and the Timeline Options. Requests reach the view state through `Renderer::gui`.
- When another project opens, `TimelineView::switch_project` clears the view state. It keeps the Timeline Options and the choices that are not about one project. The open windows of the timeline close.
- `LeftTab::Hidden` is the left area with no tab open. Each place that opens a tab sets `Workspace::left`, thus it also shows the area.
  - The tabs then are a row above the viewer (`Workspace::left_tick`). Thus the tab that hid the pool stays in reach.
- The Trim Editor shows the selected edit while the player is stopped (`Workspace::trim_editor_edit`). A drag of its handles holds the trim (`TimelineView::strip_drag`), shows it (`Workspace::strip_drawn`), and sends it on release.
  - On the Edit page, it shows only after a double-click on an edit or a `gui.trim_editor` request (`TimelineView::trim_open`).
  - On the Edit page, `Workspace::edit_trim_editor` draws it over both viewers. A drag on a frame or on the divide holds the trim the same way (`Workspace::trim_held`).
- On the Edit page, `Workspace::multiview` gives the frames of the Multiview Edit Preview during a timeline drag.
  - `vidcut_core::editor::trimmed` runs the request of the drag on a copy of the project. A drag of several edits uses `Preview::moved`.
  - `Workspace::multiview_view` draws them with the cells of the two-up.
  - A Selection tool drag of a clip end, and a drag of an audio edit, give one frame of the whole timeline. `Workspace::draw_whole` draws it.

**Timeline view of the Edit page** ([spec](../spec/layout.md#21-the-edit-page-pp-794795-810815-822823-1258-1260)).

- `crates/vidcut/src/gui/timeline/view.rs` holds the Timeline View Options of the Edit page. `Options` keeps them in `timeline.json`.
- `TimelineView::heights` holds a `TrackHeights` for each timeline and compound clip, by its id: the height of each kind and of single tracks.
- `Workspace::row_height` gives the height of a track. It is the height of that track, else the height of its kind (`Workspace::kind_row`).
  - With Display Audio Waveforms off, an audio track has `LEAST_ROW`.
- `Rows::layout` takes the heights as `Heights`. On the Edit page, `fit` is off: the tracks keep their heights, and the rows scroll.
- `TimelineView::heights` is not kept between runs. `Workspace::track_dividers` drops the heights of removed timelines, compound clips and tracks.
- `Workspace::track_dividers` adds a strip on the top edge of each track header, after the headers. A drag of the strip sets the height of that track.
- `Workspace::height_wheel` takes Shift and the wheel before `Workspace::wheel` scrolls.
- `Workspace::view_drag` runs before `Workspace::start_drag`. A middle drag pans. A drag of the head of the fixed playhead sets `Options::fixed_at`, which `Workspace::fixed_x` reads.
- `Workspace::pointer_playhead` moves the playhead to the pointer while the Skim key is held.
- `paint::Wave` carries the Audio View Options. `paint::Strip` gets the tiles for `ClipView::Filmstrip` and `ClipView::Thumbnail`.
- `TimelineView::stacked` (`stacked::StackedTimelines`) holds the stacked timeline panes and tabs on the Edit page. `Options::stacked_timelines` and `gui.stacked_timelines` control it.
- `Workspace::horizontal_scrollbar` draws the horizontal scroll bar below the Edit page tracks (`Workspace::scrollbar_height`, `ScrollbarGeo`).
  - `Options::scrollbar_mode` picks `ScrollbarMode::Standard`, `ScrollbarMode::Thumbnail` or `ScrollbarMode::Filmstrip` and persists in `timeline.json`.
  - Thumbnail and Filmstrip modes reuse `Tiles` for clip frame previews. Dragging the thumb scrolls, dragging its edges zooms, and an out-of-view playhead shows a clickable mark.
  - Each `StackedPane` keeps its own tabs, scroll, zoom and row lift. `Workspace::row_height_for` reads each timeline's own heights in `TimelineView::heights`.
  - A clip drag across panes (`CrossDrag`) shifts tracks with `shift_track_clips` and commits one `apply` with `timeline.open` and `edit.paste` (`exact_tracks`).

**Edit page tools** ([spec §8.6](../spec/editing.md#86-trimming-pp-693-716-718-726732)).

- `TimelineView::tool` holds the tool of the Edit page (`EditTool`). The toolbar, the A, T and B keys and `gui.edit_tool` set it. It is not kept between runs.
- `Workspace::edit_tool` gives the tool on the Edit page only. `Workspace::tool_hit` changes the hit under the pointer by the tool.
  - With the Trim tool, the upper half of a clip gives `Hit::Slip`. With Blade, an edge or the slip handle of a clip gives `Hit::Clip`.
- `Workspace::trim_ripple` gives the ripple of the trims (`edits::Ripple`) by the tool.
  - `Ripple::Off` with Selection and Blade, and `Ripple::Across` with Trim. On the other pages, `Ripple::Setting` lets Ripple On decide.
  - `Gesture::Trim`, `Ctx` and `Preview` carry it. On the other pages, Alt sets `Ripple::Off`.
  - `Ripple::Across` sends `edit.trim` with `across`. `ops::trim_across` acts on the tracks of the trimmed clips and each unlocked track with Sync Lock on. It takes the trimmed frames out of them, or opens the same room there.
  - On a track with a trimmed clip or a clip linked to it, this occurs at the edge of that clip. A J-cut or an L-cut stays.
  - The other tracks use an edit within 1 second of the old Out or In of the clip given (`edit_near`). It is the last edit at or before that point, else the first edit after it. Frame 0 counts as an edit. For a shorter Out, an edit with fewer frames before it than the trim does not count.
  - Without such an edit, they use the trim point.
  - `ops::trim_to_across` gives `ripple_across` the tracks of the clips that it cut to the playhead. Those tracks use the trim point, and the other tracks use `edit_near`.
- A drag of the lower half of a clip with the Trim tool is `Gesture::Slide`. It sends `edit.slide` in the limits of `ops::slide_room`.
  - When the clip is selected, all the selected clips slide. `ops::slide` moves each block of touching clips on a track as one.
- A drag near the edge of a gap with the Trim tool is `Gesture::GapTrim`. It sends `edit.ripple_gap`, and `ops::ripple_gap` takes frames out or opens room on the tracks that a ripple trim moves.
- A marquee with the Trim tool selects edits (`Gesture::Marquee` with `edits`). `Preview::edits` holds the edits under the box until the release.
  - It takes each edge of a clip in the box as an edit with both sides. With Linked Selection on, `linked_edits` adds the edits of the linked clips.
  - Next to a gap, `edits::Cut::of` gives `Cut::GapTail` or `Cut::GapHead`. On the Edit page it sends `edit.roll`, and the gap takes the change. With `Ripple::Setting` it trims as before.
- `TimelineView::tool_hold` holds the tool before A or T. When the key comes up after a drag, that tool comes back.
- E sends the trims of the selected edits to the playhead. With the Trim tool and edits at different frames, it sends one `apply`. The ripple of the lead track goes first, then `edit.trim` with `to` for the other edits.
- Trim Start and Trim End send `edit.trim_to_playhead` with `across`. `ops::trim_to_across` trims the clips under the playhead on the tracks with Auto Select on.
- A click with Blade sends `edit.split` with the clip and the frame under the pointer. With Snap on, the cut snaps to the playhead within `SNAP_PX`, as the other timeline snaps do. The hover line shows the frame and its timecode.

**Trims of the selected edits.**

- `edits::Cut` is the trim of one edit: a roll, an audio roll, or a trim of one side. `edits::Plan` holds the cuts of the selected edits, and refuses a mix of rolls and trims.
- A side that faces the side of the edit clicked last gets the opposite amount.
- `Plan::each` gives each edit the same amount, for the comma and period keys and Dynamic Trim (`DynamicTarget::Edits`).
  - Shift with the comma and period keys trims `fast_nudge` frames (`fast_nudge_frames`). The Sync Clips window and Trim Editor use the same length.
- `edits::request`, `edits::applied` and `dynamic_preview` take the `edits::Ripple` of `Workspace::trim_ripple` for the trims of one side.
  - On the Edit page, each trim of the selected edits follows the tool.
- `Plan::shared` is for a drag (`Gesture::Edits`). The ripple trims on one track share the amount, and the other trims get all of it. With `Ripple::Across`, the frames of the ripple trims share it.
- With `Ripple::Across`, the trims at one frame go as one `edit.trim`, with the other edges in `with`. Each frame ripples once. The frames go from the last to the first. A trim of 0 frames is left out.
- Several trims go as one `apply`. Thus one undo step takes them back.

**Track rows** ([deviation X8](../deviations.md#x8-the-lower-timeline-keeps-its-height-and-its-tracks-scroll)).

- `Rows::layout` lays out the rows of the lower timeline from the bottom, and shrinks them to fit, down to a minimum.
- When they still overflow, the wheel (`scroll_rows`) and the scrollbar (`row_scrollbar`) lift them (`TimelineView::rows_lift`, `Rows::overflow`).

**Sound bands** ([spec §5](../spec/timeline.md#5-dual-timeline-pp-66-643646-689692-716718)).

- `Workspace::paired_rows` is true on the Cut page, and on the Effects, Color and Export pages with Linked Selection on. Then `Rows::layout` gives a row to each video track.
  - It gives a row to an audio track only when the track is above the label track of the main track (`own_rows`).
  - That track also holds a clip with no linked picture, and no clip linked to a picture.
- `geometry::over` gives the audio track of the label of a video row: the lowest track in `geometry::heard_on`. `track_label` writes it under the name of the track.
  - When `geometry::heard_on` of the main track is empty, `geometry::over` gives the lowest audio track.
- `geometry::Bands` holds each sound clip that a band shows, with the video track of its row. `Rows::layout` makes it.
- A main track row draws the band of each picture clip (`paint::sound_band_of`). `geometry::band` gives the linked sound clip on the highest audio track of each picture, at its own place. Thus a J/L cut shows.
  - `audio_edge` takes the same sound clip.
- The band also draws each clip with no linked picture on the track that `geometry::over` gives. These clips take no clicks.
- The band draws the sound transitions between its sound clips. It draws no volume line.
- A sound block is a compound clip or a generator without picture. It fills its place in the band (`paint::clip_fill`).
- The row draws the band first and the picture clips over it. Thus the frame of a selected item is on top of the band.
- With Trim to Audio, a picture clip that the drag changes shows its band sound the full height of the row.
- `geometry::band_hit` finds the edge of a band sound under the pointer. It gives `Hit::AudioEdit` with the picture clip.
  - `edit.audio_roll` on a picture clip rolls each of its linked sound clips. Thus the band acts on the whole item.
  - `audio_edge`, `audio_edit_at` and `audio_points` find the sound edge of a picture clip. Thus the selected audio edit and the comma and period keys work on the band.
- `Assets::sync` holds `linked::offsets` for each frame that is drawn. A clip that is out of sync shows its offset in a red badge before its name, as a sign and seconds:frames (`sync_text`).
  - On the Cut page, `Assets::sync` is empty, and no badge shows.
- The clip menu gives Link Clips (`link_action`) for two or more clips. With Linked Selection on, it takes the linked clips of the selection too.
  - On one whole group, the item has a check mark and sends `clip.unlink`. Else it sends `clip.link`.
  - It gives the four fixes when the clip has an offset. `linked::fixes` turns off the fixes that the clip does not take.
  - On the Cut page, the clip menu has no Link Clips and no fixes, and Ctrl+Alt+L does nothing.
- With Linked Selection off, `edit.split` is in `ALONE` too. Thus the blade and Split cut the selected clip alone.
- `Options::linked_selection` is the Linked Selection switch. The timeline reads it through `Workspace::linked_selection`.
  - On the Cut page, `Workspace::linked_selection` is always on. The switch keeps its value for the other pages, and `gui.timeline` still sets it.
  - The Cut page hides the switch in the timeline options, and Ctrl+Shift+L does not change it there.
  - On, the timeline draws the linked clips of each selected clip as selected (`linked::with_ties`). The selection itself holds the clicked clip.
  - Off, `Rows::layout` makes no `Bands`, each audio track has a row, and a video row has no band. Thus each sound clip shows on its audio row.
  - `Workspace::send` and `Workspace::send_drag` then add `alone` to the clip edits in `ALONE`, also inside an `apply`.
  - The previews then act alone too: `Ctx::alone` and `Preview::alone` for the drags, `Cut::apply` and `edits::applied` for the selected edits, and `dynamic_preview` for Dynamic Trim.
  - Then `edits::Plan::new` keeps the edits of linked clips, and the slip drag and `dynamic_target` keep each selected clip.
  - The header of a main track then has no Mute.
- The Mute of a main track header shows `muted` of the track that `geometry::over` gives. With no such track, it is not lit.
  - A click sets `muted` on each track in `geometry::heard_on` to the other state. One track gets one `track.set`. Several tracks go as one `apply` with a label that names them.
  - With no track in `geometry::heard_on`, a click sends nothing.
- The row of an audio track keeps its own Mute, which sets only that track.

**Clip volume** ([spec D77](../spec/audio.md#decisions)).

- `paint::volume_line` draws the volume line of each clip with sound. With volume keyframes, the line is the curve (`geometry::curve_y`), with a mark on each keyframe.
- `Look::volume` and `Workspace::volume_shown` are off on the Cut page. There, no line shows, and no click, drag or menu finds it.
  - On the Cut page, `step_keys` and `chosen_keys` take no volume keyframes. [ and ] and Delete do not act on them.
- `geometry::volume_target` finds the handle, keyframe or line under the pointer (`OnVolume`).
- The drags are `Gesture::Volume`, `Gesture::Key` and `Gesture::KeyHandle`. They send `keyframes.set` and `keyframes.move`, in one `apply`.
- `Gesture::NewKey` is an Alt+drag on the line. It sends one `keyframes.add` with `at` and `value`.
- `Workspace::click_key` picks keyframes. Ctrl adds or takes out one, and Shift takes the range on the clip of the keyframe clicked last.
- `Workspace::copy_line_keys` and `Workspace::paste_line_keys` give Ctrl+C, Ctrl+X and Ctrl+V to the selected keyframes of the line.
  - `TimelineView::keys_copied` holds the clip of the keyframes that the line copied or cut. A copy in the Keyframes tab clears it.
  - With no keyframe of the line selected, Ctrl+V pastes on that clip.
- `LEVELS` holds the four Increase and Decrease Audio Level commands. Their keys and the Clip > Audio menu send `clip.set` with `gain_by`.
- `Preview::gains` draws the dragged gains. On release, `Workspace::trim_sent` shows them until the project has them.

**Clip fades** ([spec §9](../spec/audio.md#9-audio-pp-642-649650-743744-771-773-778779)).

- On the Edit page and the Audio page, `paint::fade_ramps` shades each fade and draws its curve (`SoundFade::along`).
- `paint::fade_handles` draws the handles of a clip whose sound part is near `Assets::pointer`, or of the clip of a fade drag (`Assets::fading`).
- `Workspace::fades_shown` sets `Look::fades`. The Cut page shows no fades. A band of a main track shows no fades.
- `geometry::fade_target` finds the length handle or the curve handle under the pointer (`OnFade`). It comes before `geometry::volume_target`.
- The drags are `Gesture::FadeLength` and `Gesture::FadeCurve`. Each sends one `clip.set` with `fade_in` or `fade_out`.
- `Preview::fades` draws the dragged fades. On release, `Workspace::trim_sent` shows them until the project has them.
- A double-click on a handle sends `clip.set`: null for a length handle, and the linear point for a curve handle.
- The Batch Fades window is `batch_fades::BatchDialog`. `TimelineView::batch_last` keeps its last `Settings` for the next window.
- `shape_button` draws each shape of `fades::SHAPES`. Apply sends `clip.batch_fades` and waits for the result (`Ask`).

**Speed keyframes** ([spec D48](../spec/editing.md#decisions)).

- `paint::speed_marks` draws the strip of a clip with speed keyframes (`geometry::speed_strip`): a line at each speed keyframe and the speed of each section.
- `geometry::speed_labels` places the speeds. The paint, the pointer and the clicks use the same places (`geometry::speed_label_at`).
  - Why: a click on a speed then opens the list of the speed that the user sees.
- A click on the speed of a forward section keeps it in `TimelineView::section_list`. `Workspace::section_list` shows the list as a popup there.
- Set opens `Workspace::section_window`. Both send `speed.set` at the first frame of the section (`SectionSpeed`).
- The slip handle starts under the strip (`geometry::slip_handle`). Thus it does not cover the speeds.
- On the Audio page, the Elastic View clip shows the strip also without speed keyframes (`geometry::elastic_strip`, `Look::elastic`).
  - `geometry::elastic_target` finds the close button, a speed keyframe or an edge under the pointer (`OnElastic`). It comes before the fades and the volume line.
  - A drag of a speed keyframe or an edge is `Gesture::Elastic`. It sends `speed.move`, and `Preview::elastic` draws the clip as it will be.
  - `TimelineView::elastic_view` holds the timeline and the one clip that shows the controls. `gui.elastic_view` changes it, and `gui.state` gives it.
  - A switch of timelines clears it (`Workspace::elastic_clip`).
  - `TimelineView::elastic_key` holds the speed keyframe of a right-click. Remove Speed Keyframe in the clip menu sends `keyframes.remove` for it.
  - Clear Timing Points opens `Workspace::clear_timing_dialog`. Clear sends `speed.clear`.

**Subtitles.**

- `cues::placed` places the cues of a subtitle track, at half height where cues overlap. `cues::paint_track` draws them, and `cues::hit` finds the cue or edge under the pointer.
- A cue drag is `Gesture::CueMove` (`subtitles.move`) or `Gesture::CueTrim` (`subtitles.set`). A subtitle item dragged from the pool is `Gesture::Subtitles`, which drops as `subtitles.import`.
- `Workspace::sync_subtitles` hands the shown track to the core (`Handle::show_subtitles`), with the text being typed and the style being set. Thus the viewer draws the cues as an export burns them in.
- The Subtitle Track section (`TrackDialog`) works out the style of its fields (`style_of`). The viewer draws it, and `track.set` sends it when the user leaves the field.
- The Subtitle section (`CueDialog`) sends its changes with `Handle::request_answered`. It keeps what it sent until each `Answer` comes and the project has that revision.
  - Why: a refused change goes away, and the field does not jump back while a change is on its way.
  - A section that closes while it waits leaves a `Landing`, which it takes back when it opens again on the cue.
- The selected cues are part of the session's `Selection`, as clips are.
  - Its `order` holds the clips and the cues in the order of selection, because the two lists hold no order between them.
  - `Selection::keep_order` removes each item that left the selection and adds each new item at the end. Items that come in one request count clips first.
  - Its `first` is the first item of `order`.

**Titles** ([spec §8.14](../spec/titles.md#814-titles-pp-762764-11761178)).

- The Title section (`TitleDialog`) works out the title of its fields (`title_of`). When the user leaves a field, the changes go as one `titles.set`. A change on each line of a lower third goes as one `titles.set` for each line.
- The onscreen controls (`onscreen::Grab`, `Workspace::title_controls`) box each title from one upright drawing of `burn::title`. They send one `titles.set` when a drag ends.
- A double-click on a title in the viewer starts a `Typing` (`Workspace::title_typing`). It edits the text of the Title section in place.
  - `burn::title_letters` gives the box of each letter from the layout of the title as it is drawn. `Laid` puts the boxes on the viewer. The caret, the selection and the clicks use them.
  - `Letters` holds the `TitlePart`, the stretch and the turn of each block. Thus the caret and the selection fit a title with Zoom X and Zoom Y apart.
  - On a lower third, `Typing::line` limits the edit and its white outline to the clicked `TitlePart` (`Upper` or `Lower`).
  - `rich::edited` changes the markup for a change of the letters that show. A typed letter takes the style of the letter before it, or at the start of a line the style of the letter after it.
  - Why: the markup holds the styles, and the user edits the letters that show.
  - The `Typing` holds the keyboard focus. Thus the keys of the viewer and the timeline do not act while the user types.
  - When the edit ends, `Typing::passed` gives the text before each step. `commit_title_form` sends each as its own `titles.set`, then the last text.
  - Why: each step of the edit is then one undo step, as in Resolve.
- `key_buttons` draws the Keyframe buttons of the Title section. Their ease menus offer `keyframes::eases` and send `keyframes.set`. The check mark comes from `Title::position_ease` on Position, else from `keyframes::ease_of`.
  - `TextFields::rows` calls a `KeyRow` with the values of each row with keyframes. On the Background and Shadow headers, it calls it with the values of the group. The Title section draws the buttons there, and the subtitle sections draw none.
  - The Text, Upper Line and Lower Line headers call the same buttons with the place values of their line.
  - A button with one value sends one request (`Workspace::title_key`, `Workspace::title_style_key`). A group button sends one request for each value (`Workspace::group_click`), as `Workspace::key_group` does.
- `Workspace::title_wanted` gives the one title to preview: the dragged title, else the changed title of the Title section, else a title just sent (`tools::landing`).
- `Workspace::sync_title_preview` hands the preview to the core (`Handle::preview_title`). The core puts it into a new plan of the timeline. Thus the viewer draws it as an export does.
- The Titles tab (`title_browser::Browser`) draws its cards with `burn::title`. A dragged card (`Gesture::Title`) drops as `titles.add`.
- The Inspector shows a selected transition with `Workspace::transition_form` (`Workspace::audio_transition_form` for audio tracks). A change of length or alignment sends the type again (`fades::kind` or `fades::audio_kind`), as `edit.dissolve` makes a new transition.
  - The Transition Curve row edits the curve at the playhead with `transitions::put_progress`, `toggle_key` and `reset_curve`. The row sends the whole type with `edit.transition`.
  - `keyframes::split` adds a key between two keys. On a curved part, it cuts the Bezier curve at the key, and the shape stays.
- The Transitions tab (`transition_browser::GROUPS`) draws its cards. A dragged card (`Gesture::Transition`) drops as `edit.dissolve` on an edit, and as `edit.transition` on a transition.
- The Audio Transitions bin (`Bin::AudioTransitions`, `GuiPanel::AudioTransitions`, `transition_browser::AUDIO_GROUPS`) draws the cross fade cards. A dragged card (`Gesture::AudioTransition`) drops as `edit.dissolve` on an audio edit, and as `edit.transition` on an audio transition.
- The Effects tab (`effect_browser::GROUPS`) draws its cards. A dragged card (`Gesture::Effect`) drops as `effects.add` on the clip under the pointer.
- The Effects Search window (`GuiPanel::EffectsSearch`, `Workspace::effects_search_window`) finds a card of `effect_browser::GROUPS` by its name or its group. It sends `effects.add` for the clips of `Workspace::effects_search_clips`.
  - These are the selected clips with a picture, else the clip under the playhead. On the Color page, it is the current clip.
- A hovered card previews with `Handle::preview_free_title`: the core adds the title at the playhead to its copy of the project (`FreeTitle`).
- The Generators page of the Effects tab (`EffectsTab`, `generator_browser::CARDS`) draws its cards. A dragged card (`Gesture::Generator`) drops as `generators.add`.
  - Each card shows the picture of its kind with the default values, through `generators::draw`.
  - A card draws at the size of a full frame, and then shows a part of its pixels. Why: the layout of a bar pattern depends on the size, and a small SMPTE Color Bar shows only its left side.
  - A double-click on a card sends `viewer.load` with `generator`. `Live::load_generator` holds the source in `Live.source_generator`. `SourceContent::Generator` loads `render::generator_tape` in the source player.
  - `SourceGenerator` holds the kind, its settings, the length and the marks, for this session. Why: a generator is not a file of the project, so it has no `Media.marks`.
  - `Snapshot::viewer_marks` gives the marks of the grid or of the open generator. The scroll area, the Duration field and the keys of the viewer use it, with `viewer.marks.set`.
  - `SourceGenerator::params` gives the source of an edit (`Workspace::edit_sources`). A drag from the viewer starts a `Gesture::Generator` with the marked length.
- A double-click on a compound clip in the Media tab sends `viewer.load` with `compound`. `Live::load_compound` holds its id in `Live.source_compound`.
  - `SourceContent::Compound` loads `render::compound_tape`. It opens the compound clip on a copy of the project, so the player plays its own timeline at its own rate.
  - `Snapshot::viewer_marks` also gives the marks of the open compound clip. `viewer.marks.set` sends them to the project as `media.marks.set` with `compound`.
  - Why: the marks of a compound clip are the In and Out of its own timeline, so they are in the project.
  - `Gesture::Compound` drops by the same rules as a file (`source_preview`).
- Loading a timeline to the Source Viewer sends `viewer.load` with `timeline`. `Live::load_source_timeline` holds its id in `Live.source_loaded_timeline`.
  - `SourceContent::Timeline` loads `render::timeline_tape` so the source player plays that timeline at its own rate.
  - `Snapshot::viewer_marks` reads that timeline's marks. `viewer.marks.set` and `viewer.marks.clear` write them through `media.marks.set` and `media.marks.clear` with `timeline`.
  - `Live::swap_timeline_source` handles `viewer.swap` (`Action::SwapTimelineSource`). It exchanges the Source Viewer timeline and open timeline while keeping both playheads and marks.
  - Dropping a timeline, compound clip or media item onto `Workspace.source_viewer_area` loads it into the Source Viewer. `PoolHover` tracks Filmstrip hover on media or timelines for In, Out and Mark Clip.
  - `StackedTimelines::source_open` shows that timeline in a read-only pane above the editable panes. `Workspace::edit_sources` and `ops::nested::placeable` edit it into the active timeline.
- On the Edit page, `page_drop` makes the drop of a media item or a compound clip. It sends `edit.overwrite` at the frame under the pointer, on the track under it.
  - `Drag::keys` holds the keys of the drag. With Alt, the source has `video_only`, and with Shift, `audio_only` (`kinds`).
  - With Ctrl+Shift, it sends `edit.insert` with `across`.
  - A clip with picture and sound on an audio track goes to the video track of the same number (`picture_and_sound`). The core puts its sound on the audio track of that number.
  - On a new top video track with no audio track of its number, `source_tracks` sends the sound to a new audio track after the last.
  - `Gesture::Media` holds the other selected media in `rest`, in the order of `shown_media`. `grab` is the place of the dragged clip among them. The overlay of the Timeline Viewer uses that clip. `page_drop` sends one `apply` with one edit for each, one after another.
- F11, the Replace Clip button and the Replace item of the overlay call `Workspace::replace_clip`. It sends `edit.replace_clip` with the frame of the Source Viewer (`Snapshot::source_at`).
- On the Edit page, a double-click on a timeline clip or nested timeline clip sends `viewer.load` with `clip`. `Live::load_timeline_clip` opens its file or nested timeline.
  - `TimelineSource` holds the clip, its file or `timeline`, the name, the marks and the source playhead, in `Live.source_timeline`.
  - `SourceContent::TimelineClip` and `SourceContent::TimelineNestedClip` show it. `Live::refresh_source` drops it when another source shows.
  - Its source playhead is not in `Live.source_positions`. Why: the file keeps the playhead that it had in the Media Pool.
  - `player.state` gives its clip, name and marks under `source`, with the content `timeline_clip`.
  - The marks are the ends of the clip: its source range (`Clip::shown`, `Project::clip_span`). `Live::project_changed` sets them again after each change, also after an undo. `Media.marks` does not change.
  - `Live::trim_timeline_clip` makes a new In or Out into `edit.trim`, or into `edit.slip` with `slip`. Two trims go as one `apply`.
  - With `ripple`, the trim has `across`. The other free clips go in its `with`, and the tracks ripple once.
  - A linked clip on a locked track gets no request. The other clips get one each, with `alone`.
  - Without `ripple`, a new In stops where the earliest free clip starts at frame 0.
  - A new mark goes to the first timeline frame that shows it or a later frame of the file (`Project::clip_frame_at`). With a mixed frame rate, the clip then shows no frame before the In and no frame after the Out.
  - The answer gives the marks after the trim, also when nothing changes.
  - `Workspace::set_viewer_marks` adds `alone` when Linked Selection is off. With the Trim tool of the Edit page, it adds `ripple`.
  - `Snapshot::viewer_marks` also gives these marks, while the file of the clip is open. `Workspace::marked_range` gives them to an edit and to a drag from the viewer.
- `viewer.match_frame` is Match Frame ([spec §4.4](../spec/viewer.md#44-inout-pp-691693-700-882-973974)). `Live::match_frame` matches from the timeline, and `Live::match_to_timeline` from the Source Viewer.
  - `ops::match_frame::target` picks the clip: a selected clip at the playhead on any track first, then the first clip in the order of `ranked`.
  - `ranked` gives the tracks with Auto Select on: the video tracks from the top, then the audio tracks from A1.
  - `ops::match_frame::source_of` gives the file or the compound clip, the frame and the marks. With `inner`, it goes down to the clip inside a compound clip.
  - `Live::show_match` sends the marks as `media.marks.set`. Then `Live::load_source` or `Live::load_compound` opens the source at the frame.
  - `Live::match_inside` does Match Frame to Source Clip from the Source Viewer, with `ops::match_frame::inside`.
  - With a compound clip in the Source Viewer, `ops::match_frame::in_compound` looks inside it first.
  - `ops::match_frame::on_timeline` and `compound_on_timeline` look for the source frame on the timeline. Each clip of the file gives its first frame that shows it.
  - F, the Match Frame button of each viewer (`Transport::MatchFrame`) and Alt with a double-click on a clip send it. Clip > Match Frame to Source Clip sends it with `inner`.
- `gui::clipboard` gives Cut, Copy, Paste, Ripple Cut and Paste Insert to the keys and to the Edit menu (`Workspace::clip_selection`, `Workspace::paste_clips`).
- `Workspace::flag_tool` draws the Flag button of the toolbar and its dropdown. The dropdown sets `flag_color` and sends `media.flags.clear`.

**Pictures.**

- T, Shift+T, Alt+T, the clip menu, the Tools row (`Workspace::picture_tools_row`) and `gui.show` set the viewer's tool (`placing::Grab`). T does nothing on the Cut page.
  - The Tools row has Transform, Crop, Dynamic Zoom, Color, Effects Overlay and Smart Reframe.
  - `Grab::show` sets the tool. Only one tool shows at a time.
  - Shift+`, View > Viewer Overlay > Toggle On/Off and `gui.viewer_overlay` call `Workspace::viewer_overlay`.
    - `Grab::hide` keeps the tool that it hides (`Grab::hidden`). `overlay_button` draws the button of that tool lit and dim.
    - `Grab::show` ends the hidden tool. `gui.close` of the hidden tool ends it too (`Grab::forget_hidden`).
  - `Workspace::viewer_overlay_menu` is View > Viewer Overlay.
- `Guides::overlay` builds the framing and safe-area guides in egui, not `Screen::draw`. Thus an export leaves them out ([gotchas](../gotchas.md#resolves-edits)).
- `viewer.guides` changes `ViewerPrefs`. The snapshot carries `guides` and `show_upscale`.
- `viewer.scopes` changes `ViewerPrefs` too, and the snapshot carries `scopes`.
  - `Workspace::scopes_menu` is in the View menu and in the header of the viewer. It toggles each scope, `Low Pass Filter` and the scale style via `viewer.scopes`.
  - `Workspace::scope_options` gives the options, sliders, toggles, `ChromaticityGamut` submenu and Reset View (`Scopes::reset_patch`) of one scope. The submenus of `Workspace::scopes_menu` and the popup of the options button show it.
  - `Workspace::scope_column` takes a column at the right of the viewer's area. `Workspace::paint_scopes` paints each scope with its marks in egui ([gpu](gpu.md#the-scopes)).
- `Workspace::picture_controls` boxes the handles through the `place::Placing` of the picture ([spec §8.15](../spec/transform.md#815-transform-and-crop-pp-766768)).
  - The handles work about the anchor point (`Shown::pivot`, from `place::anchored`).
  - A drag of the cross (`Hold::Anchor`), or Alt on the turn handle, moves the anchor point to a point of the screen (`Shown::anchor_to`).
  - A move snaps the middle of the picture as drawn, not its `position`.
  - With Transform, `Shown::path` gives the motion path (`MotionPath`): the anchor point of each frame between the first and the last Position keyframe.
  - A drag on a keyframe of the path (`Hold::Path`) changes that keyframe in the dragged picture. It ends in one `keyframes.set` (`Workspace::land_path`).
  - Clicking a smoothed square selects it and shows its `PathHandle` Bezier end handles and acceleration handles.
  - A drag on an end handle (`Hold::PathHandle`) or acceleration handle (`Hold::PathAccel`) previews live and commits `keyframes.set` (`Workspace::land_path_handle`).
  - The dragged picture of a path goes to the core as it is, not through `Picture::preview` (`Workspace::path_wanted`). Thus the picture follows the changed curve.
  - A right-click puts the keyframe under the pointer in `path_menu`. Then the menu of the viewer shows only Linear, Smooth and Delete Keyframe (`Workspace::path_menu`).
  - Smooth sends `keyframes.set` with `smooth`. The core gives each keyframe its handles (`keyframes::smooth`, `Picture::smooth_mark`). `Picture::smoothed` puts the check mark.
- A drag, or a run of wheel notches (`Wheeled`, `Workspace::settle_picture_wheel`), ends in one `picture.set`.
- The dragged picture goes to the core with `Handle::preview_pictures`. After it, the sent picture goes there until the project has it (`tools::landing`).
- The boxes of a Dynamic Zoom are the picture placed with the start box and with the end box (`Shown::ends`). Thus they stay in place while the clip plays.
- `Workspace::effect_controls` draws a handle on the point of one effect (`OnFrame::point_of`).
  - The effect is the one that the Inspector picked (`Workspace::effect_in_view`). A new effect or a pick does not change the tool of the viewer.
  - The clip is the one selected clip, also away from the playhead. With no clip selected, it is the top clip at the playhead.
  - The handle is an asterisk. The zoom of the clip scales it (`OnFrame::zoom`).
  - `placing::effect_frame` builds the map as the render does. On an adjustment clip, `Placed::for_effects` takes the transform of the clip away first. Thus the handle is where the effect works.
  - A drag maps the pointer back to a value (`OnFrame::place_of`). It ends in one `effects.set` (`Workspace::land_effect`).
  - The dragged picture goes to the core as it is (`Workspace::effect_wanted`), as the picture of a path does.

**The Color page** (`Workspace::primaries_panel`).

- The palette shows the current node of the grade of the clip at the playhead. During a drag, it shows the dragged grade (`Graded`).
  - Primaries, Curves, Qualifier, Window, AI Magic Mask 2, Key and Sizing at the top select the palette (`GradePalette`, `palette_bar`). The Key palette draws the Key Input (`key_input`), the Key Output (`key_output`) and the Qualifier row (`qualifier_key`) of the node.
  - The Qualifier palette draws the mode switch and the values of the mode (`qualifier_body`). In LUM, the Hue and Sat rows are gray.
  - In RGB and LUM, a click on the viewer sends `grade.qualifier.pick` with the place of the click on the frame (`Workspace::qualifier_controls`). `Live::measuring` renders the frame on a worker thread first, as for Auto Color.
  - The Sizing palette (`Workspace::sizing_palette`) draws the Input Sizing of the clip at the playhead, with no node (`input_sizing::body`).
    - A field sends `grade.sizing.set` at the end of a drag, or after a typed value, as the Inspector does. Reset sends `grade.clear` with `palette` `sizing`.
  - The Curves palette draws a row of modes (`grade_curves::modes`), an Expand button and a Histograms menu for the Hue and Sat modes.
    - `EffectsPage` keeps `curve_mode`, `curve`, `curve_splines`, `curve_histogram`, `curve_expanded` and `soft_clip`. Changes send `gui.page`.
    - With `curve_expanded` on, `Workspace::expanded_curves_window` floats Curves in its own window and switches the docked palette to Qualifier.
  - In the Custom mode, the palette draws the Custom curves, Intensity rows and Soft Clip controls (`grade_curves::custom`).
    - The curve editor (`grade_curves::editor`) uses `curves::chain_with_handles`, `curves::added_with_handles`, `curves::removed_with_handles` and `curves::drag_handle`.
    - Editable Splines shows collinear handles on the selected anchor. Add Default Anchors inserts anchors with `curves::add_default_anchors`.
    - The changed curves, handles and Soft Clip values go into the dragged grade. The sent `grade.set` has `curves`, `curve_handles`, `curve_intensity`, `soft_clip_low`, `soft_clip_low_soft`, `soft_clip_high` or `soft_clip_high_soft`.
    - The resets and Copy items send curves, handles and intensities together as one undo step.
  - In the other modes, the palette draws one Hue and Sat curve (`grade_curves::hsl`), with its patches and its two fields.
    - The editor (`grade_curves::hsl_editor`) adds a point at a click and moves a held point between its neighbors. `HslCurve` names the curve and its range.
    - The editor draws the curve with `curves::hsl_chain` and `curves::hsl_at`, as the render makes its table.
    - The changed list goes into the dragged grade as the field of that curve, for example `hue_vs_sat`.
  - When Histograms is Input or Output, `Workspace::curve_hist_want` asks the viewer for `CurveHistogramBins` via `Viewer::sync_curve_hist`.
  - Reset in the Curves palette sends the usual values of the shown mode (`curves_reset`). In Custom mode it resets curves, handles, intensity and Soft Clip.
  - The palette and the mode of the Primaries palette (`PrimariesView`) are in `EffectsPage`. A click sends `gui.page` with `palette` or `primaries`.
  - A change in the Key palette changes the `key` of the node in the dragged grade. The sent `grade.set` has `key_gain`, `key_offset` or `key_invert`.
  - A Key Input change changes the `key_input` of the node in the same way. The sent `grade.set` has the `key_input_` fields.
  - A qualifier change changes the `qualifier` of the node in the same way (`qualified`). The sent `grade.set` has the `qualifier_` fields.
  - A key mixer has its own palette (`Workspace::key_mixer_palette`). It shows each linked input (`key_mix_row`), then the output.
  - It sends one `grade.set` with `input` for each changed input, and one for the output, in one `apply` (`mixer_sets`).
  - Reset in another palette sends `grade.clear` with the `palette` of that palette.
  - The other palettes, and the line for a mixer, keep the height of the last Primaries palette (`primaries_panel`). Thus the page does not move when the palette changes.
- With the Window palette open, the viewer draws the windows of the current node (`Workspace::window_controls`).
  - `Workspace::window_framing` maps the pixels of the windows to the viewer. It takes the placing of the clip, as the render does (`place::window_back`).
  - Each shape comes from `window_key::shaped`. Thus the outline is where the key is.
  - A drag of a handle changes a copy of the grade (`WindowGrab`). The palette then sends `grade.window.set` when the mouse button comes up, as for a field.
  - The viewer draws after the palette. Thus a change in the viewer updates the preview at once, and asks for one more frame. In that frame the palette sends it.
  - A click on a polygon edge adds a corner, and a middle-click removes one. Both go through the same copy.
  - Copy Window sends `grade.window.copy`. The live core keeps its answer (`window_clipboard`) for `grade.window.paste`. The snapshot gives the shape of the copy, so the palette knows which window becomes current.
  - A curve has a handle at each point (`Grip::Point`) and at each Bezier handle (`Grip::Tangent`).
  - Each point of a closed curve also has an inner and an outer softness handle (`Grip::Spread`). `bends` gives their even place.
  - A click on a curve adds a point with `curve_split`. `curve_inserted` cuts the Bezier segment there, so the shape stays.
  - While the current curve is on and has no points, a click adds a point. `Drawing` then keeps the curve open until a click on its first point.
  - A drag from a new point pulls its handles out (`Grip::Pull`). Alt and a drag on a corner do the same.
  - A drag of a Bezier handle turns the opposite handle with it (`turned_with`). With Alt, the opposite handle stays.
- With the Magic Mask palette open, the viewer draws the clicks of the current node (`Workspace::mask_controls`, [analysis](analysis.md#subject-masks)).
  - `gui.page` with `mask_settings` shows or hides the Mask Settings of the palette (`MaskPalette`).
  - `gui.page` with `mask_overlay` turns the Mask Overlay on or off (`Viewer::sync_overlay`).
- The Node Editor of the grade is at the right of the viewer (`Workspace::grade_nodes_panel`).
  - A corrector is a tile with its number, and a mixer is a tile with its kind. The Source and the Output are tiles at the left and the right edge (`Port`, `Edge`).
    - An Alpha Output is a tile under the Output (`Port::Alpha`, `Edge::Under`). Its input takes a key or a picture.
  - A corrector has an RGB input and a key input at its left (`Inlet`). It has an RGB output and a key output at its right (`Outlet`).
  - A key mixer has a key input for each input, and a key output.
  - A splitter has an RGB input and three RGB outputs. A combiner has three RGB inputs and an RGB output.
  - The green and blue outputs of a splitter have the outlet slots after the key slot (`outlet_slot`, `output_of`).
  - The key ports are blue (`MASK_KNOT`). A link knows the outlet that it leaves (`Wire::out`).
  - Each link has its own line (`Wire::line`). On the Color page, a link from a key output is blue. On the Effects page, a link into a mask input is blue.
  - `EffectsPage::grade_nodes` holds the selection, and `gui.grade_nodes` sets it. The last one is the current node.
  - With `EffectsPage::grade_loose`, the current node is not selected (`EffectsPage::picked_grade`). A drag box that leaves out the current node sets it.
  - Thus `Graph` takes the selected nodes and the current node apart (`Graph::current`). Delete and a drag of the selected nodes leave out a current node that is not selected. Ctrl+D acts on it too.
  - The current node has an orange outline (`Graph::active`). The Effects page gives the accent color there.
  - In List View, the current row has a red outline (`CURRENT_ROW`). It is the red of the active angle (`ACTIVE_ANGLE`).
  - A Ctrl-click and a drag box add nodes before the current node. Thus the current node stays.
  - Another clip, another grade mode or another timeline selects a node by `color.switching_clips` (`Workspace::settle_grade`). With the timeline grade shown, the clip at the playhead counts too (`EffectsPage::grade_seen`).
  - When only the clip at the playhead changes, the grade stays the same. Then `color.switching_clips` changes only the selection, and a drag or a label edit continues.
  - `EffectsPage::grade_left` keeps the current node of each grade that the page showed. `Snapshot::switching_clips` holds the preference.
  - A click on the number of a corrector gives `Done::switched`. The page then sends `grade.set` with `on`, and the selection stays.
  - The label of a node is the `Tile::note` above it. Node Label and a double-click start an edit in place (`NodeView::name`). Enter gives `Done::named`, and the page sends `grade.set` with `label`.
  - In List View, the label is in the row, and Node Label edits it there. The graph and the list use one edit field (`label_field`).
  - The badges of a corrector (`Badge`) come from the values that differ from the usual values (`badges`). The Keyframes badge comes from `GradeNode::is_animated`. Each grade edit keeps that state in `animated` (`edited`).
  - The Key badge comes from the Key Input, the Key Output and the Qualifier row of the node (`KeyInput::is_usual`, `KeyOutput::is_usual`, `Qualifier::row_usual`).
  - The Qualifier badge comes from the mode and the values of the qualifier of the node and of each keyframe (`Qualifier::palette_usual`).
  - The Curves badge comes from `curves`, `curve_handles`, `curve_intensity`, `soft_clip` and the six Hue and Sat curves of the node and its keyframes. The Primaries badge skips them.
  - `Tile::locked` holds the lock of a node, a mixer too (`GradeNode::locked`). The graph shows a lock badge last. In List View, each row has a lock after the eye, and a click on it gives `Done::locked`.
  - The palette of a locked node drops its changes. Lock Node in the menu and the lock of a row send `grade.set` with `locked`.
  - A copy of a shared node has the Shared Node badge (`GradeNode::shared`). `node_menu` gets the shared nodes of the project (`Project::shared_nodes`).
  - `shared_menu` gives the shared node items of the menu of a corrector. A usual node has Save as Shared Node, and a copy has Convert to Corrector.
  - Each corrector has the Delete Shared Node submenu while the project has a shared node.
  - The Add Node submenu lists the shared nodes at its bottom, by label (`add_menu`).
  - In a group grade, the menu has no Convert to Corrector.
  - The option menu at the top right of the Node Editor sets `color.switching_clips` with `preferences.set`.
  - The same menu sets `color.show_thumbnails` and `color.disable_thumbnail_refresh`. `Snapshot::show_thumbnails` and `Snapshot::disable_thumbnail_refresh` hold them.
  - With thumbnails on, the page asks the viewer for them each frame (`Workspace::shots_want`, `ShotsWanted`). The height follows the zoom of the editor and the pixels per point.
  - `Viewer::sync_shots` gives the wish to the viewer thread and takes back the atlas ([gpu](gpu.md#the-node-thumbnails)). It registers the atlas as a native texture, as for the scopes.
  - `NodeShots` holds that texture and the cell of each node. Each corrector tile then has a `Shot`.
  - A tile with a `Shot` is taller. The thumbnail is at its top (`paint_shot`), and the number and the badges are under it. An off corrector shows at 40 %, with its thumbnail too.
  - With Disable Thumbnail Refresh During Playback on, `ShotsWanted::refresh` is false while the timeline plays. The viewer then keeps the last thumbnails.
  - Previous Node and Next Node step through the correctors in number order and wrap. They send `gui.grade_nodes`.
  - Each frame, the selection drops the nodes that the grade does not have. When no node stays, the last corrector becomes the current node.
  - An add selects the new node before the grade has it (`EffectsPage::grade_coming`). The selection keeps it until it comes, or for a short time.
  - On a mixer, the keys add only a serial node or an appended node, as the menu does.
  - A splitter and a combiner are never the current node. A click selects them, and the current node stays (`leads`). After Alt+Y, the corrector of blue is the current node.
  - On a key mixer, the keys add only an appended node. Its menu adds a serial node after it or before it (`Workspace::grade_add_sent`).
  - A drop of a link sends `grade.connect` (`grade_links`). A drop on a mixer adds an input. A move sends `grade.set` with `place`.
  - A drag from any output to any input links them. A link from a key output sends `key`. The key input of a corrector is input 1 (`KEY_PORT`).
  - A link from the green or the blue output of a splitter sends `output`.
  - A drop of an output on a node links the input of the same kind (`grade_links`). A drop of a key output on a key mixer adds an input.
  - A node can drop only into a link with `Wire::drops`: a link from an RGB output to an RGB input.
  - `gui.node_view` asks a zoom of the shown Node Editor (`NodeView::ask`). The editor does it on its next frame, with its own size (`zoomed`).
  - Cleanup Node Graph sends `grade.cleanup` with the `area` that the editor shows, less a margin and the size of a node (`NodeView::area`). The zoom stays.
  - The grid of the Color page has its own pitch in node sizes (`GRADE_PITCH`, `NodeView::pitched`), as measured. The Effects page keeps the grid of `CELL`.
  - `NodeView` keeps the rectangle of its last frame for the area. Only the graph view has the menu with Cleanup Node Graph.
  - `EffectsPage::grade_list` draws the nodes with `node_editor::list`. A row has the number, the eye, the lock, the thumbnail, the label and the badges. `EffectsPage::grade_wide` hides the right panel, and `viewer_body` draws the Node Editor in the place of the picture.
  - A tile with `Tile::drops` can land on another such tile or on a link (`Dropped`). `grade_dropped` sends `grade.swap`, `grade.paste`, or one `apply` that inserts the node.
  - An Alt-drag builds the settings with `ops::grade::copy` from the shown project. Ctrl+C sends `grade.copy`; the live core keeps its answer (`node_clipboard`) for `grade.paste`.
  - Ctrl+C with the Thumbnail timeline in focus sends `grade.copy` without a node. The live core keeps the whole grade (`grade_clipboard`) for `grade.apply`.
  - `EffectsPage::ripple_base` keeps the settings of the current corrector from when it became current (`Workspace::keep_ripple_base`). Ripple Node Changes to Selected Clips sends them as `before`, then clears them.
  - The menus send `grade.add`, `grade.remove`, `grade.connect`, `grade.input.remove`, `grade.alpha.add`, `grade.alpha.remove`, `grade.set` and `grade.clear`.
  - The keys of `Panel::Color` work only on the page (`Workspace::color_keys`): add, append, extract, delete, off and on, reset, and the previous and the next node.
  - The Nodes submenu of the Color menu (`Workspace::nodes_menu`) runs the same actions (`Workspace::grade_keys_struck`). Its Delete Current Node and Label Selected Node act on the current node.
  - Ctrl+D and Alt+D send one `grade.set` with `on` for each node that changes (`Workspace::switch_grade_nodes`).
  - A delete sends one `grade.remove` for each node, from the highest number down (`Workspace::delete_grade_nodes`). Thus each number stays right until its turn.
  - After a delete, the last corrector becomes the current node.
- A Clip and Timeline switch at the top right selects the grade (`GradeLevel`). In Timeline mode, the palette shows the timeline grade.
  - The switch sends `gui.page` with `grade`. `gui.state` gives the `grade`, and gives no `clip` in Timeline mode.
  - With two or more node stack layers, the switch is a menu with one item for each layer (`grade_switch`, `GradeChoice`). It sends `layer` too.
  - `EffectsPage::layer` is the shown layer. `Workspace::grade_shown` gives that layer of the clip grade (`Grade::layer`), as `GradeOf::Clip` with the layer number.
  - The dots at the bottom of the Node Editor (`layer_dots`) and Switch to Node Layer of the Nodes submenu (`layer_menu`) send the same `gui.page`.
  - A dragged layer goes into the whole clip grade before the preview (`Grade::with_layer`).
  - A thumbnail of a layer reads the tap with its number in the joined tree (`ShotPlace`, `Grade::layer_start`). A layer with no grade shows the output of the layers under it.
- The dragged grade goes to the core with `Handle::preview_pictures`, through `Workspace::graded_wanted`. Thus the viewer follows each frame of the drag.
  - A dragged timeline grade goes with `Handle::preview_grade`, through `Workspace::timeline_grade_wanted`. The player draws it in place of the grade of the plan.
- When the pointer is up, the palette sends one `grade.set` with the changed values, the `node` and `at`. Thus a drag is one undo step.
  - `at` is the playhead when the drag starts. Thus a drag during playback changes one keyframe.
  - On a corrector with keyframes, the palette shows the keyframe that a change at the playhead goes to (`GradeNode::changed_at`).
  - The dragged grade changes that keyframe and the other keyframe of its pair, as `grade.set` does (`GradeNode::change_at`).
  - The Key palette does the same with the Key Output (`GradeNode::key_output_changed_at`, `GradeNode::change_key_output_at`).
  - The Key palette does the same with the Key Input (`GradeNode::key_input_changed_at`, `GradeNode::change_key_input_at`).
  - The Qualifier palette and the Qualifier row do the same with the qualifier (`GradeNode::qualifier_changed_at`, `GradeNode::change_qualifier_at`).
  - The Key Mixer palette does the same with the mix and the Key Output (`GradeNode::mix_changed_at`, `GradeNode::change_mix_at`).
  - The Window palette and the window overlay do the same with the windows (`GradeNode::windows_changed_at`, `GradeNode::change_window_at`).
  - The dragged grade (`Graded`) stays until the playhead comes to a frame that picks a different keyframe (`GradeNode::changed_key`).
- After that, the palette shows the sent grade until the project has it. If the request fails, the palette shows the project again after a short time.
- A drag in a wheel moves the puck by the move of the pointer (manual p. 3144):
  - With Shift, the puck jumps to the pointer.
  - With Ctrl (Cmd on macOS), the drag moves the master values, as the dial does.
- The dial under a wheel adds the same amount to each value of the wheel (p. 3145).
- A double-click on a name resets its value. A drag on a name changes its value (pp. 3146, 3148).
- A Plus or Minus button of the bars sends `grade.printer` with the current node (`Workspace::printer_point`). An item of the Color menu (`Workspace::color_menu`) does the same.
- The A button of the Primaries palette, Color > Auto Color and its key send `grade.auto_color` with the current node and the playhead (`Workspace::auto_color`).
  - The Color tool of the viewer Tools works on node 1 (`Workspace::color_tools`). Auto Color sends `grade.auto_color` with `tool`. The switch sends `grade.set` with `auto_color_on`. Reset sends `grade.clear` with `auto_color`.
  - The controls and the dot show node 1 at the playhead (`GradeNode::corrector_at`), as the three requests change it there.
  - `Workspace::color_tool_button` paints the dot of the tool: red while it is on and white while it is off.
  - `Live::measuring` renders the frame on a worker thread first. The edit then reads the result from `BALANCES`.
  - A dragged grade of the same clip gets the same move. Thus the palette does not jump back.
- The Keyframes panel is at the right of the palette (`Workspace::grade_keys_panel`). Its height follows the palette, and it scrolls by itself. `GradeKeys` holds its mode, the selected keyframes, a drag and a box.
  - It has a ruler, a Master track and a track for each corrector and each Key Mixer. A clip grade also has a Sizing track. A click or a drag in the ruler moves the playhead.
  - A Dynamic keyframe is a diamond, and a Static keyframe is a dot. On the Master track, a frame is a diamond when one of its keyframes is Dynamic.
  - The All, Color and Sizing switch (`KeyMode`) sets the tracks that get a new keyframe: each track, the current node, or the Sizing track. A bar at the left marks that track.
  - An act on the Master track sends a request for the nodes and a request with `sizing` (`key_commands`). Each takes only the frames of its own keyframes.
  - Each node track has three buttons at the right of its name: Enable/Disable, Lock and Auto-Keyframe (`Flag`). A click sends `grade.set` with `on`, `locked` or `auto_key`.
  - A drag of a keyframe sends `grade.keys.move` with `by`. The drag picks the keyframe at the press, and `by` is the move of the pointer from the press.
  - A drag from an empty place draws a box in that track. The keyframes in the box become the selection, in red. A drag of a selected keyframe moves the selection of its track.
  - The menus of a track and of a keyframe send `grade.keys.add`, `grade.keys.set` and `grade.keys.remove`. The menu of a keyframe acts on the selection of its track.
  - On the timeline grade, the menu of a track also has Add EDL Marks on Tracks and Delete EDL Marks on Tracks. They send `edl` with `grade.keys.add` and `grade.keys.remove`.
  - Change Dynamic Attributes opens a window with the Start and End sliders and the curve of `Dissolve`.
  - Another clip or another grade mode clears the selection (`GradeKeys::forget`).
- On the Color page, Mark > Add Keyframe, Delete Keyframe and Delete All Keyframes act on the grade (`Workspace::grade_key_cmd`). `Workspace::grade_key_cmd_why` gives the next step.
  - Mark > Make Static Keyframe is on the Color page only (`Workspace::static_key_item`). Its key is `Action::AddStaticKeyframe`.
  - On the Color page, `Action::PreviousKeyframe` and `Action::NextKeyframe` move the playhead among the keyframes of the grade (`Workspace::grade_key_times`).
- The Dynamics Profile row of the Project Settings window sends `project.set` with `dynamics_profile`.
- The Input LUT, Output LUT and Video Monitor LUT rows of the Project Settings window (`LutRow`) set `input_lut`, `output_lut` and `video_monitor_lut` of `project.set`.
  - Each row is one dropdown of the LUT list (`luts::combo`). No LUT selected sends an empty path.
  - The Color Viewer LUT and Scopes LUT rows have one more entry after No LUT selected: Use video monitoring selection (`luts::monitor_combo`).
  - That entry sends `color_viewer_follows` or `scopes_follow`. The others send `color_viewer_lut` or `scopes_lut`.
  - Update Lists sends `luts.list` again (`Workspace::update_luts`). Each `luts.list`, also from a script, checks the LUT files of the tiles, the viewers and the players ([LUT files](README.md#lut-files)).
  - Open LUT Folder makes the LUT folder of vidcut when it is missing, and opens it (`Workspace::open_lut_folder`).
- The LUT Locations row of the General page of the Preferences window sends `preferences.set` with the whole list of `luts.folders`. Add… adds a folder, and Remove removes the selected one.

**The Inspector** (`inspector::Inspector`, `Workspace::inspector_panel`).

- It is a tab of the left panel (`LeftTab`). It draws the open Title, Subtitle and Subtitle Track sections (`Workspace::title_form`, `Workspace::cue_form`, `Workspace::track_form`).
- With a clip selected, it has three tabs (`Tab`): Video, Audio and Effects. The name of the clip and the tabs stay above the sections when they scroll.
  - Video shows the Title, Generator and picture sections and the Speed section.
  - Audio shows the sound sections and the Speed section.
  - Effects shows the effect sections.
  - A tab without sections is disabled (`tab_has`). Thus the Effects tab is disabled for a clip with no effects.
    - Resolve 21.2 shows that tab dim for such a clip. Its manual says that the panel is dimmed (p. 1150).
    - The Effects tab is also disabled while more than one clip with a picture is selected.
  - The Inspector stays on its tab while the selection has sections for it (`Workspace::settle_tabs`). Otherwise it goes to Video, or to Audio without a picture, and stays there.
    - An empty selection does not change the tab.
    - `Workspace::watch_inspector` applies these rules while the Inspector is not shown. It works only when the selection or the project changes.
  - One effect is the picked effect of the Inspector. Its name has the accent color, and only its section can be open.
    - A click on the name or the arrow of another effect picks and opens it (`Act::EffectOpen`). A click on the picked effect closes or opens its section.
    - A double-click acts as one click. Thus it opens a closed section, and does not close it again.
    - `Workspace::settle_effects` picks the first effect when the selection changes, and when the picked effect goes.
    - It picks an effect that comes to the clip, from an add or an undo. Then the Inspector also goes to the Effects tab.
    - The picked effect stays picked when its place in the order changes (`shuffled`).
    - An effect that comes to a clip that is not selected changes nothing in the Inspector.
- `Workspace::follow_selection` shows the section of the selected title or subtitle. With only several titles selected, it shows no section. A section that closes puts its changes in first.
- The In and Out fields of a cue (`Workspace::cue_times`) send one `apply`. It sets the cue, and sets or removes the cues that it overwrites. A value inside the cue next to it sends nothing (`enters_neighbor`).
- The picture fields convert between the picture and their own unit (`Field::read`, `Field::put`). The mapped size comes from `place::mapped`, with the scaling of the clip, as in an export.
  - The handles in the viewer use the same rectangle (`mapped_content`).
  - A picture from the handles, the wheel or the Inspector goes first (`Workspace::picture_wanted`). Thus the fields follow a drag in the viewer.
  - Each change is one undo step: one `picture.set`, or an `apply` of one `picture.set` for each clip. Reset sends `picture.clear`.
  - Why the `apply`: a `position` holds X and Y, so Position X goes with the Y of each clip. A crop in pixels is a different fraction of each picture.
- The Generator section (`Workspace::generator_section`) shows the rows of the first selected clip's generator.
  - A color row sends one `generators.set` when the pointer is up. Then `Recolored` shows the sent color until the project has it (`tools::landing`).
  - The Center rows of a Four Color Gradient act as the other keyed rows. A value goes with `generators.set`, and its keyframes go with `keyframes.add`. Reset removes the keyframes and sets 0.
  - The Level row of an EBU Color Bar sends one `generators.set` for each choice.
- The Equalizer section (`Workspace::equalizer_section`) shows the equalizer of the first selected clip with sound. A clip with none shows `equalizer::usual`.
  - Its header is the one of the other sections with a switch (`switched_fold`). Copy and Paste share `CopiedEqualizer` with `Workspace::track_equalizer_window`.
  - `equalizer::from_track` and `equalizer::track::from_clip` convert bands between clip and track equalizers.
  - A drag on a handle of the graph or on a field keeps the changed equalizer in a `Draft`. The pointer up sends one `clip.set` with the changed values.
  - Then the `Draft` shows the sent values until the project has them (`tools::landing`).
  - While the switch is off, the graph and the bands are disabled. The curve shows the bands as with the switch on.
- The effect sections show the effects of the first selected clip (`effect_block`). Each change is one `effects.set` for that clip.
  - A dragged value previews as a picture with the changed effect (`knob_picture`). `Picture::preview` puts a keyframe on each changed value that has keyframes (`Effect::previewed`).
  - On a value with keyframes, `knob_picture` puts a keyframe on the frame of the playhead (`Keyed::keys_of`). `effects.set` then has `at`.
  - The section shows the values of the playhead's frame (`Effect::adopted`).
  - On, Move Up, Move Down, Reset and Delete send `effects.set`, `effects.move`, `effects.reset` and `effects.remove`.
  - The Keyframe button and its ease menu send `effects.key`. Previous and Next seek (`step_effect`).
    - The button and the seeks use the keyframes of the effect (`effect_marks`, `effect_key_times`).
- `Workspace::tracker_section` shows the controls of a Tracker node.
  - The track buttons send one `motion.track` for each enabled pattern, with the `frame` and the `way`.
    - Track Reverse, Track Fwd Then Reverse and Track Forward start at the playhead, with the `way` `backward`, `both` and `forward`.
    - The One Frame buttons start at the playhead, with the `length` 1. Then they send `gui.page_time` to the next frame.
    - Escape cancels the jobs of kind `track` (`Workspace::stop_tracks`).
    - Stop Tracking asks first (`Workspace::stop_tracks_window`).
    - While a job of kind `track` runs, the Node Editor and its keys take no work (`Workspace::tracks_running`).
  - The Trim row sends `comp.set` with `pattern_trim` for the picked pattern, and the `frame` of the playhead.
  - The pattern list has a check box, the name and Delete for each pattern, and Add Pattern and Add Point. A click on a name picks the pattern.
    - Add Pattern and Add Point pick the new pattern. A delete of the picked pattern picks the row above.
    - `pattern_picked` can be one row after the last row. Thus the pick of a new pattern stays until the new pattern comes.
  - Name, X Offset and Y Offset are of the picked pattern.
  - A Point pattern also has Pattern Width, Pattern Height, Search Width, Search Height, Select Time and Channel.
    - Select Time is read-only. Go sends `gui.page_time` with it.
  - Add Pattern and Add Point send the `frame` of the page. It becomes the Select Time of the new pattern.
  - For a clip that takes motion paths (`ops::motion::takes`), a row has a menu of the subjects (`Subject::ALL`), Find, Blur and Advanced.
    - The Subject menu, Model, Quality and the Advanced rows change the find values of the Tracker (`FindValues`). Each change sends `comp.set` with `find`.
    - Why: the values stay in the project and have undo. A find from the CLI or MCP takes them too.
    - For Faces, Model is Fast or Slow (`FindModel::ALL`). For the other subjects, Find always uses Fast (`FindModel::for_subject`).
    - Quality is Faster or Better, as the Quality of Magic Mask in Resolve (p. 3286). Better sets the size `BETTER_SIDE`. Faster removes the size.
    - Advanced shows a number row for the size of the picture and for each value of the path rules (`FIND_VALUES`). The reset of a row gives the usual value.
    - A row at its usual value (`FIND_SAME`) keeps no value. Thus the usual value of a new subject applies.
    - Min Score To Start does not go below Min Score To Follow. Min Score To Follow does not go above Min Score To Start.
    - A change of Subject or a reset can put the score to follow over the score to start. Then the Inspector removes both scores (`FindValues::fitted`), and the usual scores of the subject apply.
    - Why: `comp.set` refuses such values. Thus a change of Subject is never refused.
    - Each row tells on hover what it sets, and what a lower or a higher number does.
  - Find sends `motion.find` for the Tracker (`find_request`), with `replace` when the Tracker has patterns of that subject. `motion.find` takes the other values from the Tracker.
  - Blur sends one `apply` (`page_blur`): `comp.add` of a Mosaic Blur before Media Out, and a chain of masks on its effect mask.
    - Each pattern with a path gets one mask, with `comp.set` of `connect`, Follow Size and the size `BLUR_SIZE`.
    - A pattern without a path gets no mask. Such a pattern does not move. A mask on it blurs the same box on each frame.
    - The mask is a rectangle for text, a person or a vehicle, and an ellipse for a face (`boxed`).
    - With no pattern that has a path, the button is off.
  - The live core runs an `apply` with `motion.find` as a long edit (`runs_long`): it measures on a job thread first.
  - A `motion.find` and a `motion.track` of their own run as jobs (`start_encode`, kinds `find` and `track`). The Jobs window shows each with its progress, and Cancel stops it.
  - `Workspace::ask` asks before a download when a model is not there (`model_needs`, `Finding`). `Workspace::motion_prompt` shows the question that the other local models use (`ask_download`), and `with_model` then sets `download`.
  - A name goes with `comp.set` when its field loses the focus (`Naming`). Escape drops the typed name.
  - The rows read the patterns and their paths from the shared project of the snapshot. The snapshot holds no copy of the samples.
- `Workspace::input_lut_section` shows the Input LUT row of the media of the selected clips: a dropdown of the LUT list (`luts::combo`), and Reset. Each change is one `media.set`.
  - The LUT submenu of the pool's right-click menu sends the same request (`Workspace::pool_item_menu`, `luts::menu`).
- `speed_section` sends what the Change Clip Speed window sends (`SpeedDialog::params`). `Workspace::audio_section` sends `clip.set`.
  - On a clip with speed keyframes, it shows the section under the playhead (`Paced`). `section_speed` sends `speed.set`, `speed.freeze` or `speed.reverse` there.
  - A Speed value under `Speed::RANGE` on clips with no speed keyframes goes to `Workspace::send_freeze`, which sends `speed.set` at the playhead.
  - The range of the Speed field has no bottom, so that a typed value comes through. `SpeedDialog::set_percent` limits the other values.
  - `Act::Drag` stops a drag at the start of `SpeedDialog::PERCENT`.
  - The Ease row shows `ops::speed::section_eases` and sends `speed.ease` for each clip (`Workspace::ease_sections`).
  - `speed_keys` draws the diamond and the arrows of the header. They act as the keyframe buttons of the picture and volume fields.
- `Workspace::speed_tools` draws the Speed tool of the viewer's Tools row (`Overlay::Speed`). It acts on the clip of the Tools row (`Workspace::paced_of`).
  - Its keyframe buttons and Reset go through `Workspace::inspect`, as in `speed_section`.
  - Speed and Duration keep a dragged value in the temp data of their own `egui::Ui`. Duration sends its value through `Workspace::put`.
  - Why: the Inspector's fields share one held value. With the Inspector open, two Duration fields would release the drag of each other.
  - Speed is a multiplier, and a negative value plays backward. `Workspace::send_factor` sends the direction and the speed in one request.
  - Why: a separate direction and speed would be two undo steps.
- `Workspace::stabilization_section` shows the Stabilization section for the selected clips that take a stabilization (`ops::picture::steadies`).
  - Each change sends `picture.set` with `stabilization` for all of them. Reset sends `picture.clear`.
  - A dragged number keeps its value in `Drag` until the release. Thus one drag is one undo step.
  - Stabilize sends one `picture.stabilize` for each clip whose correction does not have its values (`Stabilization::ready`).
  - `picture.stabilize` runs as a job of kind `stabilize`, as `motion.track` does. Stabilize is grey while such a job runs.
- `Workspace::reframe_section` shows the Smart Reframe section for the selected clips of video files (`ops::picture::reframable`).
  - `Reframing` keeps the Object of Interest, the Mode, the Subject, Smooth and the box in the `Inspector`. They are not in the project.
  - Reframe sends one `picture.reframe` for all the clips, through `Workspace::ask`. Thus a missing model is asked for first.
  - With Reference Point and one clip, the request has the box as `reference` and the playhead as `at`. The model to ask for is then the tracker's.
- `Workspace::reframe_controls` draws the Smart Reframe box on the viewer and moves it.
  - It shows while `Grab.reframe` is on and no other viewer tool is on (`Workspace::reframe_shown`).
  - The box is in fractions of the frame, as `reference` is. A drag changes only the `Reframing`, and sends no request.
  - `Workspace::show_reframe_tool` turns it on: from the Target button, the Smart Reframe button of the Tools row (`Workspace::reframe_tool_button`) and `gui.show`.
  - `picture.reframe` runs as a job of kind `reframe`. Reframe is grey while such a job runs.
- `section` draws the Keyframe buttons of the Transform, Crop and Composite headers. `group_values` names the values of each section, and `group_mark` lights the buttons.
  - The button and its ease menu send a request for each value (`Workspace::key_group`). Previous and Next seek (`Workspace::step_group`).
  - `Workspace::audio_section` uses `audio_group_mark`, `Workspace::key_audio_group`, `Workspace::step_audio_group` and `Workspace::reset_audio_group` for Volume and Pan.
- With several clips, `number`, `section`, `speed_section` and `Workspace::audio_section` draw no keyframe buttons. `keyed_look` turns off a value with keyframes on one of the clips.
- `key_diamond` draws each Keyframe button. It has the color `KEY_ON` when the playhead is on a keyframe. The mark on a clip with keyframes has this color too, and the clip's name starts after the mark.

**The Keyframes tab** (`keyframe_editor::Editor`, `Workspace::keyframe_panel`).

- The selection is a list of `Mark`s: a value and a source frame.
- Each row records where it drew each keyframe (`Editor::seen`). A box drag (`Boxing`) selects the marks inside it on release.
- A drag shows the moved keyframes (`Shift`) and sends one `apply` on release. The selection follows the moved frames (`Pending`).
- Mark > Move Selected Keyframes (`Nudge`, `Workspace::nudge_keys`) sends what a drag of one frame or one step sends.
- A drag finds its keyframe at the point of the press (`pressed_at`). The pointer can already be past that keyframe when the drag starts.
- Shift holds a drag on a curve point to one direction (`Lock`, `locked`). The first movement selects the direction.
- `Editor::snap_off` turns off snapping. `snapped` finds the nearest target of a drag. `Shift::snap` is the time of the white line.
- A right-click on a selected keyframe keeps the selection. `marks_eases` gives the eases of the selection. `ease_parts` makes one `keyframes.set` for each value.
- `Editor::graph` turns on the large graph (`Workspace::curve_graph`). `graphed` gives its lines, without those in `Editor::graph_off`.
  - The graph is in the place of the tracks. The rows show only their names (`row_head`).
  - `Editor::graph_active` is the curve with the points. A click on an empty part of the graph clears it and `Editor::rows`.
  - Under the graph, `Workspace::graph_keys` draws the keyframes of the active curve. It uses the code of a track (`Workspace::key_lane`).
  - `hue` gives the color of a value. Its line in the graph and the dot before its name have that color.
- `Editor::names_off` hides the names of the rows. Then the tracks or the graph take the full width (`lead`).
  - `paint_curve` draws a curve with its points. `use_curve` takes its clicks and drags. The rows under the tracks use both too.
  - `dim_curve` draws a dimmed line and returns its points. `dim_at` finds the line at a click.
- A drag on a handle also sets the other handle of the keyframe (`HandleFix`, `lined_up`). `Drag::apart` is true while Alt is down.
- A drag on the line between two keyframes is `Kind::Line`. `CurveSpots::part_at` finds the part of the curve. The drag moves the values of its two keyframes, and `shift_of` keeps their frames.
- `Workspace::add_on_line` adds a keyframe at an Alt-press on the line.
- `Drag::frozen` keeps the value scale of the curve during a drag of a handle or of the line. Why: the point under the pointer stays under it.
- The selected rows are a list of values (`Editor::rows`). A click on a row's name or on a keyframe changes them.
- Mark > Add Keyframe, Delete Keyframe and Delete All Keyframes (`KeyCmd`, `Workspace::key_cmd`) act on the selected marks or the selected rows.
  - `Workspace::key_target` takes only the rows that the open tab or tray shows.
  - `Workspace::tray_adds_speed` sends Add Keyframe to the speed keyframes when the tray is open, the Keyframes tab is closed, and no row or keyframe is selected.
  - `Workspace::key_cmd_why` gives the next step for an item that is off. The menu shows it as the tooltip.
  - `Workspace::key_menu_why` gives the step that the three items share. The menu shows it as a line under them.
  - Delete All Keyframes keeps its question in `Editor::deleting` until the user answers (`Workspace::delete_all_window`).
  - With the tab and the tray closed, `Workspace::speed_cmd` acts on the speed keyframes of the selected clips (`Workspace::speed_clips`).
  - `Workspace::speed_cmd_why` then gives the next steps.
- The Speed group shows `KeyParam::RetimeFrame` and `KeyParam::Speed`, using `Speed::keyframes`. Stills are excluded (`takes_speed`).
  - `keyframes.add` and `keyframes.remove` with `speed` or `retime_frame` edit them in `ops::speed`.
  - A speed keyframe does not move or copy (`fixed`). A change of its value sends `speed.set`.
  - `Editor::legacy_speed_mode` switches `KeyParam::Speed` between eased ramps (`Pace::instantaneous_speed`) and stepped bars (`sample_legacy_speed`, `Kind::SpeedSection`).
  - Its ease menu has Linear and Ease In and Out (`key_eases`, `ops::speed::key_ease`). It sends `keyframes.set`.
  - The value field is off when the section is frozen or plays backward. Why: `speed.set` changes only a forward section.
  - Why: a speed keyframe is a cut between two sections. Its frame and its value come from the sections.
- A press in the tab, the Keyframe Editor window or the tray gives them the keys. A press in another place takes the keys away (`Workspace::key_focus`, `Editor::focused`).
- `Workspace::keyframe_keys` reads `Panel::Keyframes` for `Action::CopyKeyframes`, `Action::CutKeyframes`, `Action::PasteKeyframes` and `Action::DeleteKeyframes`.
- With the keys, Copy and Cut send `keyframes.copy` or `keyframes.cut`. The core keeps the keyframes that come back as its clipboard, in place of the clips.
- Reverse Keyframes sends `keyframes.reverse` with the selected keyframes. The selection moves to their new frames at once (`reverse_editor_keys`).
  - `ops::keyframes::reverse` copies the keyframes, removes them and pastes them back in the opposite order, with each handle on the other side.
- Step In and Step Out send `keyframes.step`, and Loop Type sends `keyframes.loop`, with the selected keyframes of the values that take them (`ops::keyframes::takes_shape`).
  - `picked_steps` gives the step of each segment between two selected keyframes. It sets the state of the two buttons.
  - `picked_loop` gives the repeat of the first selected keyframe of each value. It sets the check mark.
  - `sample_curve` uses `keyframes::is_repeated` and `curve_runs` to draw repeated loop cycles with a broken line.
- The Flat Handle button sets `Editor::flat_off`. Each ease of the editor goes through `send_eases`, which adds `"flat": false` while it is off.
  - The core turns the handles with `keyframes::tilt` after the ease (`Picture::tilt_ease` on a picture value). A turned key has no ease mark. `keyframes::reshape` keeps the handles of a key with no ease mark.
- The tools of the graph are a `Tool` in `Editor::tool`. `hand_drag` moves the view. A click with Add Keyframes sends `keyframes.add`.
- The Shape Box is a `ShapeBox`: its times, its values and its keyframes.
  - A drag on a handle is a `Drag` of `Kind::Shape`. `scaled_of` and `skewed_of` compute the new keyframes, and `shown_lane` shows them (`Shift::scaled`).
  - On release, `commit_shape` sends `keyframes.scale` with `time`, `value` or `KeySkew`. `ops::keyframes::scale` maps them with `ops::keyframes::skew_point`.
  - `keep_shape` keeps the size of the box when its keyframes change in another way. The box takes the keyframes inside it.
- `paint_curve` draws the handles of the selected keyframes, or of all with Show Handles (`Editor::handles_all`). `tip_text` gives the curve tooltip.
- A Shift-click on a curve selects from `Editor::anchor` to the clicked keyframe (`ranged`).
- The In and Out fields of the bar (`strength_field`) send `keyframes.set` with one handle.
- With the keys, Ctrl+V sends `keyframes.paste` with the selected clips while the clipboard holds keyframes (`Snapshot::key_clipboard`). It never pastes clips there.
- Without the keys, Ctrl+V pastes no keyframes.
- `automation.copy` and `automation.cut` put their copy on the clipboard (`Snapshot::automation_clipboard`), in the place of clips, cues and keyframes. `automation.paste` without `automation` takes it.
- With the keys, Select All and Select Nothing change the selected marks, not the clips (`Workspace::select_editor_keys`).
- `clip.paste_attributes` without `from` and `copied` takes the first clip of the clipboard. The live core fills it in (`edit_at`).
  - Each copy of clips gives `Snapshot::copied_clip`: its name, the boxes to check and a count of the copies.
  - `Workspace::attributes_window` keeps the last choices for the same copy (`PasteChoice`).
- The keyframe tray (`Workspace::keyframe_tray`) draws the same track rows under the lower timeline, on its `Scale`.
  - It draws an editable block for each selected clip (`Workspace::tray_clips`). Any edit in a block calls `Workspace::switch_clip` so `Editor::clip` follows that clip (`active_tray_clip`).
  - `Editor::tab_filter`, `Editor::tray_filter` and `Editor::picked_params` keep the parameter filters (`KeyframeFilter`, `filter_lanes`, `param_menu`). `Editor::ruler` keeps the time ruler unit (`TimeRulerUnit`, `tick_step_frames`, `ruler_label`).
  - `Editor::reset_ui` restores the filter, ruler unit, graph options and open groups. `gui.keyframes` and `KeyframesState` expose these options.
  - The `Zoom X` row of a clip shows a link toggle button. A click sends `picture.set` with `zoom_link_body`.
  - `Editor::tray_graph` holds the mode of the tray. In the curve view, the tray draws the graph of the tab (`Workspace::curve_graph`) on its `Scale`.
  - `Workspace::graphing` tells whether the tab or the tray that draws shows the graph.
  - `curve_buttons`, `tool_buttons`, `height_zoom` and `curve_menu` draw the curve controls of the tab and of the tray. `Workspace::curve_acts` sends their requests.
  - The tray and the tab share one `Editor`. A selection in one shows in the other.
  - `Editor::tray` tells which of the two draws. A box, a new Shape Box (`Editor::shaping`) and the ease menu stay in the one where they started.
- On the Edit page, `EditPage::keyframes` shows the Keyframes tab in a panel at the left of the viewers, to the right of the browser.
  - `EditPage::key_window` moves the tab into the Keyframe Editor window (`Workspace::keyframe_window`).
  - `Workspace::tab_shown` tells whether the tab shows. `Workspace::tab_docked` tells whether it is in its panel.
  - A press in the window gives the keys to the tab. The `Tool` of the window is in the `Editor`.

**Silence stripes** ([spec §9](../spec/audio.md#9-audio-pp-642-649650-743744-771-773-778779)).

- `SilenceDialog` keeps the dry run of Ripple Delete Silence as `Stripe`s, and the user's edits to them (`stripe_press`, `stripe_drag`, `silence_keys`).
- A changed setting runs the dry run again, and replaces the stripes and their edits.
- A change to what the dry run reads does the same (`SilenceDialog::forget_found`), because the stripes hold timeline frames.
  - `silence_reads` tells what it reads: the place, speed and sound of the dialog's clips, their media and the frame rate.
  - Other edits keep the stripes, their edits and their undo list.
- Each change keeps the state before it (`Shot`). Ctrl+Z and Ctrl+Shift+Z step through these states (`SilenceDialog::undo`). The project's history stays as it is until Remove.
- The dialog keeps the newest states (`SHOTS_KEPT`). Why: each state holds a copy of the stripes.
- While the dialog is open, `Handle::skip` hands the stripes to the session. The session plays the timeline as Remove would leave it.

**Timeline tiles.**

- `Tiles` decodes them on `vidcut-tiles-N`. Each tile shows the source frame under its left edge (`tile_frame`), by the clip's pace (`Clip::pace`).
- A tile that is not decoded yet shows the nearest kept tile of its height (`Tiles::nearest`), else of any height (`Tiles::nearest_any_height`). Why: the filmstrip stays full while a zoom or a scroll decodes new tiles.
- The tile that shows in place of another counts as shown. Thus it does not leave memory while it shows.
- The filmstrips of the Trim Editor use the same tiles (`vidcut_core::ops::filmstrip`, `TrimAnchor`).
- The pictures of the pool use the same tiles and the same limit (`Workspace::pool_picture`). Why: pictures of media share one `Lru`.
- The aspect of a tile comes from the media's probe (`media_aspect`). Thus a thumbnail has its shape before its first picture is decoded.
- The tiles show the input LUT of the media, else the input LUT of the project (`Media::input_lut_in`, `render::media_frame`).
- A change of a media removes its tiles from memory (`Seen`). The change can be of the file, the input color space, the Alpha Mode, the input LUT or the subclip range.
  - A LUT file that changes in place removes them on each `luts.list` (`Tiles::check_luts`).
- The names of the tile files on disk hold the input color space, the Alpha Mode and the input LUT (`thumbcache::look`, `thumbcache::tile_block`).
  - The LUT part is a digest of the path, the size and the time of the file (`cube::stamp`).
  - Thus a media does not read tiles of an earlier color space, Alpha Mode or LUT.
- The pool asks for some pictures ahead (`Workspace::preload`, `Workspace::preload_strip`):
  - Each media that shows, or is within one screen of the view, asks for its small pictures (`Tiles::thumbs`, in the next item).
  - A thumbnail within one screen of the visible ones asks for its poster (`poster_frame`).
  - A row of the Filmstrip view within one screen asks for all pictures of that row.
  - Why: the number of pictures follows the screen, not the number of media.
- The pool asks for these pictures with `Tiles::prefetch`, and for the pictures that it shows with `Tiles::want`.
  - `Tiles::prefetch` does not mark a tile as shown. Thus a tile that is only ahead can leave first.
  - `Tiles::prefetch` asks for nothing while the tiles use more than `AHEAD_MEMORY`.
  - Why: the pictures ahead never push the tiles over their limit, and a tile that left is not asked for again at once.
- Each video media has a file of 24 small pictures on disk (`thumbcache::thumbs_file`, `THUMBS`, `THUMB_SIZE`):
  - `vidcut-worker-N` makes the file once for each version of the media (`make_thumbs`). It does this only while `thumbnails.disk_cache` is on.
  - A fast decode makes the pictures (`vidcut_av::thumbs::filmstrip`). It decodes only reference frames.
  - The pictures follow the input color space, the Alpha Mode and the input LUT of the media, as the viewer does.
  - The version of the media holds the same look as the names of the tile files (`thumbcache::look`). `luts.list` checks the versions again.
  - The Alpha Mode counts only for a file with an alpha channel (`thumbcache::drawn_alpha`). Why: the other Alpha Modes give the same picture without alpha.
  - The file keeps the time of the frame that each picture shows. The first picture is the first reference frame at or after the poster frame.
  - The `Snapshot` lists the media whose file is on disk (`Snapshot::thumbs`).
  - A tile worker reads the file before the tiles that wait. Its pictures go into the tiles as stand-ins at the frames of their times (`STAND_INS`).
  - A subclip uses the file of its source. Only the pictures in its range go into the tiles.
  - The stand-ins use the same `Lru` and limit as the other tiles. Thus they can leave memory.
  - `Tiles::thumbs` reads the file only when no stand-in of the media is kept.
  - A media that shows, with no kept picture, reads it at any use of memory. Thus a thumbnail shows at once also when the tiles are full.
  - Other media read it only while the tiles use less than `AHEAD_MEMORY`.
  - Why: a read cannot loop. A media that shows keeps the picture that it shows, so it reads its file once.
  - Why: a thumbnail shows its poster and the pictures of a hover at once. A decoded tile then replaces each stand-in.
- A hover over a thumbnail shows the kept picture nearest in time, of any height, until its frame is decoded.
- An `Lru` keeps the order in which the tiles were used. `Tiles::evict` removes the oldest tile until the cache is under its budget, and stops at a tile that the last paint showed. Why: each step of an eviction is one operation, with no scan of the kept tiles.
- Another `Lru` keeps the tiles that did not decode (`FAILED_KEPT`). A tile that leaves it is tried once more when it shows again.
- All workers share one `Lru` of the blocks that they read from disk (`Blocks`, `BLOCKS_KEPT`). A worker that writes a block removes it from this `Lru`.

**Imports** ([deviation X10](../deviations.md#x10-files-and-folders-dropped-on-the-window-go-into-the-open-bin)).

- Import Media, Import Media Folder and dropped files each queue a `Pick`. `Workspace::import_window` takes the picks in order.
- The paths of a drop gather until a frame brings no more. Why: winit sends each file as its own event, and a split run of numbered images would ask twice.
- `vidcut-import-drop` queues the files as one pick, and each folder as another (`PickedFolder::read`).
- A drop goes into the open bin. Why: winit does not report where files drop, and does not report drops on Wayland.

**The pool's box.**

- `Workspace::pool_box` draws the box from a drag on the background of the pool. `paint::marquee` draws it, as on the timeline.
- `BinsUi::places` holds the place of each media item that the view shows. Why: a view draws only the rows in view, and a box can reach past them.
- `Boxing` keeps the start of the box from the top of the content. Thus the start stays on its clip when the wheel scrolls the pool.
- On release, one `selection.set` carries the new selection (`boxed`).

**The pool's cards** ([spec §3](../spec/media-pool.md#3-media-pool-ch-34-pp-653675)).

- `Workspace::cards` draws the Metadata view. `cluster` gives the heading of each card, and `main_description` gives its first line. `card_row` draws each other line. Each run of one heading is a block of rows, and only the rows in view are drawn.
- `Workspace::tile_picture` draws the picture of a tile and of a card.
- `PoolView::media` gives the order. With `PoolMode::Metadata` and `PoolSort::Name`, it goes by `first_letter` and then by timecode. With `PoolMode::Metadata` and `PoolSort::Timecode`, it goes by `created` and then by timecode. `named_order` puts a clip with no value first.
  - Why: Source Tape reads the same order. Thus `pool.set` refreshes the tape when the view goes to or from the cards.

**Media details.**

- The metadata strip of the pool (`Workspace::metadata_strip`) shows what the project keeps of the chosen media (`clip_info::glance`). `pool.json` in the config folder keeps it on or off.
- Clip Info (`Workspace::clip_info_window`) adds what `media.details` reads from the file (`probe::details`).
- Its Date Created, Camera, Scene, Shot, Take and Comment rows are text fields (`Workspace::note_field`). Enter or a click elsewhere sends `media.set`, and Escape cancels.

**The Transcription window** (`TranscriptionUi`, `Workspace::transcription_window`).

- It asks the core for `analyze.words` through an `Ask`. It asks again when the `rev` of the project or the `transcribed` set changes.
- Each paragraph between pauses is one galley. On the timeline, each gap between clips is a pause too (`holes`). While playing, only the paragraphs whose current word changed are laid out again.
- `Searches`, an `Lru`, keeps the matches of the last searches. A longer search filters the matches of a shorter search that it contains.
- While the window has the keyboard focus, `TranscriptionUi::take_keys` takes its keys before the timeline's shortcuts.
- The Filler Words window opens in the Transcription window.
- Its changes go as requests, for example `media.leave_out`, `edit.ripple_delete_words` and `media.words.set`. Its cuts on the timeline ask for `quiet` edges.
- On the timeline, Cut, Copy and Paste send `edit.cut`, `edit.copy` and `edit.paste` with the range of the words. The core keeps the clips that come back as its clipboard.

**Rows that do not fit** ([spec D72](../spec/layout.md#decisions)).

- The bars of the window are each a `Row` that `Workspace::fit_row` lays out.
- It draws the items once a frame in an invisible sizing pass, to measure them. Why: the font and padding of the theme count, and a label like Jobs (2) counts.
- `hidden` finds the fewest items that go to the ⋯ menu. The `fill` of a row gets the width left, and truncates.
- The sizing pass changes nothing. `Workspace::watch_jobs` keeps the glow of the Jobs button apart from its drawing.

**Dialogs.**

- `dialog::window`, `dialog::form`, `dialog::row`, `dialog::switch`, `dialog::advanced` and `dialog::footer` build the windows (AGENTS.md, rule 12).
- `dialog::tall_row` puts the label at the top of a tall row. Why: the content does not cover the next row.
- `dialog::form_width` gives the width of a window whose fields have one width.
- The looks of Create Subtitles from Audio are tiles (`look_tiles::Tiles`). `burn::draw` draws a sample in each look. The window keeps only the textures of the looks that it shows.

**The two-up and Multi Source**: `Cells` owns their players on the UI thread. `Screens` draws them.

**Multi Source** ([spec §4.1](../spec/viewer.md#41-modes)).

- `multicam::source_grid` works out the cameras of the pool's files and closes the gaps between the files.
- `SourceContent::Multi` loads `render::camera_tape` in the source player. The plan has the active camera's files at their places and black around them. Thus the transport and the sound work as in the other source modes.
- `Live.tape` then holds the active camera's files. `Snapshot::source_at` is empty when the playhead is outside them.
- `source_media` holds the active file. `Live::sync_camera` changes it when the playhead moves.
- `Live.multi_media` keeps the active file while another source mode is open. Why: a clip open in Source Clip does not change the active camera.
- `Live.multi_marks` holds the marks of the grid, for this session. Why: a change of bin clears them, and they are not on a file.
- `Live.multi_alone` tells that one camera is open. `Live::open_camera` gives the file the marks with `SourceGrid::file_marks`. Then the ordinary source clip code draws the picture, the marks and the edits.
- `SourceGrid::part` gives the frames of an edit in the grid. `SourceParams.lead` keeps the part before the file empty.
- `SourceLining::Grid` is the reference rule of Source Overwrite in the grid. Why: it is not the rule of the Media tab.
- `Workspace::multi_view` gives each cell the frame of its file. `Workspace::camera_grid` draws the grid.

**The Multicam view** ([spec §3](../spec/media-pool.md#3-media-pool-ch-34-pp-653675)).

- `Live.multicam`, `Live.angle_tracks`, `Live.multicam_grid` and `Live.multicam_page` are states of the viewer, for this session. `viewer.set` sets them.
- `Live::shown_page` holds the page in the pages of the clip at the playhead. `MulticamGrid::pages` counts them, and `MulticamGrid::shape` gives the columns and the rows.
- `Live::follow_page` runs at each publish and before `viewer.set`. When the multicam clip at the playhead is another one, the page goes back to 1.
- `Live::shown_page` gives page 1 also before `Live::follow_page` runs. A state answer then has the page that the grid shows.
- `Live::end_multicam` ends the grid after `viewer.load` and after a match frame that opens a clip in the Source viewer.
- The grid runs on `ViewerMode::Timeline`. Thus the transport and the sound stay the timeline's.
- `multicam::multicam_at` picks the multicam clip at the playhead. `angle_cells` gives each cell the file and the frame of its angle.
- `Workspace::angle_grid` takes the cells of the page. `camera_grid` lays them out in the shape of the grid, and gives the clicked cell. An angle with no file at the playhead takes a click too.
- `angle_grid` then sends `multicam.cut` with the playhead as `at`.
- With one viewer, `Workspace::multicam_view` draws the grid in the place of the timeline. It shows all the angles, with no size menu and no pages.
- With two viewers, `Workspace::multicam_in_source` is true. `edit_viewers` then draws `Workspace::multicam_source` in the place of the idle Source viewer. The Timeline viewer stays the active viewer.
- `multicam_source` draws the row over the grid: the length of the multicam clip, its name with the angle and `timeline_title`, and its source timecode.
- In the Source viewer, `angle_controls` draws the page controls, the Audio/Video buttons and the size menu.

**The Sync Bin** ([spec §7.4](../spec/edit-functions.md#74-sync-bin-pp-708710)).

- `LeftTab::SyncBin` is only a state of the GUI. Live has no Sync Bin mode. Thus the grid runs on `ViewerMode::Timeline`, and the transport and the sound stay the timeline's.
- `multicam::sync_rows` works out the rows at a time, from the stored rows of a group or by `ruled_rows` on the timecodes. A `SyncRow` holds its files, and `media` and `frame` name the file at that time. `frame` counts the frames of the file.
- `multicam::group_of_bin` chooses the group. With two groups or more, it takes the group of the clip at the playhead.
- `ops::synced_at` gives the frame of a file at the playhead, on the frame grid of the project.
- `ops::file_start_at` gives the place of a file's strip by the clip at the playhead, because the rows follow that clip's source timecode. It takes the group of the rows, because a file of those rows can have a newer group.
- `multicam::pick` sets the source marks. The GUI then sends `viewer.load`, so the chosen camera is an ordinary source clip: its marks, scroll area and edits need nothing more.
- The player stops at the end of its plan. Thus `SyncBin` holds a playhead past the timeline's end for the GUI, and the requests take it as `at`.
- `Workspace::sync_overwrite` waits for the answer of the edit with `Ask`, because only a done edit returns to the grid.

**The Sync Clips window** ([spec §7.5](../spec/edit-functions.md#75-sync-clips-window-pp-706708)).

- `SyncClips` holds the rows in the GUI, as `GroupRow` values. Only Save Sync writes to the project, so Cancel has nothing to undo and the history has one entry.
- Auto Sync sends `multicam.layout` with `Ask`, because a sync by sound can take long and must not hold the window. `SyncClips` keeps `files`, all files at open, so a file that a drag dropped comes back.
- The pictures come from `Workspace::camera_cells`, the code of the grid. They use `Cells`, so the viewer draws no grid while the window is open. `Cells` and `Screens` grow with the number of cells.
- A file with no picture has no engine. `sync_film` draws its waveform with `wave_columns`, the code of the timeline and the pool. `camera_cells` draws a waveform symbol.
- `multicam::sync_clips_files` gives what the icon opens, a `SyncOpen`: one saved group, or the files of a new sync. It works out the rows, because fewer than two files left give no window.
- Save Sync sends all `files` to `multicam.create`. A file that no row holds thus goes on `SyncGroup.dropped`.
- `multicam::settle` is the one place for the rules of far gaps and of the earliest row. The window calls it at each change, and `multicam.set` and `multicam.create` call it on what they store.
- A clip keeps `hidden` beside `at`. A drag or a nudge works on their sum, the real time, so a closed gap can open again and the ruler keeps its labels.
- `multicam::shift_clip` moves a clip and `multicam::drop_clip` cuts the other clips of its row. The window and `multicam.place` call both. A drag works on a copy of the rows from its start, so a clip that it passes does not lose frames.
- `multicam::ruler_start` gives the base of the ruler. It reads only the timecodes of the files, so it does not change when rows move. The start of the group is a separate value.
- The sound has its own `Player`, made at the first Play, on the real output. `render::places_sound` gives it a black picture and one sound lane for each row.
- That `Player` reuses the engine's mix, which adds lanes with no scaling. `Player::set_lane_gain` silences the other lanes under Solo. Each new plan clears the gains, so `SyncClips::hear` sets them again.
- The clock of that `Player` is the window's playhead. Live does not know it, so the transport and the timeline's playhead do not move.
- `nudge_of` finds the action of each key event with `owner`, as the other shortcuts do.

**J and L with K held** ([spec D54](../spec/viewer.md#decisions)). `Shuttle` tells a tap from a hold by the time between the press and the release of a key. It gives a frame step, slow play or its stop, for the player or for Dynamic Trim.

## Themes and keys

Theme files:

- A theme is a TOML file. The built-in themes are compiled in from `crates/vidcut/themes/`.
- The user's themes are in the `themes` folder of the config dir (`themes::dir`). A user theme replaces the built-in theme of the same name.
- The `light_mode` table of a theme applies while the system is in light mode (`look::current`, watched on `vidcut-look`).

Omarchy:

- A theme with `colors_from = "omarchy"` takes `light` and its colors from the palette that Omarchy stages in `~/.local/state/omarchy/current/theme/colors.toml` (`omarchy::apply`).
- It decides light or dark as Omarchy does: `mode`, then `theme_type`, then a `light.mode` file, then the brightness of the background.
- A palette that cannot be read, or that has no background or foreground, makes the theme fail to load.
- While the chosen theme takes its colors from Omarchy, `Live` watches `~/.local/state/omarchy/current`, or its nearest parent until it exists (`omarchy::watched`).
- A change there is `Msg::OmarchyChanged`. The theme loads again when the files are quiet. Why: a theme switch is read only after it finishes.

Loading:

- The core loads the theme that `appearance.theme` names into the snapshot. It loads it again when the preferences, the themes folder or the look of the system change.
- A theme that does not load shows the default, with a notice.
- The UI applies a new theme at its next frame.

Fonts:

- The `ui` and `mono` lists of the theme each put one face first in the families of egui (`font_definitions`): the first name that loads.
- UI text then falls back to Ubuntu-Light, the Phosphor icons (`add_phosphor`), the icon and emoji fonts of egui, Geist and Hack (`add_fallback`).
- Thus a character that the face of the theme does not have comes from the first of these fonts that has it.

Keys:

- The default keys are one table, `SHORTCUTS` in `vidcut_core::shortcuts`. Each `Keys::Own` row names an `Action` and its default keys.
- `Bindings` joins the table, `Preferences.keys` and the key set in force. It gives the keys of an action and the owner of a key (`Combo`).
  - A key file can give one key to two actions of one level. `Bindings::owner` then gives no action, and `Bindings::owners` gives all.
  - That key stays taken. An action that the set does not list does not get it.
  - `shortcuts::conflicted` finds such keys in the events of a frame. `Workspace::keys` names their actions in the status line.
  - `Bindings::conflicts` lists these keys, and `Bindings::conflicting` gives the keys of one action that another action has.
- `Snapshot.bindings` holds the `Bindings`. `Live` reads them again at `Msg::PreferencesChanged`. Thus a change from the CLI reaches a running GUI.
- Help (`crates/vidcut/src/gui/help.rs`), the menus and `keys.list` show the keys in force.

From an event to an action (`crates/vidcut/src/gui/shortcuts.rs`):

- `owner` gives the action of one event. `Fired` holds the actions of the events of one frame, and `Workspace::keys` reads it.
- For Ctrl+Left, Ctrl+Right, Ctrl+Up and Ctrl+Down, `ops::beside::clip_beside` finds the clip. `Workspace::keys` sends it in a `selection.set`.
  - On the Cut page, `Workspace::keys` calls `clip_beside` with `across` off. Ctrl+Left and Ctrl+Right then stay on the track, and Ctrl+Up and Ctrl+Down start from one clip only.
  - With `linked` on the Edit page, Ctrl+Down starts from the audio clips first.
- The modifiers must be equal to the modifiers of the `Combo`.
- A modifier that a sign needs on the layout does not count. Why: Shift+0 makes the equals sign on a Nordic layout, and the binding is that sign.
- The two brackets, the comma, the period, the backslash, the semicolon and the quote also match by the place of the key. Why: on a Nordic layout these places make other signs, and the keys stay at the same place.
- The other signs fire from `Event::Text`. Why: a dead key on a Nordic layout reports `Equals` and types nothing.
- With Ctrl or Alt held, a sign that Shift changes also matches by the place of the key. Why: Alt+Shift+= reports `Plus`, and the binding is the equals sign.
- Ctrl+C, Ctrl+X and Ctrl+V reach egui as `Event::Copy`, `Event::Cut` and `Event::Paste`. `owner` reads them as those three keys. On Windows, Ctrl+Insert, Shift+Delete and Shift+Insert make the same events.

Order:

- The windows and panels take their keys first: `TranscriptionUi::take_keys`, `Workspace::sync_clips_keys`, `Workspace::history_keys`, `Workspace::sync_numbers` and `Workspace::multi_numbers`.
- `TranscriptionUi::take_keys` also reads `Panel::Transcription`. Thus a key can have one action in that window and another action in the main window.
- Then `Workspace::color_keys` takes the keys of `Panel::Color` on the Color page. Thus a key can act on the nodes there and do another action on the other pages.
- Then `Workspace::keyframe_keys` takes the keys of `Panel::Keyframes` while a keyframe view has the focus. Thus Copy, Cut, Paste and Delete bind apart from the main window.
- Delete, Delete Selected, Lift, Select all and Select nothing act on the Media Pool when `Workspace::pool_takes_keys` is true. A press in the Media tab sets `Workspace::pool_focus`, and the page must show the Media tab.
- On the Edit page, `Workspace::delete_key` sends `edit.delete` with `across`. Delete Selected (`Action::DeleteSelected`) sends `lift` there. On the other pages, it acts as Delete.
  - With edits selected, `Workspace::delete_edit` tries `ops::join` for each edit with both sides on a copy of the project. It sends the joins that work, as one step.
  - With a gap selected (`TimelineView::gap`), `Workspace::delete_gap` removes it.
  - A click on an empty part of a track selects the gap there (`gap_at`). On pages other than the Edit page, only a gap of Track 1 selects.
- `Workspace::viewer_keys` takes the viewer frame keys with `take`, after the windows that ask for an answer. Why: Esc closes the question first.
- `Shuttle` and the skim use `held`, because they need a key that stays down.
- `Workspace::ui` keeps `Workspace::asking` in `Workspace::asked` before `Workspace::keys`. Normalize Audio Levels, Set Speed Change and Change Clip Speed apply at Enter only while `Workspace::asked` is false.
  - Why: `Workspace::keys` returns while a widget has the focus, before it removes the keys of a question. A question that gives its button the focus thus keeps Enter, and Enter presses that button.
  - The question closes in the same frame, before the timeline panel draws these windows. Thus they read the value from the start of the frame.

The Keyboard Customization window:

- It is a system window of its own (`dialog::separate_window`). Its keys go to the main window in the next frame, as for the other separate windows.
- `Workspace::capture_key` runs at the start of `Workspace::keys`. While the window waits for a key, it removes every key event of the frame. Thus the key fires no action.
- `caught` gives the `Combo` of the event and its owner. A key that another action uses stays unset, and the window names that action.
- The window keeps its changes in a draft in `KeySetsUi`. `KeySetsUi::shown` gives the draft, or the keys in force when there is no draft.
  - Why: the keys in force change only at Save. The requests of a script still change them at once.
  - `KeySetsUi::save` sends `keys.save` with the keys of the draft. For a pick of a set alone, it sends `keys.use`.
  - The draft keeps a limited list of earlier drafts. `draft_keys` takes Undo and Redo from the events of the window before they go to the main window.
  - `dialog::held_window` keeps the window open on a close request while there is a draft. Then `key_sets::close_row` asks "Discard Changes?".
- `KeyboardUi` draws the on-screen keyboard under the set row, and the Active Key list under it. Both show the keys of `KeySetsUi::shown`. The list asks `Bindings::owners` at each `Panel`.
- A row whose action has a key of another action shows a warning button (`conflict_button`). A click selects that key with `KeyboardUi::select`.
- `key_sets::bar` draws the dropdown of the key sets, the Option menu and the trash button at the top. `Workspace::key_sets` sends their requests with `Ask` and reads `keys.sets` again after each one.

## From a key press to a frame

Ctrl+B splits at the playhead ([spec §8.5](../spec/editing.md#85-split-pp-646-723-950)):

```mermaid
sequenceDiagram
  participant UI as main thread (Workspace)
  participant S as vidcut-session (Live)
  participant E as engine (vidcut-play-video)
  participant V as vidcut-viewer
  UI->>S: Msg::Request edit.split, from Handle::request
  Note over S: Live::edit, OpenProject::apply<br>Store::mutate_live, Editor::apply, Store::save
  S->>S: project_changed, then Live::finish logs it
  S->>S: Live::tick, refresh_timeline, render::flatten_lanes
  S->>E: set_plan, a new motion
  S-->>UI: Live::publish Snapshot, request_repaint
  UI->>UI: Workspace::ui draws the split clip
  opt the frame's picture isn't kept
    E-->>S: on_picture, Msg::Picture
  end
  S->>V: Renderer::present
  V->>E: Player::present(now)
  V->>UI: Gate::pass wakes the UI
  UI-->>V: App::logic holds the Gate open
  V->>V: Screen::draw
  V-->>S: Msg::Presented, the motion is shown
  V-->>UI: request_repaint
  UI->>UI: Viewer::sync shows the new target
```

## Code

- `crates/vidcut/src/gui/app.rs`, `crates/vidcut/src/gui/workspace.rs`, `crates/vidcut/src/gui/export.rs`
- `crates/vidcut/src/gui/shortcuts.rs`
- `crates/vidcut/src/gui/video.rs`, `crates/vidcut-av/src/screen/gate.rs`, `crates/vidcut/src/gui/cells.rs`, `crates/vidcut/src/gui/tiles.rs`
- `crates/vidcut/src/gui/trim_strips.rs`, `crates/vidcut/src/gui/timeline/`
- `crates/vidcut/src/gui/subtitles.rs`, `crates/vidcut/src/gui/titles.rs`
- `crates/vidcut/src/gui/speech.rs`, `crates/vidcut/src/gui/retime.rs`
- `crates/vidcut/src/gui/mixer.rs`, `crates/vidcut/src/gui/bus_format.rs`, `crates/vidcut/src/gui/bus_assign.rs`, `crates/vidcut/src/gui/bus_sends.rs`
- `crates/vidcut/src/gui/vca_assign.rs`, `crates/vidcut/src/gui/vca_tracks.rs`, `crates/vidcut/src/gui/inserts.rs`, `crates/vidcut/src/gui/ducking.rs`, `crates/vidcut/src/gui/loudness.rs`
- `crates/vidcut/src/gui/dialog.rs`, `crates/vidcut/src/gui/look_tiles.rs`
- `crates/vidcut/src/gui/placing.rs`, `crates/vidcut/src/gui/inspector.rs`, `crates/vidcut/src/gui/equalizer.rs`, `crates/vidcut/src/gui/window.rs`
- `crates/vidcut/src/live/`
- `crates/vidcut/src/ipc/server.rs`, `crates/vidcut/src/ipc/registry.rs`
- `crates/vidcut/src/omarchy.rs`, `crates/vidcut/src/themes.rs`
