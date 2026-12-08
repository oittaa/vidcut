# Playback

- Playback turns the timeline or a source clip, from its playhead, into pictures in the viewer and sound.
- The live core builds a render plan. The engine in `crates/vidcut-av/src/player/` decodes and mixes the plan with the reader and the mixer of the export.
- The viewer thread draws each frame on the GPU ([the viewer thread](#the-viewer-thread)). The audio device is the clock.
- [live](live.md) has the threads around the player, and [threads](threads.md) their priorities.

```mermaid
flowchart TD
  prj["Project"] -- "render::flatten_lanes<br>render::tape" --> plan["RenderPlan<br>preview::apply_proxies"]
  plan -- "load" --> live
  subgraph session["vidcut-session"]
    live["live::player::Player<br>source and timeline"]
  end
  live -- "set_plan, seek, play, prepare" --> ctl["Control<br>Mutex + Condvar"]
  subgraph decode["vidcut-play-video"]
    run["video::run<br>VideoFrames"]
  end
  ctl -- "Snap" --> run
  run -- "Picture, Over layers" --> store["player::store::Store"]
  run -- "Msg::Picture" --> live
  live -- "Renderer::attach, present" --> pres
  subgraph viewer["vidcut-viewer"]
    pres["Player::present(now)"]
    draw["Screen::draw<br>picture.wgsl"]
  end
  store -- "Shown" --> pres
  pres --> draw
  draw -- "Gate::pass, submit" --> target["Rgba8 target"]
  draw -- "Msg::Presented" --> live
  subgraph ui["main thread"]
    sync["Viewer::sync<br>egui native texture"]
  end
  target --> sync
```

## The plan

- `render::flatten_lanes` makes the `RenderPlan` of the timeline: video pieces, audio lanes, and a `LaneTrack` for each lane.
  - A dissolve or a placed picture is a `VideoPiece::Mix`. A title is a `VideoPiece::Generated` that holds a `Generated::Title`. An adjustment clip is a `VideoPiece::Adjustment` whose `Placed` holds `Placed::adjustment`.
  - A dip to color is one clip at a time and a `Generated::SolidColor` of its color. They add up in a `place::Mix`, as the two sides of a dissolve do.
  - A Push or a Slide is one `place::Mix` that holds a `place::Mix` for each side: the outgoing side, then the incoming side. The `render::Move` holds the way, the values and the keys of the progress (`transitions::course_played`).
    - At a gap, the missing side has no layer.
    - `fs_motion` hides the lower picture across the whole frame of the upper picture. Thus the tracks below show there when the upper picture is the missing side.
  - A Smooth Cut is the outgoing side, then the incoming side with a `render::Smooth` (`Over::smooth`). The `Smooth` holds the process and the keys of the morph ([export](export.md#smooth-cuts)).
- The source viewer plays `render::tape`.
- Where the project plays proxies (spec D41), `preview::apply_proxies` puts in the video of fresh proxies. Proxy frames keep the timestamps of their sources, so the player picks the same frames. The sound stays on the originals. A clip that its upscaler cannot take stays on its original ([GPU](gpu.md)).
- Before the proxies, `Cache::apply` puts in the frames of the render cache ([the render cache](#the-render-cache)).
- After each edit or file reload, `Live::project_changed` reloads the source plan and schedules `Live::refresh_timeline_at`. Thus a burst of edits makes one plan.

## The session's player

- `live::player::Player` runs on `vidcut-session`. It keeps the plan and playhead of `PlayerId::Source` and `PlayerId::Timeline`.
- It runs one engine, for the player that shows. The engine keeps the frame of the other player ready (`Player::prepare`). Thus a switch (`Player::set_plan_at`) shows that frame at once.
  - The viewer of the other player on the Edit page shows that frame (`Player::present_prepared`).
  - The viewer thread draws it on a second `Screen`, at the size that `Viewer::sync_other` asks for. While the prepared frame is not in the store, that viewer is empty.
- `Renderer::attach` hands the engine to the viewer thread.
- A new engine comes for another sample rate, channel count, audio device or GPU. Why: its device opened at these values.
- With no device, the engine plays to a silent `PacedOutput`.
- Each seek, step, load and switch is a numbered motion.
  - `Player::present_due` asks the renderer to present when the engine has its picture, or plays.
  - The `Msg::Presented` answer marks the motion as on screen when the frame asked for was drawn. While playing, any frame counts.

## The engine

- `vidcut_av::player::Player::new` starts `vidcut-play-video` and `vidcut-play-audio`. Its audio output adds `vidcut-audio-out`.
- Its methods return at once. Each method changes `Control`, the wanted state behind a mutex and condvar.
- The threads read `Control` again at each turn. Thus a burst of seeks collapses into the last seek. A change cancels the decoding that it makes unnecessary.
- `Control` holds the plan and the `mode`: `Mode::Paused` at a frame, or `Mode::Playing` from a sample at a speed.
- It also holds the fader `trims`, the mute, a `scrub` request, a followed position (`Player::follow`) and the `prepared` frame.
- A `looping` range (`Player::set_loop`, spec D51) keeps `Mode::Playing` going past its end. The audio thread reads on from the start, and queues the `Marker` of the jump. Thus the ring and the clock run on.
- A `bounds` range (`Player::set_bounds`) holds play between two frames. It is for the Effects page.
  - Play that starts inside stops at the ends. The clock, the audio thread and the frames read ahead stop at the edge.
  - Play forward from the last frame starts at the first frame. Play backward from the first frame starts at the last frame.
  - With a `looping` range too, play goes on from the other end.
- `player::plan::Plan` gives each frame an `Id`. The `Id` names what the picture shows (file, color reading, source position, layers over it), not where it shows. Thus kept pictures survive edits that move them.
  - Each layer over it adds its level.
  - A wipe, a Push or a Slide is not in the `Id`. The `Placed` pictures of the frame hold it (`Placed::moving`). The viewer draws again when they change.
  - The incoming layer of a Smooth Cut also adds the point and the process of its morph (`Smooth::at`). Why: a change of the Ease or the Process keeps the level.
  - A generator with keyframes adds its frame in the piece. Why: its picture changes on each frame, and it has no source position.

**Decoding**

- Decoding uses the reader of the export, `VideoFrames`, with `VideoFrames::keeping`: frames at their own size.
- `VideoFrames::with_timeline` gives the reader the colors of the timeline, as in the export ([export](export.md#timeline-colors)).
  - Thus the viewer makes generators, titles, AI pictures and the frames of a Retime Process or a Smooth Cut as the export does.
  - GPU frames of the kinds that the viewer takes stay on the GPU.
- Each turn does the first of these:
  1. the viewer's frame
  2. pictures ahead in the direction of play
  3. when playing backward, whole windows from a keyframe
  4. when idle, the prepared frame and a window behind the playhead
- Each piece of the plan tells which frames the player may decode before they are asked for (`player::plan::Fill`). Where layers overlap, each layer must allow it (`Plan::fill_at`).
- A play that does not find the frame at the playhead decodes a frame ahead of the clock. The lead is the mean time of the recent seeks (`seek_cost`).
- A piece with an AI upscaler, an AI Retime Process or an AI Smooth Cut fills no frames behind the playhead (`Fill::of`, `Plan::fill_at`). Why: an AI picture takes much GPU time. For an upscaler, a frame before the current run also starts a new run ([gpu](gpu.md)).
- Such a piece gives no lead, and does not change `seek_cost`. Why: after an AI clip, a jump in another clip does not land far ahead of the clock.
- While paused in such a piece, a seek keeps only the asked frame. The player then makes only the next frame ahead (`SLOW_AHEAD`). Why: each AI picture takes much GPU time.
- The viewer's frame, play backward and steps back decode the frames that they need. The prepared frame is made with an AI upscaler too, so the next clip shows its first frame at once.
- While it plays, or while its viewer waits, the decoding thread holds a `first::Claim`. Thus jobs yield.

**Kept pictures**

- Kept pictures live in one cache for the whole process (`store::global`, a `player::store::Store`). The engine of the viewer and the engines of the two-up share it.
- The cache has a memory budget and a video-memory budget (`player.memory_mb`, `player.video_memory_mb`). `player::set_budget` sets them.
- The default video budget is a share of the memory of the GPU that decodes, with a floor (`Budget::gpu_video`, `Gpu::memory_mb`). Why: the small dedicated share of an integrated GPU does not make the budget small.
- Apple silicon has one shared budget.
- While an AI upscaler holds GPU memory, the video budget is smaller (`store::Lent`, [gpu](gpu.md)).
- The least recently used pictures go first, whichever engine decoded them. The prepared picture of each engine never goes (`Store::hold`).
- The drawings of titles and subtitles count in the memory budget. They take room from the kept pictures (`Store::keep_titles`).
- `Store::kept_run` and `Store::touch` make their ids in small batches, outside the lock. They take the lock for one batch at a time. Why: the decoding threads and the presenter wait on this lock, and a long run must not hold them up.
- An engine can show a picture that another engine decoded, by its `Id`.
- Each engine plans its decoding with its part of the budget (`Config::part`). When the last engine ends, the cache empties.

**How a picture was made**

- Each layer of a kept picture carries an `Origin`. The decoding thread writes it when it makes the layer (`VideoFrames::next_layers`).
- The `Origin` tells what made the layer (`Made`). It is one of these:
  - a source frame as it is
  - a black or colored frame, or a still image
  - a Retime Process, with the two source frames, the position between them and the time that it took
  - the nearer source frame, when a Retime Process finds a shot change between the two frames
  - a Smooth Cut, with its process, its position and the time that it took
- The number of a source frame counts from 0 at the first frame of the file.
- With an AI upscaler, the `Origin` tells the upscaler and the two sizes (`Upscaled`). When the frame needs no enlarging, it tells that the upscaler was not used.
- The `Origin` also tells when the layer was made, and how long the draw took to make it (`took`).
  - `took` is the time from the start of the layer to its picture: the decode, the upscaler and the Retime Process or Smooth Cut.
  - `Picture::took` adds the times of the layers of a picture.
- A picture from the render cache also carries the record of its frame in the cache file (`Cached`).
  - The record tells how each layer of the frame was made when the cache was written (`Making`).
  - It also holds the time of writing, as a date. Why: an `Instant` has no meaning in another process.
  - The stats panel shows these layers in place of the cached layer. The other layers of the picture stay.
  - The Render Cache row tells the time of writing.
- The stats panel shows the `Origin` of each layer of the picture on the screen (`MadeStats`). It also shows how long ago each layer was made.
  - Each picture on the screen comes from the kept pictures. Thus the age of a layer tells whether the layer was made just now or kept from earlier.
  - The layers of a dissolve can have different ages.
  - A layer without an `Origin` shows "Not recorded". When no layer has an `Origin`, the panel does not show the group.
  - Until a frame is decoded, the panel shows the `Origin` of the picture that the viewer shows in its place.
- Why: the reports of the GPU stages (`interpolate::report`, `upscale::report`) tell only their last work. That work is usually ahead of the playhead. Thus they do not tell about a paused frame or a step back.
- The panel keeps each group and each line for one second after a frame last had it (`HeldGroup`). A kept line shows no value.
  - A group keeps its widest size for one second too.
  - Why: frames that follow each other can have different lines. For example, at 50% speed with a Retime Process, every second frame is made between two source frames. Without this, the panel changes its size on each frame.

**Dissolves and placed pictures**

- The engine does not mix. A `VideoPiece::Mix` frame is one `Picture` with an `Over` (picture and weight) for each layer on top. Each layer is as decoded.
- The viewer blends the layers as it draws, in the timeline color space ([spec D50](../spec/dissolves.md#decisions)), as an export does ([export](export.md#timeline-colors)). `Shown::colors` carries that space (`RenderPlan::colors`).
- A wipe, a Push or a Slide gives the crossing of its two sides the frame of its move (`Placed::moving`, `Move::at`). The viewer wipes or moves the two sides as it draws, in the timeline color space too.
- A Smooth Cut gives its incoming layer the morphed frame, at full weight (`VideoFrames::smooth_frame`). Thus it covers the outgoing layer.
- Placed pictures ([spec D75](../spec/transform.md#decisions)) are layers of a `VideoPiece::Mix`. Their placement is not in the kept pictures.
  - `Player::present` hands the `Placed` pictures of each layer with the frame (`Shown`, `Plan::placed_at`). Thus a move or a zoom keeps the frames decoded.
  - For a Dynamic Zoom, `Plan::placed_at` moves the `Run` of each `Placed` picture to the frame.
- While pictures are dragged, `Player::preview_pictures` puts each dragged picture in place of the picture of its clip.
  - The live core then plans the timeline again with them (`Msg::PreviewPictures`), at most once each `RELOAD_EVERY`. Why: a picture that stops filling the frame needs the tracks below it decoded.

**Upscale and Retime Process**

- `Shown::scales` gives the Upscale of each layer (`Plan::scales_at`). With `viewer.upscale` on, the shader enlarges such a layer with a sharper kernel (`sharp`), by its Sharpness, where the viewer enlarges the picture.
- With an AI upscaler, `VideoFrames` runs `Source::ai_picture` for the viewer too. The viewer then gets the large upright picture of the AI upscaler.
  - With a Retime Process other than Nearest, a made frame comes from two enlarged and placed pictures ([export](export.md#which-source-frame)).
  - These two pictures always take the kernel of Upscale, as an export does. `viewer.upscale` does not change them.
  - A seek with AI Fast decodes the whole chunk first. The upscaler makes the asked frame first, and the rest of the chunk follows.
  - A seek with AI Slow starts a new stream at the asked frame. Its first picture comes after the first chunk of the stream.
  - While playing, the player skips the frames that it cannot make in time. A replay makes again the frames that it skipped.
  - The key of the kept frames holds the upscaler, the timeline size and the timeline colors (`source_key`). Why: they decide the enlarged picture.
  - Of the placement, the key holds only the size of the enlarged picture (`detail`). The largest zoom, the largest Input Sizing scale and the Dynamic Zoom set it.
  - Thus a change of Sharpness, position, crop or opacity keeps the frames. A moved clip and a cut of the piece (`VideoPiece::part`) keep them too.
  - The enlarged picture holds no placement (`Sampling::Own`). The draw places it at each frame with the Sharpness of that frame (`Plan::scales_at`).
- With `viewer.upscale` off, the live core plans the viewer without Upscale (`preview_plan`).
- With a Retime Process other than Nearest, `VideoFrames` makes the frames between the source frames for the viewer too ([export](export.md#which-source-frame)).
  - The key of such a frame holds the process, the Upscale, the placement, the timeline size and the timeline colors (`source_key`). Why: the frame is made at its placement, and the viewer draws it with that placement and its opacity.
  - Why the timeline colors: an HDR picture goes to the AI stages only in an SDR timeline, tone-mapped.
  - The `Id` also holds the exact source position (`Plan::id`). Thus each made frame is a kept picture of its own.
  - The `Id` also holds the keyframe position of the frame and the place of its Dynamic Zoom (`placed_now`). The keyframe position is in it only for a picture with keyframes or a stabilization, or a mask that follows a motion path.
  - The `Id` also holds a stamp of the box of each pattern that a mask follows at the frame (`Placed::stamp_at`). Thus a change of a sample makes the frame again.
  - Why: the made frame keeps the placement of its frame (`Sampling::Placed`), and the draw uses that placement.
  - A cut of the piece (`VideoPiece::part`) does not change these values. Thus a piece that plays in part from the cache keeps the `Id` of each frame.
  - A frame of an AI process aims ahead of the clock by the mean time of the recent made frames (`make_cost`). On the way, the player skips the frames between. Why: they would be late.
  - Ahead of the playhead, it makes only frames past the clock by the lead, and after the reader. Thus slow frames spread evenly, and the reader never seeks back.
  - A skipped frame moves the reader to its exact source time, as a made frame does (`exact_at`). Why: a step back between the two would seek.

**Titles and subtitles**

- A title is a layer of the kept picture of its frame, as a generator is ([export](export.md#titles)). `VideoFrames::title_frame` makes it on the decoding thread.
  - A title with no keyframes and no scroll has one key for all of its frames (`source_key`). Thus it does not change the `Id` of a frame.
  - An edit of a title gives its frames a new `Id`. Thus the player makes them again.
- Subtitles are not in the kept pictures. Thus an edit of a cue keeps the frames decoded.
- `player::titles` draws each `TitleBlock` of a title at the size of the plan, with `burn::title_blocks`.
  - One store keeps the drawings for all engines and exports (`Store::keep_titles`, a `ByBytes`).
  - The drawings take at most a part of the memory budget (`TITLES_PART`). Past that part, the least recently used drawings go.
  - When the budget falls, for example for an AI upscaler, the drawings go at once. A frame that needs one draws it again. The render cache does not hold them.
  - A drawing has no position and no rotation of the text. The GPU moves the text on each frame ([export](export.md#titles)).
  - Keys of the zoom of the text draw the title again on each frame. So does a title whose blocks move by different amounts.
  - All blocks of a title go into one picture before its opacity. Thus text at half opacity over the box does not show the box.
  - `burn` draws the letters of a Text title or a lower third one at a time on a `Canvas`. The exact place comes from `Title::seated_left` ([spec D65](../spec/README.md)).
  - `hinted_left` gives the hinted left edge of the first letter of each line. The block grows by it on each side, and the lines move right by it.
  - A drawing's top is on a whole pixel. A scroll moves by whole pixels.
- The live core puts a title that the user changes into the plan of the timeline (`Msg::PreviewTitle`). Thus the viewer shows it as an export does.
- Each engine and export holds the drawings of the subtitles of its frame (`HeldTitles`). The frame at the playhead and the frame of an export keep them over the budget.
  - Why: with no hold, a small budget makes the engine draw them again without end, and an export can lose a subtitle.
- `Player::present` hands each subtitle picture of a frame as a `TitleOver`, over all layers.
  - The picture is in premultiplied RGBA. A picture larger than the largest texture of the GPU goes in parts (`LetterTile`).
  - The picture is 8-bit. With its `float` field set, it is in 32-bit floats (`TitlePicture`, [export](export.md#titles)).
- `Player::set_subtitles` takes the shown track (`SubtitleView`), each cue with its color set (`Speakers::color_of`).
- `player::subtitles` draws what shows at a frame with `burn::draw`, on the decoding thread. It keeps the drawings by what they show (`subtitles::shown`), in the store of the titles.
- A subtitle that is not drawn yet shows the newest drawing.
- A cue with a `picture` is drawn alone, because the shader places it apart from the other cues. Its `TitleOver` holds one `Placed`, and the shader does the transform (`place::lettered`). Thus a keyframe does not draw it again.

## The clock

```mermaid
flowchart TD
  ctl["Control"] -- "AudioSnap" --> mix
  subgraph audio["vidcut-play-audio"]
    mix["export::audio::AudioMix<br>lanes, gains, fades, ducking"]
    stretch["Stretch<br>pitch kept"]
  end
  mix -- "samples at 1x" --> ring["Ring<br>lock-free"]
  mix -- "other speeds" --> stretch
  stretch -- "samples" --> ring
  audio -- "Marker" --> markers["Markers<br>ring position to timeline sample"]
  subgraph device["cpal callback"]
    fill["AudioSource::fill"]
  end
  ring -- "pop" --> fill
  fill -- "sound" --> speaker["speaker"]
  fill -- "record(counter, heard_at)" --> heard["Heard"]
  subgraph viewer["vidcut-viewer"]
    pres["Player::present(now)"]
  end
  heard -- "counter_at(now)" --> pres
  markers -- "sample_at" --> pres
  pres -- "Plan::id(frame)" --> store["Store"]
```

- Each time the callback of the device takes sound, `Heard::record` notes the ring position, and when that sound is heard. That is the time of the callback plus the output latency of cpal.
- Each run that the audio thread queues carries a `Marker`: from this ring position, this timeline sample, at this speed, for this play request.
- `Shared::clock_frame` chains `Heard::counter_at`, `Markers::sample_at` and the plan into the frame heard at this moment.
- Until the sound of a play request is heard, the clock stands at its start. When the ring runs dry, the clock stops.
- `Player::present` returns the kept picture of that frame. Until it is decoded, it returns the newest picture that a seek landed on, or the last picture shown.
  - That result is not exact. Its placement and subtitles are still those of this frame.
- `Player::next_change` tells when the next frame is due.
- Without a device, the silent `PacedOutput` pulls the ring in real time. Thus the clock runs.

**Why:** pictures follow the sound as it is heard, latency included. A late mix holds the picture, and the picture does not drift.

The audio device:

- `CpalOutput` plays on the device chosen in Preferences, else on the default device of the system.
- cpal can say that a stream on the default must be rebuilt, or that it lost its device (`answer`). Then `follow` on `vidcut-audio-out` opens a stream on the new default.
- The new stream plays silence until `Turns::switch` gives it the turn. Then it takes the ring where the old stream left off. Only one stream takes sound at a time.
- The old stream plays out what it holds for a moment after the new stream opens.
- When there is no default yet, as when the default is unplugged, it tries again a few times.
- A chosen device that is lost fails at once. After a failure, the viewer says so until a stream plays again.

**Why:**

- WASAPI does not move a stream to a new default ([gotchas](../gotchas.md#operating-systems-and-libraries)).
- The new stream opens before the old one stops. Thus the gap in the clock is only the difference between the latencies of the two devices. `VIDCUT_DEBUG` reports this gap.

## The viewer thread

- `Viewer::start` spawns `vidcut-viewer`. The thread wakes when the session notifies or asks, when the size changes, or when `next_change` comes due.
- The thread makes the viewer's `Gpu` before its first turn. Why: the UI thread does not wait for the pipelines, so the window shows sooner.
- `Viewer::start` gets the GPU pictures from the device alone (`screen::gpu_pictures`). Why: the player needs them before the `Gpu` is ready.
- Each turn calls `Player::present`, then `Screen::draw` into an RGBA target the size of the viewer's picture in physical pixels.
- With an SDR timeline and one layer, one render pass of `crates/vidcut-av/src/screen/picture.wgsl` draws it all.
- With an HDR or DaVinci Wide Gamut timeline, the passes draw into 32-bit floats (`Wide`), in the code values of the timeline.
  - Each layer and subtitle goes to linear light, to the primaries of the timeline, and to its curve.
  - Then `fs_screen` converts that picture to the target: BT.709, tone-mapped.
  - Thus the layers and subtitles mix in the code values of the timeline.
- With an SDR timeline and more than one layer or a composite mode, the passes also draw into `Wide`, in SDR code values. Thus a color above 1 or below 0 stays between the layers and in the composite modes. `fs_screen` then clips each value.
- An export, a proxy and a thumbnail draw with the same `Screen`, always into `Wide` (`Screen::for_export`). They write the planes of the output from there ([export](export.md#timeline-colors)).
- The drawing:
  - It fits the picture and turns it upright.
    - `place::fitted` gives the place of the picture in the frame, in parts of a pixel ([spec §13](../spec/order-of-operations.md#the-fit-to-the-timeline)).
      - It fits the display size of the upright picture. Thus the pixel aspect ratio and the rotation of a file go into the one rule.
      - The handles of the viewer use the same place.
    - `fs` covers a pixel at the edge of that place in part.
    - Where `place::no_bars_at` is true, `fs` covers each edge pixel in full ([spec §13](../spec/order-of-operations.md#the-limit-for-a-thin-bar)).
    - `Placing::new` opens the `edge` of a level where `place::no_bars` is true. The place of the picture does not change.
      - It does not open it for a crop on any side, for a Crop Softness below 0, or for a lean. Then each bar shows at its exact width.
      - `Mixes::of` opens the `edge` of a compound clip's level only when the one picture inside keeps its place (`kept`).
    - The `outset` of a leaned level moves each edge out along its normal, as measured. `fs` and `Placing::at` add it to the distance of the edge.
    - A Pitch or Yaw under `LEAST_LEAN` does not lean the picture, and gives no `outset`. It still stops the limit, as measured.
    - The Inspector counts a crop and Anchor Point X in source pixels times the fit factor, with no pixel aspect ratio (`place::crop_unit`).
    - `Placing::new` turns a picture with pixels that are not square as the measured turn of those pixels ([spec D75](../spec/transform.md#decisions)).
      - It takes the shape of one source pixel from the `Extent` and the fitted size. Thus the viewer and an export turn the picture in the same way.
      - The turn moves the point at the anchor as the measured turn does. On square pixels, that point stays in its place.
    - `Placing::new` counts a crop in whole pixels of the frame that it draws (`Fit::pixels`, [spec D75](../spec/transform.md#decisions)).
    - The rule works at the size of the draw. The size of the viewer is in whole pixels of the screen, so its shape can differ a little from the timeline. Thus a picture that fills the timeline can leave a part of a pixel in the viewer.
    - A thumbnail, a proxy and a picture for an AI upscaler draw into a size that is already rounded (`Sampling::Rounded`, `place::rounded_place`). Why: the picture must fill that size, with no bar.
  - It first converts each picture into the timeline color space, at the size of the picture (`fs_convert`, `shader_colors`). In an SDR timeline, it tone-maps HDR.
    - A picture with an input LUT takes `fs_convert_lut` (`Picture::with_lut`, [the LUT files](README.md#lut-files)).
    - Then it deinterlaces an interlaced picture (`fs_bwdif`, [gpu](gpu.md#deinterlacing-and-hdr)).
    - The converted picture is 32-bit floats. The scaling below reads it.
    - Why: the spec converts the input before the sizing ([spec §13](../spec/order-of-operations.md#13-order-of-operations-pp-287296-3407)). A conversion that is not linear gives other edges after a scale.
  - It reads the chroma of each frame at the site that the frame's chroma location gives (`chroma_site`). An H.264 or HEVC 4:2:0 frame with no chroma location is sited left, the default of these formats (`color::default_site`). Another frame with no chroma location is read as centered.
  - The viewer enlarges with one bilinear sample, and shrinks with a box of bilinear samples.
  - An export, a proxy and a thumbnail scale with the timeline or clip Resize Filter (`filter_kernel`, `resized`, `sharp_rgba`, [spec §13](../spec/order-of-operations.md#the-scaling-filter)).
    - Each pixel reads the same number of samples at any scale.
    - A pixel with no scale and a whole-pixel place reads one sample (`resamples`).
    - A scale that differs from 1 only by a rounding error counts as no scale.
      - Why: at some frame sizes, the shader's 32-bit floats give a scale just above 1. Two samples then blur each edge of the picture.
    - Above a shrink of 8:1, the filter reads the level of `halvings` where the shrink is 8:1 or less ([gotchas](../gotchas.md#resolves-renders)).
  - In an export, the kernels of Upscale widen when the picture shrinks (`sharp`).
    - They widen up to 4 times. Above a shrink of 4:1, the draw first halves the converted picture into smaller levels (`halvings`, `fs_halve`).
    - The kernel then reads the level where the shrink is 4:1 or less. The larger shrink of the two axes selects the level.
    - Why: each pixel has the same work at any shrink. A kernel that widens without a limit puts all the work of a small picture on few GPU threads.
  - Axis-aligned and quarter-turn levels resample separably in 1D passes before the draw (`ResampleSpec`, `ResampleScratch`, `fs_resample`).
    - `Pipes` shares a bounded `Lru` of CPU-built 1D tap tables (`RESAMPLE_TABLES_KEPT`, `resample_taps`). The tables fold fractional mip coordinates into integer texel weights.
    - A unit-weight axis skips the second pass (`ResamplePlan`). Two-pass work picks the smaller intermediate picture.
  - Why: the viewer must be fast, and an export must have the same picture as the spec.
  - The layers of a dissolve are more draws in the pass.
  - A placed layer maps each pixel back through its `place::Placing` level, with its soft crop edges and opacity ([export](export.md#placed-pictures)). It covers its edges in part, and goes over the layers below, premultiplied.
  - A layer with a composite mode needs the layers below it. The pass ends, and the canvas is copied (`Below`). `fs_mode` mixes the layer with that copy (`mixed`).
  - Contiguous mask layers directly below a Foreground layer pair (`mask_run`). `fs_matte_first` and `fs_matte_more` build `mattes`, and `fs_matte_fg` composites the Foreground layer. Unpaired matte layers draw as Normal.
  - A compound clip mixes its tracks first, in a picture of its own ([export](export.md#placed-pictures)).
  - The two sides of a transition add into a picture of their own (`place::Mix`). Thus a mix below 0 is not clipped before it goes over.
  - The subtitles are one more draw after the layers (`fs_title`). The `Lettering` of a placed cue holds one affine map back to the drawing (`place::lettered`, `Placing::inner`).
  - The two sides of a wipe, a Push or a Slide draw into two pictures of their own (`Moves`), each over transparent.
    - `fs_motion` then lays them over the canvas, premultiplied. `Moving::shift` gives where each side is, in pixels of the frame.
    - For a wipe, `Moving::shift` gives the way of the edge and the middle of its band along that way (`Shift::wipe`).
    - A pixel of a wipe shows the incoming side behind the band, the color inside the band, and the outgoing side ahead of it.
    - The middle of the pixel decides. Thus the edge has no smoothing, as the edges of a Push and a Slide have none.
    - A feather of a wipe mixes the two sides linearly across the band, from the incoming side to the outgoing side.
    - The sides draw without their composite modes. The `Placed` of the crossing holds one mode. It mixes the moved result with the canvas, as for any `place::Mix`.
    - Why: thus the tracks below do not move, and the motion blur does not blur them, as in Resolve ([gotchas](../gotchas.md#resolves-otio-files)).
    - Each side moves by whole pixels. The band comes from the exact edges, on top.
    - A feather fades the upper side linearly across the band. In a corner, the smaller of the two fades applies.
    - With a feather, the side that moves out never moves back. Its picture stays in place while the move is shorter than the band, and the fade keeps its place.
    - The motion blur is a box along the move, with one tap for each pixel of its length, up to 512. Taps past the frame repeat its edge pixels.
    - A Push blurs the whole result. A Slide mixes the blur in by the part of the box that the moving side covers.
    - Why: these rules give Resolve's renders within about 1 pixel ([gotchas](../gotchas.md#resolves-otio-files)).
  - With an output LUT, the draw also uses `Wide`, and `fs_lut` runs on the whole canvas after the last layer and the subtitles (`Screen::set_output_lut`, `Shown`).
    - `Plan::output_lut` loads the file when a plan first needs it.
    - A gap goes through the output LUT. Before the first picture, the viewer draws no LUT.
  - With a display LUT, the draw also uses `Wide`. `fs_lut` runs it after the output LUT, into a second canvas that only the target gets (`Screen::set_display_lut`, [LUT files](README.md#lut-files)).
  - With a scopes LUT and a scope on, `fs_lut` also draws a canvas that only the scopes read (`Screen::set_scopes_lut`).
  - With a timeline grade, the draw also uses `Wide`. The grade runs on the whole canvas before the subtitles and `fs_lut` (`Screen::set_timeline_grade`, [export](export.md#the-grade)).
- On the UI thread, `Viewer::sync` shows the target as an egui native texture.
- With a scope on, each turn also calls `Screen::scopes` after `Screen::draw` ([gpu](gpu.md#the-scopes)). `Viewer::sync_scopes` shows each scope's target in the same way.
- A present answers with the frame drawn, if it is exact. A `gui.screenshot` of the viewer reads the target back, to the pixel.
- Submissions go through `Gate::pass`. They wait until the UI thread runs `logic` or `ui`, because eframe configures the surface of the window outside these. If the UI is away for long, submissions do not wait.

**Why:**

- A surface configure fails if another thread submits at the same time.
- A present to a hidden window can block the UI thread (NVIDIA on Wayland).
- When the UI thread is away, seeks and captures go on without it.

## GPU pictures

- With `gpu.decoding` on, the reader decodes on `hw::GpuDecoder::best` where it can.
- The viewer shows the pictures of some decoders from GPU memory (`Gpu::gpu_pictures`). These pictures stay there, in the video budget. The pictures of the other decoders come down.
- [gpu](gpu.md) has the path of each decoder to the screen.
- The shader lays a picture by its Alpha Mode (`Picture::alpha_mode`, `site` in `picture.wgsl`). AYUV64 holds the alpha in its one texture. Another picture in memory with alpha has it in a fourth texture (`Picture::alpha_plane`).
  - `opacity` gives the alpha that the mode reads: 1 with None, and 1 − alpha with Invert. A picture with no alpha channel gives 1 in each mode.
  - A Premultiplied picture keeps its colors at each alpha. Only the placement multiplies them (`placed_share`). Why: spec §3 has c + b × (1 − α), so an alpha of 0 still adds the color. Thus the shader does not divide by alpha.
  - Above 1 the sum stays in the wide canvas, and the output clamps it. Why: the canvas holds values above 1 for every mix.
  - A made picture has no alpha of its own. Its alpha is a second picture (`Picture::matte`, [export](export.md#which-source-frame)). `write_matte` puts that picture in the fourth texture.
- A picture in memory in RGB or gray integers of more than 8 bits is `gbrp16le`, or `gbrap16le` with alpha (`Relayout`). The shader reads its three planes as RGB, with no matrix (`Layout::Gbrp16`).
  - Why: the conversion to YUV makes these pictures too bright ([gotchas](../gotchas.md#ffmpeg-filters-and-colors)).
  - Why planes: a 3-sample RGB picture goes through a storage buffer. The window's device limits the size of that buffer (`Slot::write_rgb`).
  - A picture of this kind with no tag has the BT.709 primaries, at each size (`Source`). A float picture has them too.
- A float picture keeps its values, also above 1 and below 0. Thus a highlight of an OpenEXR reaches the mix as the file holds it.
  - `GBRPF32LE` and `GBRAPF32LE` pass `Relayout`. Each plane goes into an `R32Float` texture (`Layout::Gbrpf32`).
  - `GBRPF16LE` and `GBRAPF16LE` pass too. Each plane goes into an `R16Float` texture, which holds a half float exactly (`Layout::Gbrpf16`).
  - The shader reads these planes as it reads `Layout::Gbrp16`. The mix is in 32-bit floats (`MIXING`).
  - `Relayout` copies a gray float picture into three equal planes, and its alpha into a fourth plane (`spread`).
  - Why not the scaler: it cuts floats to 0 to 1, in steps of 16-bit numbers ([gotchas](../gotchas.md#ffmpeg-reading-and-decoding)).
  - Why planes: one RGBA texture of 32-bit floats takes 16 bytes for each pixel. The planes take 12 bytes, or 6 bytes in half floats.
  - Why a copy for gray: the shader then reads one float layout. Gray float files are rare.
- vidcut reads the transfer of a picture only to find PQ and HLG (`hdr_of_transfer`).
  - Thus a picture with the linear transfer of an OpenEXR goes into an SDR timeline with its values as they are.
  - Resolve does the same with no color management ([spec §13](../spec/order-of-operations.md#13-order-of-operations-pp-287296-3407)).
  - An HDR timeline converts the picture as an SDR picture. A value above 1 then gives more light than SDR white, and a value below 0 gives 0.
- Another picture in memory with alpha is `yuva444p12le`. Another picture in memory in RGB or 4:4:4 is `yuv444p12le`, and a 4:2:2 picture stays 4:2:2 (`Relayout`). Why: 4:2:0 loses color detail.

## Sound

- `audio::run` reads `export::audio::AudioMix`, the mixer of the export ([export](export.md#sound)). It mixes the lanes sample-exact, with their gains, fades and speeds (spec D48).
- Fader gains (`AudioMix::set_lane_db`) and the mute go on top. While the sound is muted, the clock runs on.
- The ducking of the plan (`Dip`) goes on each lane as in an export ([export](export.md#sound)). A new plan brings its own (`AudioMix::replan`).
- Other play speeds go through `Stretch`, which keeps the pitch. To play backward, `audio::run` reads blocks forward and reverses them.
- The `Ring` holds a short queue, with one writer, one reader and no locks. A seek, pause or new plan empties it.
- The callback of cpal calls `AudioSource::fill`. It pops the ring, pads with silence and records `Heard`. It never locks or allocates.
  - Thus, while sound plays or a scrub snippet waits for room, the audio thread polls the ring. Else it sleeps until `Control` changes (`Shared::notify`).

Ducking in the preview:

- `Live::hear_ducking` hears the sources of the timeline's plan before the player gets it.
- It takes only the measurements that the core holds for the open project (`duck_kept`). The session thread reads no file.
- Opening a project empties `duck_kept`.
- It gets the rest on `vidcut-measure`, at job priority (`env::measure_duck`). That job reads the disk cache, or measures. Until then, those clips dip nothing.
- `Msg::DuckHeard` brings the results to the core, and loads the timeline again.
- A measurement that failed shows as a notice. That source is not tried again until the next `track.set` with `duck`.
- The job keeps a measured source in `duck_kept`.

The loudness meter ([spec §9](../spec/audio.md#9-audio-pp-642-649650-743744-771-773-778779)):

- The session's `Player` keeps one `loudness::Meter` (`LoudnessMeter`). It gives the meter to the engine while the engine plays the timeline (`Player::measure`).
- `audio::run` keeps each chunk that goes into the `Ring`, before the mute. It gives a chunk to the meter when `Heard` passes the end of the chunk.
  - Why: the meter then shows the sound that the user hears now.
- A seek, a pause or a new plan gives the meter the chunks that were heard, and drops the rest.
- The first chunk of a new play cuts the meter first (`Meter::cut`). Its windows start again, and what it gathered stays.
- The meter follows the rate and the channels of the engine (`Meter::fit`, `loudness_weights`).
- The GUI reads the meter from the snapshot each frame (`Snapshot::loudness`). `loudness.get`, `loudness.set` and `loudness.reset` act on the same meter.

Faders:

- A dragged mixer fader sends `mixer.preview`. `Player::preview_fader` makes the value a lane gain (`Player::set_lane_gain`). The user hears it at once, with no new plan.
- At the bottom of the fader (`fader_silent`), the lane gain silences the lane.
- A preview of a fader that is at the bottom in the plan opens its `silent` pieces and its `silent` strip (`Mixed::silent`).
- A dragged bus fader sends `mixer.preview` with the bus as its strip. `Player::preview_bus` gives the value to the engine (`Player::set_bus_fader`). The mix sets it as the gain of that bus (`AudioMix::set_bus_db`). A muted bus stays silent.
- Each new plan clears the lane gains and the bus faders.

[Audio scrubbing](../spec/viewer.md#45-other-viewer-features) (spec D42):

- A step, or a requested seek while paused, plays a short faded snippet of the sound of the frame. The newest snippet replaces a snippet that still waits.
- The moves that the session makes itself use `Player::seek_quietly`.

## The two-up

- The Trim Editor and Dynamic Trim show two frames, or four while a slip or slide runs. The Multiview Edit Preview of the Edit page does the same during a timeline drag.
  - Its one frame of the whole timeline is a cell with the plan of `render::flatten` for that frame.
- `Cells` gives each frame its own engine on the media of the clip (`render::tape`, no sound), with `ManualOutput`. The engines keep their pictures in the cache of the viewer.
- In each UI frame, `Player::follow` gives each engine its frame and the speed of the trim. The engine decodes ahead as if it plays.
- The windows behind decode on `vidcut-play-windows`: one at a time across the followed players, and none while a player moves forward.
- `Screens` draws the cells with `Screen` on the UI thread, with the viewer's `Gpu` (`Viewer::gpu`). Until the viewer thread makes it, the cells show nothing. Then the thread asks the UI for a frame.
- The submissions of the cells go through the gate of that `Gpu`. The UI thread holds the gate open in `logic` and `ui`, so they pass at once.
- Multi Source, the Sync Bin grid and the Sync Clips window use the same `Cells`. It has no limit of cells. Each engine gets one part of the cache for each cell in use, four parts at the least.
- The Sync Clips window has one more engine for its sound, on the real output. Its plan has a black picture, so it decodes no frames (`render::places_sound`).

The sound of a Dynamic Trim run:

- It comes from the viewer's own engine. The UI works out what a run plays (`heard`): a trimmed copy of the timeline.
- In the copy, the clip whose frames change under the playhead goes on past the playhead, in the direction of the run. The copy plays from the frame of that clip.
- For a slip, the copy holds that clip alone, made longer past the playhead. It plays the other way, because its media moves under the playhead against the run.
- `Handle::audition` sends the copy. `Player::audition` plays it at the speed of the run, with black pictures and no loop. Thus only its sound is decoded.
- The audition keeps the timeline's own plan and position. `Player::end_audition` puts them back, the loop too, when the run stops or a seek, play or pause comes.
- A timeline reload during the audition only replaces the kept plan.

Ripple Delete Silence:

- While Ripple Delete Silence is open, the stripes that it still cuts reach the session (`Handle::skip`). Then a play of the timeline is an audition too, with its pictures.
- `Live::play_skipping` cuts the parts from a copy of the timeline (`ops::remove_parts`), and plays the copy from the place of the playhead in it (`skipped_to`).
- A change of the stripes during play starts the play again from there (`Live::set_skipping`).
- During play, `Player::position` maps the position of the engine back past the stretches that the cuts take out (`ops::removed_time`, `unskipped`). Thus the playhead jumps what Remove closes up.
- A stripe on another track under the picture of Track 1 leaves a gap there, as Remove does. The playhead runs through the gap.

## The render cache

The render cache keeps on disk the frames that are slow to make (spec D98). The viewer plays them from there. Exports do not read it.

```mermaid
flowchart LR
  plan["RenderPlan of the timeline"] -- "Setup::reasons, Cache::keys" --> idx["Index<br>name of each frame"]
  idx -- "Cache::apply" --> shown["plan of the viewer"]
  subgraph job["vidcut-render-cache"]
    next["Cache::next"] --> write["render_cache::write<br>encode_plan"]
  end
  plan --> next
  write -- "Index::add" --> idx
```

What it renders:

- `render_cache::reasons` gives the reasons of each video piece of the plan (`Reason`).
  - `Reason::Retime` and `Reason::AiRetime` hold the `Retime`. `Reason::Upscale` holds the `Upscaler`.
  - `stats::reason_names` names them as Stats for Nerds does. The line, the Stats row and `cache.status` use these names.
- `Setup::reasons` keeps the reasons of the mode. Smart keeps all. User keeps `Reason::On`, `Reason::Effect` and the kinds that `RenderCachePrefs` turns on.
- A clip set to `ClipCache::Off` gives no `Reason::Media` and no `Reason::Upscale`. Its other reasons stay (spec D98).
- An `Effect` with `render_cache` on gives `Reason::Effect`. An effect that is off gives none.
  - A layer takes it only from its own picture (`checked_on_own`). The effects of a compound clip can work on its mix, at the draw.
- Each `VideoPiece::Source`, `VideoPiece::Generated` and `VideoPiece::Adjustment` holds `excluded` from its track. A compound clip's inner tracks take it from the track of the compound clip.
  - In User mode, an excluded piece gives no `Reason::Speed`, `Reason::Retime`, `Reason::AiRetime`, `Reason::Transition`, `Reason::Opacity` or `Reason::Composite`.
- Slow media (`Reason::Media`) are of two kinds:
  - With GPU decoding on, media of a long-GOP codec that the GPU decoder does not take (vidcut-av `render_cache::slow`).
  - The render thread checks each file once. It keeps the answer by the path of the file, until the GPU preferences change or the file leaves the project.
  - The answers come in a message that names its job. The live core drops the answers of a job that it stopped.
  - Media that the proxy rules pick (`Proxies::wants`), while the original plays.
- `Reason::Drops` is for a marked part (`Cache::marked`). It is a reason of the timeline level, and only Smart keeps it.

The two levels (spec D98):

- `Setup::levels` puts each reason of a layer at a level. `Reason::On`, `Reason::Effect`, `Reason::Media`, `Reason::Speed`, `Reason::Retime`, `Reason::AiRetime` and `Reason::Upscale` go to the clip level. The other reasons go to the timeline level.
- A reason of a layer goes to the clip level only when all these are true. Otherwise it goes to the timeline level.
  - It is a video file or a still (`lone`).
  - Its media has no alpha channel, or its Alpha Mode is None (`Setup::opaque`). Or the codec is Uncompressed 16-bit Float, ProRes 4444 or 4444 XQ, and the layer keeps no placement in its job (`Setup::keeps_alpha`).
    - Why: only the files of these codecs keep the alpha channel. Without it, the tracks below would not show through the clip.
    - A placed layer keeps no alpha in its file. Its file holds only the colors (`Look::whole`).
    - A Premultiplied layer stays out too. Why: the file keeps straight alpha, which cannot hold a color at an alpha of 0. An integer file also cannot hold a color above its alpha.
    - The file holds the alpha that the mode reads. Thus `from_file` reads it back as Straight.
  - Its clip is not set to `ClipCache::Off`. This rule does not apply to `Reason::Effect` (spec D98).
- A Retime Process works only on a video file that plays forward (`retimed`), as in the export ([export](export.md#which-source-frame)). Thus a still or a clip that plays backward keeps its placement in a job of the clip level only with a checked effect.
- `Cache::apply` puts the timeline level first. Where a frame of the timeline level is not there, it puts each found frame of the clip level in place of the layer (`from_file`).
  - The layer keeps its `placed`. The file takes the place of the media, as a proxy does. Thus the Transform and the effects work on it as on the media.
  - The layer takes the Nearest retime. A layer with a Retime Process or a checked effect also takes no `upscale`. Why: the file holds its frames as the timeline shows them.
  - A placed layer with a Retime Process or a checked effect also takes `made` (`CacheFrames`): the `Shape` of its media (`Setup::shape`). The draw then places the colors of the file as a made frame (`Sampling::Placed`).
    - The shape is that of the media. With AI Upscale, the enlarged picture has the shape of the media, with its sides rounded to whole pixels.
    - With a Retime Process, `CacheFrames` has `whole`. The draw then takes all the effects and the grade of the clip as done. Why: the file holds them all, because they come before the frames between two source frames.
    - Without a Retime Process, the draw takes the effects up to the last checked effect as done. It applies the later effects and the grade.
    - `alone` and the draw get what the file holds from one function (`render_cache::held`). Thus they cannot differ.
    - The player's key of such a frame holds the placement (`source_key`). Why: the draw takes the opacity and the composite mode from the placement of the kept picture. A change of these keeps the file.
  - With an AI upscaler and no Retime Process or checked effect, the file holds the enlarged picture. The layer then takes `Upscaler::Classic` with its Sharpness. Thus the draw uses the same kernel, and the AI upscaler does not run again.
  - `Index::run` follows the names of a file. Thus a run continues while the file holds the next name of the layer, also where a slow speed shows a frame twice.
  - A file of the clip level can hold one name many times, for example a freeze frame. `Index::add` keeps the first place of each name in the file. Thus a run starts at the start of the repeat.

The names of frames:

- The cache keeps the frame after the tracks mix.
- `Cache::keys` names each frame by a SHA-256 of its piece of one frame (`VideoPiece::part`).
  - In the piece, the fingerprint of each media takes the place of its path.
  - The piece has no clip ids and no times on the timeline. Thus a part that moves keeps its names.
  - The piece has no `ClipCache`, no `excluded` and no `render_cache` of its effects. Thus a change of these settings keeps the names.
  - `cube::stamp` takes the place of the path of an input LUT. Thus a changed file gives new names. The file of the cache holds the picture after the input LUT (`from_file`). An input LUT alone is no reason to cache.
  - The player's key of a decoded frame (`source_key`) also leaves out the `render_cache` of effects. Thus a check in Render Cache Effects does not upscale again.
  - The name also holds the `Look` (the size and the codec), the frame rate, the colors of the timeline and the version of vidcut.
- `Cache::clip_keys` names each frame of the clip level by a SHA-256 of its source frame alone (`alone`). It holds the media, the frame and the colors of the media.
  - Without a Retime Process or a checked effect, the name has no speed, no placement and no clip settings. Thus a frame that two clips show has one name.
  - With an AI upscaler and no Retime Process or checked effect, the name holds the upscaler, but not the Sharpness. Why: the Sharpness changes only the draw after the cache.
  - The name also holds the size, the colors of the timeline, the codec and the version of vidcut. The size is that of the media, or of its proxy with proxies on (`Look::longest`).
  - With an AI upscaler and no Retime Process or checked effect, the size is that of the enlarged picture (`Setup::upscaled`, vidcut-av `ai_size`). It comes from the placement and the timeline size, as in an export. Thus a zoom that changes it renders the clip again.
    - `ai_size` takes the size, the pixel shape and the rotation of the media (`Shape`). With proxies on, it takes the size of the proxy.
    - `ai_size` and the reader get the enlarged size from the same function (`enlarged`). Thus the job has the size of the enlarged pictures that playback keeps (`Kept::at`).
  - With a Retime Process or a checked effect, the size is that of the `Look`. The name also holds the `upscale` and the placement.
    - The `upscale` holds the Sharpness. Why: the job draws the Sharpness into the file (`VideoFrames::colors_frame`).
    - With a Retime Process, it also holds the Retime Process and the exact source position (`VideoPiece::exact`).
    - Thus a change of the Transform or of an effect renders a placed clip again.
    - `alone` keeps only the effects of the clip itself (`render_cache::held`). Why: the effects and the grade of a compound clip can work on its mix, at the draw.
    - Without a Retime Process, `alone` keeps the effects up to the last checked effect (`render_cache::held`). Thus a change of a later effect keeps the names.
    - Without a Retime Process, a file with a checked effect holds no grade of the clip.
    - With a Retime Process, the file holds all the effects and the grade of the clip.
    - `alone` takes the opacity and the composite mode out of the placement. Why: they change only the alpha and the mix, not the colors in the file.
- `PieceKeys` keeps the frame names of each piece in memory. vidcut does not hash a piece again when the piece only moves, for example after a ripple edit.
  - When it holds more than `KEYS_BYTES` of frame names, it removes the least recently used pieces (`ByBytes`).
  - The limit counts bytes, not pieces. An hour of video at 60 fps has 216,000 frame names, of 16 bytes each.
- `Look::of` gives the size and the codec. With proxies on, the size is that of proxies. With proxies off, the size is that of the timeline.
  - The codec is `render_cache.codec` (`CacheCodec`). With Automatic and proxies on, it is that of proxies.
- The live core takes the names from the plan before the proxies. Thus a switch of proxies finds the cache of the other `Look`.

The format on disk:

- The files are in the render cache folder of the project (`PlaybackFiles::render_cache_in`). It is `render-cache` beside the proxies, unless set.
  - The live core takes the folder of the open project (`Background::open`). A change of the folder or of the project reads the index again.
  - `cache.render` without a GUI takes the folder of its project.
- Each written run of frames gives three files with one name: `<name>.mkv`, `<name>.keys` and `<name>.made`.
  - The name is the hex of a SHA-256 of the names of its frames, cut to 16 bytes (`name_of`).
  - `render_cache::write` writes the video first, then the `.keys` file, then the `.made` file.
  - Each file goes to a temporary file first, and then takes its name (`temp::write`). Thus a reader never finds a part of a file.
  - A failed write leaves none of the three.
- The `.mkv` file is Matroska with one video stream and no sound. Its `VIDCUT_ORIGIN` tag is "render cache".
  - It holds at most 2 s of frames in a row (`Cache::next`). Each frame of the timeline has one picture, at the frame rate of the timeline.
  - `cache_encoders` gives the codec. The size is that of the `Look`, or that of the clip level.
  - With Uncompressed 16-bit Float, each frame of the stream is one OpenEXR file (`openexr::halves`). It holds the planes in half floats, in scan lines, with no compression.
    - Matroska keeps it as a QuickTime codec with the tag exr. FFmpeg's OpenEXR decoder reads it.
    - The stream has the color tags of the timeline, with full range and the RGB matrix. Why: the reader takes the transfer of an HDR timeline from the tags (`hdr_of_transfer`).
    - The colors are straight, as in each cache file. An OpenEXR file usually holds premultiplied colors. Why straight: `from_file` reads each cache file in the same way.
    - Why OpenEXR and not raw half floats: Matroska does not take raw RGB. NUT takes it, but NUT keeps no color tags. Thus an HDR cache in NUT loses its transfer.
    - Why vidcut writes the OpenEXR file: FFmpeg's `exr` encoder cuts half floats toward zero ([gotchas](../gotchas.md#ffmpeg-encoding-and-muxing)).
    - Why no compression: the codec is uncompressed (spec D98).
- The `.keys` file holds the name of each frame of the video, in order (`write_keys`).
  - Each name is 16 bytes: a SHA-256, cut to 16 bytes. The file has no header.
  - One name can come more than once, for example in a freeze frame.
- The `.made` file is JSON (`Record`). It holds the time of writing and the record of each frame.
  - `written` is the time of writing, in milliseconds since 1970, UTC.
  - `frames` has one list for each frame of the video, in order. The list has an item for each layer of the frame, from the bottom up.
  - An item is a pair: how the layer was made (`Made`), and the AI upscaler (`Upscaled`) or null. A layer without an `Origin` gives null.
  - `render_cache::write` takes these from the `Origin` of each layer that the draw made (`VideoFrames::next_made`), or of the kept picture (`VideoFrames::next_kept`).
  - The reader of an `.mkv` file that has a `.made` file reads it (`render_cache::kept`).
- Why the names and the records are in two files: `Index::scan` reads all `.keys` files at the start. The player reads a `.made` file only when its video plays. Thus the scan stays small.
- In the cache dir, the videos count in the limit of the disk cache ([the disk cache limit](analysis.md#the-disk-cache-limit)). The `.keys`, `.made` and `.marks` files do not count (`Kind::keeps`).
- Outside the cache dir, no file counts. Delete Render Cache removes them.
- Outside the cache dir, the render reads the free space of the disk before each run of frames (`system::disk`). With less than `KEEP_FREE_PERCENT` free, it stops with an error.
  - Why: a render that nobody watches must not fill a disk. In the cache dir, the limit of the disk cache keeps that space free, and removes old files to make room.

An example of a `.made` file, with one frame of one layer:

```json
{"written":1793462400000,"frames":[[[{"Between":{"retime":"frame_blend","frames":[12,13],"at":0.5,"took":{"secs":0,"nanos":3000000}}},null]]]}
```

The index:

- `Index::scan` reads the cache `.keys` files on `vidcut-render-index`, when the mode first is not Off. It removes a cache `.keys` file and its `.made` file when their video is gone. Another `.keys` file stays.
- A dry run does not scan.
  - Why: a scan can remove files. A dry run changes nothing.
  - When a dry run needs the index and no scan has ended, it reads the cache `.keys` files with `Index::read`.
  - `Index::read` removes no file.
  - A dry run does not mark the index as scanned (`Background::read_index`). Thus a later scan still removes a cache `.keys` file whose video is gone.
- The disk cache can remove a video at any time. `Cache::apply` removes from the index each file of the plan that is gone (`Index::remove`). Thus the background render makes its frames again.
- Each render starts with `Render::drop_deleted`. It removes each other file that is gone. Thus the index does not grow with deleted videos.

The jobs:

- `Cache::next` gives the next `Job` with its own plan. The draw of the export makes its frames (`encode_plan`), as for proxies.
  - At the timeline level, `render_cache::segment` cuts the plan of the timeline.
  - At the clip level, the plan holds the one layer (`clip_plan`). Without a Retime Process or a checked effect, it has no placement and the size of the media. With an AI upscaler, the plan has the size of the enlarged picture, and the layer keeps its `upscale`.
  - With a Retime Process or a checked effect, the plan has the size of the `Look`. The layer keeps its `retime`, its `upscale` and its `placed`.
  - A job of the clip level draws in the colors mode of the export (`VideoFrames::colors_only`). Thus a placed layer gives its made frames, with no edges and no alpha ([export](export.md#effects)).
  - The job of a layer with an alpha channel keeps the alpha (`Job::alpha`, `VideoFrames::keeping_alpha`).
    - Only these encoders take it (`cache_encoder`). Another encoder refuses the job. Then the next encoder takes it.
      - The CPU encoder of ProRes 4444 and 4444 XQ, in `YUVA444P10LE`.
      - The encoder of Uncompressed 16-bit Float, in `GBRAPF16LE`.
    - Why not Apple's encoder: vidcut gives it P416, which has no alpha plane.
    - The draw clears the frame to transparent and writes the alpha of the layer (`Screen::keep_alpha`).
    - The encoder writes that alpha in the alpha plane. It writes the colors without the alpha in them, as straight alpha.
  - Uncompressed 16-bit Float takes the planes from the GPU in `R16Float` textures (`fs_encode_float`). `encoded_rgb` does not clamp them. Thus the values below 0 and above 1 stay in the file.
    - The shader rounds each value to the nearest half float first (`half_rounded`). Why: a GPU can cut a float toward zero when it writes a half float ([gotchas](../gotchas.md#gpu-drivers)).
  - At the same place, the clip level renders first. Then the render goes on from there at the timeline level.
- The background render starts at the frames that playback made before the playhead (`Kept::played_from`).
  - It goes back from the playhead while the store keeps the picture of each frame.
  - Why: the render writes these frames before the memory lets them go.
- A job finds each frame that the store keeps (`Kept::at`). The draw draws the kept picture (`VideoFrames::next_kept`). Thus the frame is not made again.
  - A job of the timeline level takes the whole kept picture.
  - A job of the clip level takes the picture of its layer (`Job::layer`): the kept picture for the bottom layer, or its picture in `over`.
  - The bottom layer of a kept picture with layers over it gives a new picture of the same frame, without them (`Picture::alone`).
  - A job of the clip level takes a layer only when it holds no placement (`Sampling::Own`). Its upright size must be the size of the job.
  - Thus it takes the decoded frames of a clip with slow media or a speed, and the enlarged pictures of AI Upscale.
  - The reader decodes nothing for a kept frame (`Take::Skip`). Each source of the frame only marks that it skipped (`Source::skipped`).
  - The next frame that the job makes reads on from there (`Source::advance`). More than `DECODE_AHEAD` past the last decoded frame, the source seeks. Otherwise it decodes forward.
  - Why the limit: the same rule places a source at the start of a piece (`reads_on`).
  - A seek after a skip also ends the run of the AI upscaler. Why: the run takes the source frames in order (`miss`), and the skipped frames did not reach it.
  - The start of a piece still decodes from the keyframe to the first frame of the piece (`Source::open`, `open_next`).
  - The player keeps decoding the frames that it skips (`skip_frame`). Why: its decoder stays at the playhead for play.
  - `Kept` finds the picture by the `Id` of its frame in two plans of the timeline before the proxies. One plan has no cache, and the other has only the files of the clip level (`Cache::apply_clips`).
    - Why: where the viewer plays a layer from its cache file, the frame has another `Id`. With proxies off, the viewer has the plan with the cache.
    - The render applies the files of the clip level to its second plan when it starts. The viewer makes its plan again after each change of the cache.
    - Thus the viewer and the second plan give the same `Id` to a frame with a layer from a file of the clip level. A job can take that frame.
    - The second plan has no files of the timeline level. Why: such a frame holds the mixed tracks. A job of the clip level must not take it as the picture of one clip.
  - Where a part of a piece plays from the cache, `Cache::apply` cuts the piece of the viewer. The made frames in the rest of that piece keep their `Id`. Thus the job finds them.
  - The render reads the store without a change of its order (`Store::peek`). Thus the pictures of the viewer leave the memory in their own order.
- A job takes no kept picture in these cases (`Kept::fits`). It makes each frame.
  - A job of the timeline level has another size than the timeline, as with proxies on. Why: a made picture has the size of its plan.
  - The layer of a job of the clip level has a placement. Only a layer with a Retime Process or a checked effect keeps it in the job (`alone`).
    - The job draws the colors of that layer over the whole frame (`Look::whole`).
    - The viewer keeps the frames that fall on a source frame without the placement and the effects (`shown`). The other frames of a Retime Process hold their placement (`Sampling::Placed`).
    - The job makes the other frames itself. Why: one path that makes them keeps the render simple.
- `cache_encoders` gives the encoders, in order. The encoders that the GPU makes and plays come first (`round`).
  - With a chosen codec: the encoders that make it, with the options of its grade (`grade_options`).
    - ProRes 422: Apple's hardware (VideoToolbox), the GPU through Vulkan, and the CPU.
    - ProRes 4444: Apple's hardware when it takes 4:4:4 (`chroma_444`), and the CPU.
    - ProRes 4444 XQ: the CPU. Why: no check shows that Apple's encoder takes this grade.
    - Why Vulkan makes no ProRes 4444: the test of the encoders tries it with 4:2:2 only (`probes`).
    - DNxHR: the CPU. HEVC and AV1: the GPU, and the CPU.
    - Uncompressed 16-bit Float: FFmpeg's `rawvideo` encoder gives the planes, and vidcut writes each frame as OpenEXR. It uses the CPU.
    - No encoder of another codec takes its place. With no encoder, `render_cache::write` fails, and the background render stops with the error.
  - With Automatic and proxies on: the encoders of the proxy codec.
  - With Automatic and proxies off: ProRes 422 HQ on the GPU or the CPU, and HEVC and AV1 at a high quality on the GPU.
  - ProRes 422 HQ is vidcut's own first choice. No measurement of Resolve gives it as the format of a new project:
    - A new project in Resolve Studio 21.1.2 shows Uncompressed 10-bit, while its script setting reads apch, which is ProRes 422 HQ.
    - The one set of cache files that was read holds ap4x, which is ProRes 4444 XQ. They come from a clip with a retime.
    - The format of a plain clip's cache in that state is not known.
  - HEVC and AV1 take the values of their own choices (`grade_options`).
- `preferences.get` gives the first encoder of each codec (`cache_codecs`). Preferences shows it under Codec.

The line and the Stats row:

- `Background::apply` also makes the parts of the line (`Cache::parts`), after `Cache::apply`. Each `Part` holds its reasons and its cached frames, in runs.
  - A frame counts as cached when `Cache::apply` plays it from the cache. That is its timeline level, or else the clip level of each layer.
  - Why: the background render can still fill the clip level of a frame. The timeline level can already hold that frame.
- The parts change only when the plan is made again. The plan is made again after each edit, write, delete, scan and change of the preferences. Thus the line follows the render.
- The `Snapshot` carries the parts (`render_cache`). The timeline draws them under both rulers (`paint::cache_line`). `paint::cache_reasons` gives the reasons under the pointer.
- The timeline draws no line while it shows another project than the current one: a drag, a trim or a step of the history.
- `PlayerStats::with_cache` adds the Render Cache row for the frame on screen of the timeline. The GUI and `player.state` both call it.
  - For a picture from the cache, the Upscale group names the AI upscaler that made it, from the render cache.
    - Each `Part` keeps the Upscale of its layers for this (`VideoPiece::upscales`). Why: the plan of a cached layer has `Upscaler::Classic`.
    - A frame of the timeline level has no Upscale in the plan. A layer with a Retime Process or a checked effect at the clip level has none either. The group then takes the first AI upscaler of the part.
    - Any other layer of the clip level has `Upscaler::Classic` in the plan, where the part has an AI upscaler. The group then takes that upscaler. This also holds while the timeline level of the frame is still to render.
  - The Retime Process group names the Retime Process of a picture from the cache in the same way.
    - Each `Part` keeps the Retime Processes of its layers and its Smooth Cuts (`VideoPiece::retimes`). The player's `retimes_at` uses the same function.
    - A cached layer has the Nearest retime in the plan. Where the plan has no Retime Process, the group takes the first of the part.

The background render (`live::render_cache::Background`):

- `Background::tick` reads a `Mark` at each turn of the live core: the revision, the playhead, the play and the jobs.
- A changed `Mark`, a play, a job or a `Background::touch` is activity. Each activity stops the render at once (`AtomicBool`).
  - A stopped job can end after the next job starts. Its end message carries its `AtomicBool`, and `Background::event` ignores it unless it names the running job.
  - A change of the plan stops the render (`Background::apply`). A late end of that render does not mark the new plan done.
  - The live core touches it for the previews of a change: titles, pictures, audition, skips and the history.
- After `render_cache.after_secs` without activity, `vidcut-render-cache` starts (`Work::Job`).
  - It renders from the playhead forward, then from the start.
  - It writes one file at a time (vidcut-av `render_cache::write`), and adds it to the index (`Index::add`). The viewer then reloads the plan.
  - It uses the AI models that the viewer has loaded, with no second copy ([gpu](gpu.md#upscale)).
  - It ends when the mode has nothing left to render. An edit or a change of the preferences starts it again.
  - A frame that fails to write is left out for this plan (`Cache::block`). The render writes the other frames. The line stays red on that frame, because the index does not have it. A change of the plan tries the frame again.
  - Three failed writes in a row stop the pass. After `render_cache.after_secs` with no activity, another pass starts.
  - The error stays when a play or a seek stops the render (`Event::Problem`).
- `cache.render` in a GUI starts the render at once (`Background::render_now`). It does not wait for the time without activity.
  - It first stops a render that runs. Thus only one render writes the cache.
- Without a GUI, the CLI process renders the cache (`render_all`).
  - It makes the plan of the viewer, as the live core does (`flatten_lanes`, `shown`).
  - It scans the index, except in a dry run.
  - It finds the slow media first (`find_slow`). Thus its answer lists the parts of that media.
  - It runs the same `Render` on the thread of the request, from the start. It ends when the mode has nothing left to render.
- A dry run of `cache.render` renders nothing. Its answer is that of `Background::status`.
  - In a GUI, it does not stop a render that runs.
  - In a GUI, it lists the parts of slow media only after the background render finds that media.
    - Why: `find_slow` can read each file. A network drive that does not answer can stop the live thread for seconds.
  - Without a GUI, it does not add the project to `projects.json`.
- `cache.status` (`Background::status`) and `cache.delete` (`Live::cache_delete`) are live requests.
  - `cache.status` gives the folder of the cache.
  - All also removes the marks (`Index::clear`).
  - Except in a dry run, they scan the index on the live thread when `vidcut-render-index` has not ended. The later result of that thread is then dropped.
  - All removes each cache file in the folder (`render_caches::empty`).
    - A cache file is `drops.marks`, or a video, keys file or made file whose name is 32 hex characters.
    - A part file of one of those, left when a write stops, is a cache file too.
    - Another file stays.
  - Unused keeps the names of the open timeline (`Index::keep_only`). Clips removes the files that hold frames of the clips (`Index::drop_with`).
    - At the clip level, `Cache::names` gives only the frames of the media of each clip.
    - A compound clip gives the media of the clips in it (`otio::played_by`).
  - `deleted` in the answer is the number of videos that the request removes. All counts the videos in the folder before and after (`render_caches::videos`).
  - A dry run of `cache.delete` deletes nothing. It does not stop the render.
  - In a dry run, `deleted` is the number that a real request removes (`Index::holding`, `Index::sparing`).

Manage Render Cache (`render_caches`):

- `render_caches::remember` adds each project that the live core opens to `projects.json` in the state folder. `render_all` adds its project too.
  - The file is a JSON list of canonical paths. `remember` does not look for the files of the list.
  - Why: it runs on the live thread. A network drive that does not answer can stop a look for a file for seconds.
  - `render_caches::list` leaves out a path whose file is gone. The file keeps the path. Thus a project on a drive that comes back shows again.
- `cache.list` (`render_caches::list`) groups the projects by the folder of their render cache (`PlaybackFiles::render_cache_in`). Each group is one row.
  - Why: the files in one folder have names from their content. Thus two projects can share a file, and the folder is the unit to clear.
  - It counts the cache videos in the folder, and adds the size of the cache files.
  - `system::network` tells if a network drive holds the project file.
    - Windows: the drive type of the volume. Linux: the type of the file system. macOS: the local flag of the file system.
- `cache.clear` (`render_caches::clear`) removes each cache file in the folder of each given project (`render_caches::empty`).
  - In a GUI, the live core runs it on its thread (`Live::cache_clear`).
  - For the folder of the open project (`Background::folder`), it calls `Background::delete_all`. That stops the render and clears the index first. The render then starts again.
  - Why: the index of the open project must not name files that are gone.
  - The CLI and MCP send it to the running GUI whose open project has its cache in one of the folders (`ipc::route`, `render_caches::sharing`).
    - With no such GUI, the CLI process clears the folders. With two or more, `--instance` selects one. The other GUIs then find their files gone at the next plan.
- The window is `CacheManager`. It sends `cache.list` when it opens and after each `cache.clear`.

The marks of dropped frames:

- The engine counts the frames that it shows, and adds the `Picture::took` of each new one (`Status::frames`, `Status::making`). It also counts the late and the skipped frames.
- At each turn, the live core gives these counts to `drops::Drops::watch`.
  - It counts only in Smart mode, with the timeline playing forward at normal speed.
  - It does not count during a job, a background render, a skip of the parts or an audition.
  - It does not count while the window is hidden. The GUI tells it from the viewport state of egui (`Renderer::shown`).
  - Each start of a count, or a change of `Player::motion`, waits for one second. A seek changes `motion`.
- A second drops frames when its late and skipped frames are a quarter or more of the frames due in it.
- A stretch of such seconds ends at the next second that does not drop frames, or when the count stops. `Background::mark` then marks it when both of these are true:
  - It has 5 seconds or more.
  - Its new frames took longer to make, on average, than their frame time. Why: a second can show no new frame at all.
- `Cache::mark` marks each piece of the plan that holds a frame of the stretch. The mark is the name of the piece (`Setup::piece_name`).
  - The name is a SHA-256 of the piece after the cleaning of `Cache::keys`, cut to 16 bytes. The `Look` is in it.
  - Thus a moved piece keeps its mark. A piece with other frames, or another `Look`, has another name.
- The index keeps the marks (`Index::mark`). It writes them to `drops.marks` in the render cache folder at once.
  - The file holds the names, 16 bytes each, with no header, as a `.keys` file does.
  - The file does not count in the limit of the disk cache (`Kind::keeps`).

## Code

- `crates/vidcut-core/src/render.rs`, `crates/vidcut-core/src/duck.rs`, `crates/vidcut-core/src/preview.rs`, `crates/vidcut-core/src/render_cache.rs`
- `crates/vidcut/src/live/mod.rs`, `crates/vidcut/src/live/player.rs`, `crates/vidcut/src/live/render_cache.rs`, `crates/vidcut/src/live/drops.rs`
- `crates/vidcut/src/render_caches.rs`, `crates/vidcut/src/gui/cache_manager.rs`
- `crates/vidcut-av/src/render_cache.rs`, `crates/vidcut-av/src/proxy.rs`
- `crates/vidcut-av/src/player/`, `crates/vidcut-av/src/stretch.rs`
- `crates/vidcut-av/src/export/video.rs`, `crates/vidcut-av/src/export/audio.rs`
- `crates/vidcut/src/gui/video.rs`, `crates/vidcut-av/src/screen/`, `crates/vidcut/src/gui/cells.rs`
