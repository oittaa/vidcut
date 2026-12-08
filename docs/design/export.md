# Export

- An export turns the project into files. `export.start` names an output.
- vidcut flattens the timeline into a render plan, and decodes the plan with the player's reader. It fits each picture to the output, mixes the sound, encodes and muxes.
- `crates/vidcut/src/export.rs` resolves presets, outputs, GPU preferences and colors. The engine is `crates/vidcut-av/src/export/`.
- [playback](playback.md) shares the reader and the mixer. [gpu](gpu.md) tells what each GPU does.

```mermaid
flowchart TD
  req["export.start"] -->|"headless"| render["session::render<br>calling thread"]
  req -->|"GUI open"| job["Live::start_export<br>job thread, waits its turn"]
  render --> media["session::export_media"]
  job --> media
  job -->|"Msg::JobPlanned, JobProgress, JobDone"| sess["vidcut-session<br>jobs in the Snapshot"]
  media -->|".otio .otioz .otiod"| timeline["export::timeline<br>otio::export, bundle::write"]
  media --> prepare["export::prepare<br>Prepared: outputs and plans"]
  prepare --> colors["as_preferred, availability<br>choose_colors"]
  colors --> run["export::run<br>run_decoding_on per output"]
  run --> frames["VideoFrames, AudioMix<br>decode, mix"]
  ahead["vidcut-open<br>next source, opened ahead"] --> frames
  frames -->|"DrawIn::Picture, DrawIn::Sound"| painter["Painter on vidcut-draw<br>draw, planes, upload"]
  painter -->|"Out::Picture, Out::Sound"| writer["Writer on vidcut-encode<br>encode, mux, trailer"]
  writer -->|"rename"| out["output file"]
```

## Where the request runs

- Both paths end in `session::export_media`.
- Headless, `session::run_with` loads the project, and `session::render` runs the export on the calling thread.
- A headless run refuses `background`. Why: the export would stop with the process.
- With a GUI open, `Live::start_export` copies the project and runs the export on a job thread of its own (vidcut-j1, …).
- The job reports its planned files (`Msg::JobPlanned`), and then waits for its turn ([live](live.md#jobs)).
- A job thread runs at the lowest priority, and its decoding waits while a player plays (`first::as_job`). Why: an export never holds up the viewer.

## Preparing

`export::prepare` makes a `Prepared`: the settings and the `Output`s. Each `Output` has a plan, a path and its own settings.

- **Settings:** `settings`, a `preset`, or the default preset of the extension.
  - `set` changes fields (`apply_overrides`). `encoder` sets the video encoder. The extension sets the container.
  - A `null` in `set` takes the field out, and the field gets its default. Why: the Export page sends `null` for a field that its preset has and its settings do not.
  - The presets are `builtin_presets` and the user's TOML files (`export::presets`).
  - A preset with `turns` changes the places of its width and height on a timeline higher than wide (`Preset::settings_for`). `export::prepare` applies it for each caller.
  - The GUI applies it with `PresetInfo::on` before the Export page loads a preset. Why: the form shows the size that the file gets.
  - A preset's name is any text that is not empty. The file holds the name.
  - The file name is the preset's name when that name is short, lowercase ASCII and safe on each system (`user_preset_path`). Otherwise it is a digest of the name. Why: two names that differ only in case stay two files.
  - `export::export_preset` writes any preset to a TOML file. `export::import_preset` parses and validates a TOML file (`read_preset_file`) and saves it as a user preset.
  - `estimated_size_bytes` estimates output bytes from codec, bitrate or quality, dimensions, frame rate, audio tracks (`AudioCodec::default_bitrate`) and container overhead. `format_file_size` formats bytes as MB or GB.
  - `VideoInfo::codec_display` (`format_codec_display`) formats probed `VideoInfo.profile` and `VideoInfo.level` into names such as "H.264 High L4.0" and "Apple ProRes 422".
- **Range:** the range given, else In to Out when both marks are set, else the whole timeline ([spec §10](../spec/export.md#10-quick-export-ch-39-pp-788790-40954096-41044109)).
- **Plans:** `render::flatten` over the range. With `per_clip`, one `render::flatten_clip_with` for each clip.
  - `render::flatten_clip_with` takes `ClipExport`. With `source_resolution`, it calls `Project::set_open_size` with the media display size. With `timeline_effects`, it keeps overlapping adjustment clips, titles and generators on enabled tracks above the clip.
  - A clip of a moving picture goes to the frame rate of its media: `Project::set_open_fps`, then `ops::conform::track`.
  - An interlaced clip goes to twice its frame rate, and the plan gets `RenderPlan.fields`. Thus each field is a frame ([gpu](gpu.md#deinterlacing-and-hdr)).
  - Before the conversion, the clips move back by the part of a frame before the first source frame. Thus the file starts on that frame, and the sound stays in sync.
  - `add_subtitles` converts the cues with `ops::conform::cue`. `subtitles_beside` takes the range of the clip on the timeline (`Output.range`), at the frame rate of the timeline. The record timecode of the file counts at the new frame rate.
  - `clip_path` makes the path, separator and frame suffix of each clip file from `ExportParams`. `single_paths` does the same for a single-clip export. `expand_tags` expands `%` metadata tags in custom names and suffixes.
  - `kept_levels` gives the folders of `source_levels`, and `preserved_path_preview` formats the GUI preview. `Track::number` gives the track in the folder of `separate_folders`.
  - The frame count is the source timecode of the clip's first frame: `Media::timecode_at` plus the source frame (`render::per_frame` and `render::shown_frame`). An image sequence numbers its frames from it.
  - `check_clip_names` refuses per-clip fields without `per_clip`, single-clip fields with `per_clip`, and a `subfolder` that leaves the output folder.
  - `chosen_clips` gives the clips of `clips` or of `clip_filter`. Only these clips render. Each needs `per_clip`.
  - `ops::clip_filter::met` gives the clips of the strip that meet a filter and have a frame in the range.
  - `render::flatten` works in stages. `planned_video` makes the pictures and `planned_audio` makes the sound.
  - `cuts_of` finds the frames where the picture changes. A `render::Span` is one track between two cuts. It gives the layers of that track and what they hide (`Drawn`).
  - `uncovered` removes the layers that a higher layer hides. It also removes the layers of a compound clip that a Smooth Cut draws as one picture.
  - `piece_of` puts the layers of all tracks between two cuts into one `VideoPiece`.
  - The plan uses the sample rate and channels of the audio encoder (`resolve_audio`). Why: the sample math then agrees with the encoder.
  - A count with no default layout in FFmpeg uses the first channels of the 22.2 layout (`channel_layout`). Why: the mix needs a layout, and a stereo file then goes to the first two channels.
  - An encoder can take fewer channels. Then the export fails with the name of the encoder and the channel count.
  - An export shows the clips of removed media as Media Offline. Its report then has the note `media_offline`, with the names of the media (`Project::offline_in`).
  - Before an export, the GUI asks when a clip of the timeline uses removed media (`ask_offline`). Cancel stops the export.
- **Render Speed:** `paced` wraps the progress of `run_decoding_on`. It waits before it reports a frame that is early for `render_speed`. Why: the progress comes once for each frame, in each path of the encode.
  - The time starts at the first frame of each pass. Thus the setup of the encoders gives no frames at full speed.
  - Each frame is due one interval of the limit after the frame before. A frame that is late is due at once, and the next frame counts from it.
  - Thus a slow stretch gives no frames at full speed after it.
  - It waits in short steps (`PACE_STEP`) and stops when the export is cancelled.
  - A count that goes down starts a new pass, and the time starts again.
- **Models:** `session::export_media` first checks the models of Voice Isolation, Upscale, Retime Process and the Process of each Smooth Cut. A missing model needs `download`.

GPU preferences:

- `export::as_preferred` applies `gpu.acceleration`.
  - Off: each video encoder becomes `cpu`.
  - On: an encoder that the GPU in use does not have becomes `auto`, with a note (`encoder_changed`).
- `export::availability` lists the encoders of the GPU that work ([gpu](gpu.md#encoders)).

Colors:

- `export::choose_colors` picks the dynamic range and the bit depth that the settings leave open (spec D44).
- The dynamic range follows `RenderPlan::output_colors` when set, else `RenderPlan::colors` (`TimelineSpace`, `color::choose_output`).
  - `RenderPlan::output_space` resolves the final `TimelineSpace` of each export and writes it to `VideoEncoder::output_space`.
  - With Auto, 8 bits that are set, or that the codec or profile fixes, make the export SDR.
  - On `TimelineSpace::DaVinciWideGamut`, Auto exports HDR when most of the picture is HDR, else SDR.
- `render::timeline_colors` resolves the timeline color space, and `render::output_colors` resolves `OutputColors`. With Auto, the timeline is HDR when most of its picture is HDR.
  - A plan of the whole timeline counts its own pictures. For a plan of a range, `render::auto_colors` counts the pictures of the whole timeline.
- The bit depth:
  - HDR is 10-bit, also when 8 bits are set.
  - Else a depth that is set, or that the codec or profile fixes, wins.
  - SDR is 10-bit when more than half of the picture has 10 bits or more.
  - SDR H.264 is 8-bit. Why: few players play 10-bit H.264.
  - SDR takes 10 bits only from the encoder that an 8-bit export starts with. Why: vidcut does not move to a slower encoder for 10 bits.
  - DNxHR HQ in 10 bits becomes HQX (`ColorChoice::apply`).
- `export::choose_metadata` picks the HDR metadata, by the rules of `vidcut_core::export` (spec D46). With an SDR timeline, each picture counts as SDR.
- With `HdrValues::Manual`, `metadata::choose_manual` gives the values of `ManualHdr`, including any `DolbyVisionDisplay` preset. It looks at no source and no grade. Why: the user typed these values.
- `MetadataChoice::apply` writes each choice as given values with `HdrValues::Automatic`. Thus the encoder reads one form.
- With a grade or a LUT in the plan (`RenderPlan::changes_light`), `metadata::choose_graded` takes nothing from the sources. Why: a grade or a LUT changes the light of the picture.
  - A grade counts only when it has keyframes or `Graded::of` gives passes (`Grade::is_active`). The grades inside compound clips count too.
  - It keeps the mastering display and the light that the user gives. The report says this.
  - Without given light, the choice says that the output frames give it (`metadata::FROM_OUTPUT`). The plan shows this.
  - An asked HDR10+ or Dolby Vision gets a line that says that the grade drops it (`metadata::GRADED_DROPS`).
  - The report, the job details and a line under the Include menu of the Export page show that line (`graded_drops`).
- Before the export, `export::choose_colors` measures the light of those output frames (`export::output_light`).
  - `output_light` draws each frame as the encode does (`frames_of`). It uses the same decoder, draw, grades, LUTs and burned subtitles.
  - It uses the sizes of the export and the pixel format of the first encoder (`encode::resolve_video`).
  - The frames come back to memory. `light::made_level` measures them with `light::Meter` on up to four threads. It keeps only the highest light and the highest frame average so far.
  - The source files use the same math (`measure_with`). `light::level_of` gives MaxCLL and MaxFALL for both.
  - `MetadataChoice::measured` puts the values into the choice. The report says that they come from the output frames.
  - `export::run_decoding_on` does the same when it chooses the metadata itself.
  - Nothing keeps the result. Why: any edit can change the frames.
- An export first measures the light that the files do not state (`Lights::analysis`), and caches it.
  - The GPU measures the HDR pictures that stay on the GPU ([gpu](gpu.md#the-light-meter)).
  - A generator has no file. Thus it adds no light (`light::sampled`).

The plan:

- `export.plan` measures nothing. It returns `export::describe`, with `auto` from `export::auto_picks`.
- `export::auto_picks` sets each automatic setting (encoder, passes, bit depth, range, metadata) back to auto, one at a time. `choose_output` and `encode::resolve_video` then choose it again.
  - Why: the "auto (…)" of the Export page names what auto picks, whatever the user chose instead.
- The plan reads the GPU encoders whenever GPU acceleration is on. Why: auto can pick one while the CPU is chosen.

## Choosing an encoder

`encode::video_encoders` lists the candidates in order:

| `video.encoder` | Candidates |
|---|---|
| `auto` | the encoders of the GPU in use that passed detection, in the platform's order, then the CPU's |
| NVENC, VAAPI, AMF, QSV, VideoToolbox | that one; an error tells why it cannot encode |
| `cpu` | the first CPU encoder of the codec that this FFmpeg has (`parts`) |

- The export takes the first candidate that opens. Why: a detected encoder can fail, for example when NVENC has no free session.
- Quality or bitrate, profile and depth become the options of each encoder. `bit_depth` 10, `main10` or HDR give 10 bits.
- Only the first candidate that vidcut can use gets the `speed`. Why: encoders name their speeds differently.
- The encoder records the speed and profile that it takes (`Chosen`). `export.plan` returns them, and the Export page shows them.

**Two passes** (spec D45):

- A bitrate, or `passes` set to 2, asks for two passes.
- x264, x265 and libvpx-vp9 encode the range twice (`Passes::TwoRuns`). The first run keeps statistics and drops its packets. The statistics go in a hidden folder beside the output (`temp::dir`), or in memory for libvpx.
- libsvtav1 also encodes the range twice, with its statistics in memory. It needs libavcodec 62.24.100 or newer, read at run time (`encode::cpu_runs_twice`).
  - Below that version, `libsvtav1` makes one pass. Why: FFmpeg 8.0 ignores the pass flags ([gotchas](../gotchas.md#ffmpeg-encoding-and-muxing)).
  - Both runs have a closed GOP (`encode::pass_flags`). Why: SVT-AV1 makes two passes only with a closed GOP.
  - It refuses `first_pass` `full`. Why: SVT-AV1 sets the settings of its first pass itself.
  - The Export page has no First Pass row for libsvtav1. When a plan with `full` fails, the page shows the row. Thus the user can set `fast` again.
- NVENC makes two passes inside one encode (`Passes::TwoInside`).
- The other encoders make one pass. With a bitrate alone, they encode in one pass. With `passes` set to 2, `encode::passes` refuses them, and `auto` goes on to the next candidate.

## Encoding one output

- `export::run` calls `run_decoding_on` for each output in turn.
- With GPU decoding on, the export has a GPU decoder of its own (`GpuDecoding::own_decoder`).
- The export writes a hidden file beside the output (`temp::file`), and renames it on success. An error or a cancel removes the hidden file ([model](model.md#the-vidcut-file)).
- `encode` opens the muxer and both encoders. It starts the `Writer` on `vidcut-encode`, behind a bounded channel.
  - Why: an encoder that waits on the GPU does not hold up the drawing of the next pictures.
- With video, `encode` moves the `Painter` onto `vidcut-draw`, behind a bounded channel (`DRAW_AHEAD`). `first_run` and `output_light` do the same.
  - Why: the export thread decodes the next frame while `vidcut-draw` draws the current frame and reads its planes.
- The export thread loops over the frames. `VideoFrames::next_ready` decodes the layers, and `AudioMix::read_tracks` mixes the sound.
- `draw_loop` draws each picture, runs `Feed::fed` and forwards pictures, sound and copied packets to `Writer` in order.
- The writer encodes, puts the HDR metadata into the packets, and interleaves them. At the end, it flushes the encoders and writes the trailer.

**HDR metadata:**

- Static values go to the encoder and to the container. x265 repeats them at each keyframe.
  - FFmpeg copies the side data of the encoder (`set_on_encoder`) into the boxes of the file. Thus the SEI and the boxes hold the same values.
- `hdr` puts HDR10+ into each HEVC or AV1 frame. Why: the FFmpeg encoders do not do this.
- With `HdrValues::Manual` and `ManualHdr::hdr10plus`, `output_hdr10plus_shots` measures rendered frames per shot (`primary_shots`, `light::made_shots`). `Feed` writes each shot's `ShotHdr10Plus` payload into its frames.
- `dovi` writes Dolby Vision for all HEVC and AV1 encoders, including GPU encoders.
  - `dovi::adapt_decoded_frame` reshapes Profile 5 frames to `GBRPF32LE` PQ BT.2020 and adapts Profile 5 and Profile 7 metadata to Profile 8.1. Profile 5 hardware frames transfer to memory for reshaping while Profiles 7, 8 and 10 stay on the GPU.
  - `Feed::fed` keeps valid source metadata on matching frames and synthesizes Level 1 metadata (`dovi::synthesize`) for gaps, generators and other clips.
  - `libx265` and `libsvtav1` write Dolby Vision natively (`encode::native_dolby_vision`). Other HEVC and AV1 encoders write the stream configuration (`dovi::attach_stream_config`) and packet RPU (`dovi::insert_dolby_vision`).

**Export Alpha** ([spec §10](../spec/export.md#10-quick-export-ch-39-pp-788790-40954096-41044109)):

- `VideoSettings::holds_alpha` tells which settings have alpha. `validate` refuses `video.alpha` for the others.
- With it off, the canvas starts black, and each frame is opaque. Thus the file has no alpha channel. The pixel formats are:
  - ProRes 4444 and 4444 XQ: `YUV444P10LE` on the CPU and `P416LE` on VideoToolbox.
  - TIFF: `RGB24` or `RGB48LE`.
  - OpenEXR: `GBRPF32LE`.
- With it on, `VideoFrames::writing_alpha` starts the canvas transparent. The pixel formats are:
  - ProRes 4444 and 4444 XQ: `YUVA444P10LE` on the CPU and `AYUV64LE` on VideoToolbox.
  - TIFF: `RGBA` or `RGBA64LE`.
  - OpenEXR: `GBRAPF32LE`.
- A black piece is then a picture with an alpha of 0 (`VideoFrames::clear`). Thus a gap is transparent.
- The canvas holds premultiplied colors. `pixel_at` in `picture.wgsl` takes the alpha out before it converts the colors of the output. Why: a transfer curve gives another color for a premultiplied color.
  - `AlphaOut::Straight` writes that color.
  - `AlphaOut::Premultiplied` multiplies it by the alpha again.
  - `VideoSettings::alpha_modes` gives the modes of a format. OpenEXR takes only `AlphaOut::Premultiplied`, and `validate` refuses Straight with it.
- A composite mode over a part with alpha (`mode_mixed`) mixes with the color below as far as that part shows. Over nothing, the color stays as it is.

**Image sequences** ([spec §10](../spec/export.md#10-quick-export-ch-39-pp-788790-40954096-41044109)):

- `Container::image_sequence` is true for TIFF and OpenEXR.
- A packet of FFmpeg's `tiff` encoder is one whole file.
  - For deflate TIFF, FFmpeg writes raw strips (`compression_algo` `raw`) because FFmpeg ignores zlib levels ([gotchas](../gotchas.md#ffmpeg-encoding-and-muxing)).
  - `tiff::Writer` compresses those strips with `flate2` at `compression_level` (or `TIFF_ZIP_LEVEL`) and writes a Deflate TIFF.
- An OpenEXR does not use FFmpeg's encoder ([gotchas](../gotchas.md#ffmpeg-encoding-and-muxing)):
  - FFmpeg's `rawvideo` encoder gives the float planes of each frame. Thus the choice of encoder, the stream and the report stay as for other formats. The report names `rawvideo`.
  - `openexr::Writer` writes each file with the `exr` crate, in scan lines from the top down.
  - `openexr::chosen` gives the half or float samples and the compression from the profile.
  - DWAA and DWAB take `compression_level`, or `DWA_LEVEL`.
  - ZIP1 and ZIP16 use `openexr::zip_level` (`EXR_ZIP_LEVEL` for unset or 0) and write scanline chunks with `flate2` through `exr::block::write`.
  - A half sample is the nearest half float to the 32-bit value.
  - Each channel has `quantize_linearly` off, as OpenEXR's channels have by default.
- `FrameFiles` writes the packets to a temporary folder beside the output, and `Writer::end` moves them to their names. Thus a cancelled export leaves no frames and keeps the old ones.
- `Output::named` reads the name of the last frame file before the encode. Thus a name that the system refuses stops the export before the encode, and not at the move.
- `Output::taken` reads the folder once. It checks only the files whose names end in a number of the export. Why: a check of each frame file costs one call to the system for each frame, on each `export.plan`.
- For a Premultiplied TIFF, `FrameFiles` changes the ExtraSamples tag of each file to associated alpha ([gotchas](../gotchas.md#ffmpeg-encoding-and-muxing)).
- `set_timecode` writes the start timecode metadata into `mp4`, `mov` and `mkv` files when `Numbering` has `timecode` on and `can_mux_timecode` accepts the rate.
- `openexr::Writer` writes the timeline timecode and the frame rate (`frames_per_second`) in each OpenEXR header. It omits the timecode when `Numbering` has `timecode` off.
  - `packed_timecode` packs the timecode, as two digits for each field.
  - The frame digits count at most 30 numbers in each second. Above 30 fps, 2, 3 or 4 frames in a row share one number. Why: Resolve writes this ([spec §10](../spec/export.md#10-quick-export-ch-39-pp-788790-40954096-41044109)).
  - Bit 15 marks the second frame only where 2 frames share a number.
- The muxer is `null`. Why: FFmpeg's image muxer takes a pattern, and a percent sign in a folder name would break the pattern.
- `ExportSettings::numbered_file` and `ExportSettings::frame_file_with` make each frame name with its separator and suffix. `ExportSettings::numbering` makes the `Numbering` of an output.
- `VideoSettings::image_bits` gives the depth from the profile. `ColorChoice` reports it.
- `carries_hdr` is true for both, because their files hold the code values of the timeline. The FFmpeg encoders write no HDR tags and no HDR metadata.
- OpenEXR planes are `R32Float` and use `fs_encode_float`. `encoded_rgb` does not clamp them when the transfer does not change. Thus a value above 1 stays in the file.
- A TIFF is 8 or 16 bits, so its values stop at 1.

Sources:

- `VideoFrames` reads the pieces in order. A piece of the same file keeps its decoder.
- While the current piece encodes, `Ahead` opens the next file on `vidcut-open`, seeks, and decodes the first frame.
- Each layer of a dissolve reads its own file.
- A `VideoPiece::Generated` has no file. `VideoFrames::generated_frame` makes its frame at the size of the plan.
  - `Generated::at` gives the `generators::Pattern` of a frame. A gradient with keyframes gives a new pattern on each frame.
  - `slate::draw` draws the box and the sign of `Pattern::Offline`. `burn::line_coverage` lays out its words with the fonts of the titles. `slate::put_text` puts them on the frame.
  - A Solid Color in an SDR timeline is RGB24.
  - Each other frame is RGBAF32LE, in 32-bit floats with an alpha of 1. It holds the code values from `generators::draw`, with the tag of the timeline colors (`screen::held::tag`).
  - Why: Resolve draws its generators in 32-bit floats ([spec §8.17](../spec/generators.md#817-generators-p-766)).
  - The screen takes the frame as one `Rgba32Float` texture (`Layout::Rgbaf32`). Thus the shader reads it as RGB, with no unpack pass.
  - `VideoFrames` keeps the last patterns. Why: two generators under a dissolve need two frames.

Notes:

- The export tells its listener on the thread what it does (`vidcut_av::progress::Noting`):
  - the color choice
  - each video encoder that did not open, and why
  - the encoders that opened, and the loudness gain
  - each source file, with its `Decoding`
- The report of a headless run keeps the failed encoders (`tried`) and the files (`sources`).
- The error of a video encoder that does not open (`open_video`) names the encoder and the output size. Then it gives the reason from FFmpeg.
  - The error does not say that the size is the cause. Why: the error code does not tell the cause, and the FFmpeg codec data holds no size limits.
- [live](live.md#jobs) tells how a job collects the notes.

## Additional outputs

[Spec §10.1](../spec/export.md#101-export-page-pp-41034132) gives the behavior. `ExportParams::more_outputs` holds a `MoreOutput` for each additional output.

- `MoreOutput::path` gives the file: the name of `output` with the extension of its container, in the folder of `output` or in its `folder`.
- `MoreOutput::settings` makes the `ExportSettings` of an additional output from those of output 1. It is the one place that decides them.
  - The frame size, the use of proxies, the HDR metadata, the alpha and the frame numbers come from output 1.
  - The HDR mode comes from output 1 when the codec carries HDR, or when output 1 is SDR. Else it is Auto.
  - The audio of output 1 goes in when the container takes that codec (`Container::takes_audio`). Else the file has no audio.
  - The `quality` of output 1 goes in. The encoder of the additional output applies it.
  - With a `bitrate` on output 1, the quality and the bitrate are not set. Thus the codec gives its default quality.
  - Why: the measurements show the audio and the quality of output 1 in each output. They show no bit rate of output 1 in another output.
- `written_twice_in` finds two outputs with the same path, including a single-clip `subfolder` on output 1. It compares the paths part by part, in lowercase. Why: Windows and macOS do not see the case of a name, and Windows takes both / and \ between folders.
  - `refuse_written_twice` refuses them in `render.add` and `render.update` (`queue::existing`), and in `export.start` (`session::export_media`).
  - `export.plan` gives only the note `written_twice`. Why: Add stays on, and the GUI shows the measured prompt at Add.
- `prepare` puts the additional outputs in `Output::more`, as `export::More`.
  - `more_outputs` refuses `per_clip`, `video.bypass_reencode` and two runs of the encoder. Why: these cases are not measured.
  - `more_refused` holds these rules. The Export page uses it too, and shows its own short text for each `MoreRefused`.
  - Two runs are two passes (`passes` 2, or a bitrate with no `passes`) with encoder `cpu` and H.264, H.265 or VP9. AV1 makes two runs when its CPU encoder is libsvtav1 with libavcodec 62.24.100 or newer.
  - With encoder `auto`, `encode` refuses two runs when the chosen encoder makes them. NVENC makes its two passes in one run.
- `choose_once` and `measure_outputs` choose the colors and the metadata of each additional output, as for output 1.
- `Output::taken` and `Output::named` check the files of all outputs. Thus "Replace Existing File?", the `existing` of a dry run and `render.start` cover each file.

One render writes all outputs:

- `run_decoding_on` takes the additional outputs as `vidcut_av::export::More`. Each gets its own hidden file (`temp::file`), which is renamed on success.
- `encode` opens output 1. Then `open_more` opens each additional output: its muxer, its video encoder, its audio encoder, its subtitle streams and its header.
  - Each has its own hardware frames (`Handoff`). Why: two encoders cannot share one frames pool.
  - An additional output encodes in one pass. `encode` refuses additional outputs when output 1 encodes two runs.
- `VideoFrames::also` gives the `MoreOut` of each additional output to the `Drawer`. The picture is drawn once.
- `Drawer::more_frames_matching` then calls `Screen::encoded_in` once for each additional output, with its pixel format, its HDR target, its written size and its sink.
  - Each output has its own `Writing`: the alpha layout, the written size, the scaled picture and the `Encoded` buffers.
  - Why: the buffers of one output are not made again for each frame of another output.
- `VideoFrames` keeps the dynamic metadata of all outputs. `dress` gives each frame only the HDR10+ and Dolby Vision of its own output.
- Each output has its own `Writer` on its own `vidcut-encode` thread. `draw_loop` sends each picture to each writer, and the samples to each writer with audio.
- `encode` returns a `Report` for each file. `export::run` puts them all in the report of the export.
- The job gives the files of the additional outputs in `JobOutput::more`. The job details show a Writes row for each. The other notes and details are those of output 1.

## Bypass re-encode

[Spec §10](../spec/export.md#10-quick-export-ch-39-pp-788790-40954096-41044109) gives the rule. `VideoSettings::bypass_reencode` turns it on.

**What the export can copy:**

- `plan_copies` checks the whole output first. When the export can copy nothing, it gives the reason in the `BypassNote`.
- `Copying::new` walks the pieces of the plan. `copyable` takes a piece that shows one file with no change:
  - a `VideoPiece::Source` that fills the frame, with no map of its scaling (`Placed.mapped`)
  - with `video.alpha`, a `VideoPiece::Mix` of one such source over black
- `File::open` checks each file once against the `Output`: codec, size, pixel layout, profile, colors, field order, pixel shape and rotation.
  - A file that does not match goes into the `Refused` list with its reason.
- Each piece that copies gives a `Span` of timeline frames. A burned-in subtitle cue cuts its frames out of the span.

**Which packets:**

- `Span::target` gives the target time of a timeline frame, as `VideoFrames` finds the source frame ([which source frame](#which-source-frame)).
- `Span::at` gives the last timeline frame that shows a source time.
- `Copying::run_at` starts a run at the first start frame of the span at or after the timeline frame (`Bits::starts`).
- `Copying::next` reads the packets in decode order and holds them in groups.
  - A group is complete when the next packets of the file all come after it in time.
  - It looks at as many packets as the decoder delay of the file, plus a margin.
- A source frame shows on the timeline frames from the one after the `Span::at` of the frame before it, to its own `Span::at`.
  - A frame with no such timeline frame ends the run. Thus a gap in a file of variable rate holds a frame, and a skipped frame ends the copy.
- A packet at or after the end of the span ends the run. Thus a frame that needs such a packet is encoded.
- Leading pictures before the start frame are dropped.
- `Copying::end` gives the timeline frame after the last copied frame. The export encodes from there.

**The bitstream:**

- `Bits` holds what the first packet of a run needs:
  - H.264 and HEVC: the parameter sets of the file. The packets change from NAL units with lengths to Annex B.
  - The first packet gets the parameter sets after its access unit delimiter, if it has no SPS.
  - In HEVC, a CRA in the first packet becomes a BLA. Why: then a decoder drops the RASL pictures, which use frames before the cut.
  - AV1: the sequence header of the file, after the temporal delimiter.
  - VP9, ProRes and DNxHR: nothing.
- In MP4 and MOV, the sample entry is `avc3` or `hev1`. Why: each run of frames carries its own parameter sets.
- A copied packet gets a PTS on the frame grid of the timeline. Its DTS keeps the distance from PTS to DTS of the source.
- `Copying::time_base` gives a stream time base that holds each frame of the timeline and each time of the files exactly. Matroska uses 1/1000.

**The encoder:**

- The export thread sends `DrawIn::Cut` before a run, and `DrawIn::Packet` for each copied packet. `draw_loop` forwards them as `Out::Cut` and `Out::Packet`, with the sound of each frame in order.
- `VideoFrames::skip` moves the decoders past the copied frames.
- At `Out::Cut`, the writer drains the encoder and drops it. An encoder that got no frame is dropped without a drain.
- The next picture opens a new encoder (`Reopen`) with the same settings and GPU frames. Thus each encoded run starts with an IDR ([gotchas](../gotchas.md#ffmpeg-encoding-and-muxing)).
- The first packet of each encoded run gets the parameter sets of the encoder (`headers_of`).
- `rising` keeps the DTS of the stream rising where two runs meet.
- `Report::bypass` gives the frames copied, the reason when nothing can copy, and the refused files.

## Which source frame

- Output frame k of a piece shows one frame of its media (`VideoPiece::position`).
  - The exact source position is the position of the piece, plus its `phase`, plus k frames at the pace of the piece.
  - `render::shown_frame` turns this position into a frame at the rate of the media, rounded down.
  - A slack keeps a position on a frame boundary on that frame (`render::grid_slack`). The slack is less than half of the smallest step between two positions at the two rates.
  - Thus a frame of 29.97 fps media on a 30 fps timeline does not move one frame early.
  - Thus media at 25 fps on a 30 fps timeline shows each frame one or two times. Media at 60 fps shows each second frame.
- `Clock::target` gives the time of that frame for the decoder: the start of the frame, less half a frame of the media.
- The decoder shows the first decoded frame at or after this time.
- A piece at another speed steps through its source by `render::Pace`. Each section of the speed is a piece of its own (`Clip::runs`).
  - Over an ease, each frame is a piece of its own (`Pace::steady`).

Retimed frames ([deviation X15](../deviations.md#x15-slow-motion-uses-ai-by-default)):

- `render::retime_of` gives each source piece its Retime Process (`Retime`): the clip's own, or the project's (`ClipRetime`, `ProjectRetime`).
  - Auto gives an SDR clip slower than 100% the AI of this computer (`Retime::ai_here`), and Nearest to the other clips.
  - A still, and a piece whose frames each land on a source frame, take Nearest.
- With a process other than Nearest, `VideoFrames::retimed_frame` takes the exact source time of the frame (`VideoPiece::exact`, `Pace::exact`).
- The `Source` keeps the two frames before its current frame (`prev`, `prev2`). The frame before the time and the frame after it are the pair.
  - With no decoded frame before the time, the source seeks a second back and decodes again.
- The weight is where the time falls between the two frames.
- At a shot change between the two frames, the nearer frame shows (`Source::cut`).
  - The test is the scene score of Detect Scene Cuts over three frames (`analysis::scene_score`, `SCENE_SCORE`).
  - A pair with no decoded frame before it is not a cut. Why: a false cut holds a frame here, but only marks a shot in Detect Scene Cuts.
  - The score compares small luma pictures of 96×54 (`analysis::MEASURE`).
  - A frame on the GPU, or a frame with its RGB on the GPU, gets its small picture on the GPU (`held::small_luma`). It is the area average of the BT.709 luma of the RGB, in TV range.
  - Only the small picture comes down. Why: the test does not need the whole frame.
  - A frame in memory gets its small picture from FFmpeg's scaler (`analysis::small_luma`).
- With an AI upscaler, the upscaler enlarges the two frames of the pair first (`scaled_pair`). The frame is then made from the two enlarged pictures.
  - Why: Upscale works on the source, before the retime ([deviation X15](../deviations.md#x15-slow-motion-uses-ai-by-default)).
  - The `Source` keeps the last two enlarged pictures (`Source::ai_picture`). Thus the later picture of one pair is the earlier picture of the next.
- An AI upscaler takes the colors of a picture with no alpha in them. Why: its model has three channels.
  - The draw enlarges the alpha of the source frame to the size of the enlarged picture (`Matte`). This occurs at each speed (`VideoFrames::shown`).
  - With no Retime Process, the layer goes over the layers below as Straight, or as Premultiplied when its media has that Alpha Mode.
  - With a Retime Process, the draw of each enlarged picture of a pair takes that enlarged alpha (`Source::matted_from`, `Look::matted`).
    - Thus the colors of the pair have the alpha in them, as with no upscaler. An input LUT in that draw gives `T(clamp(C / A)) * A` in Premultiplied.
    - The draw makes the alpha only for an enlarged picture that it does not keep yet. Why: the alpha and the gray picture of a frame share one entry (`Drawings`).
- The pair is sized and placed before the frame is made. Why: Edit Sizing comes before Speed Effects ([spec §13](../spec/order-of-operations.md#13-order-of-operations-pp-287296-3407)).
  - A clip with no placed picture: each frame becomes RGB on the GPU, upright. The size of the RGB is the size that it fills in the frame, rounded up to even (`fitted_size`).
    - The picture has its exact fit in that RGB (`Look::fitted`). Thus the part of a pixel at its edge is in the RGB, and the RGB goes into the frame at a whole pixel.
  - A placed clip: the draw places each frame into RGB with its Transform, Crop and Dynamic Zoom (`Sampling::Colors`). The RGB covers only the bounds of the placed picture (`placed_look`).
  - Upscale enlarges each frame with the kernel of its Sharpness, as the draw of an export does (`screen::kernel`).
  - `Source::rgb_from` keeps the RGB of the last two frames. Thus the later frame of one pair is the earlier frame of the next, while the placing stays the same (`Look`).
  - Each of the two frames keeps its colors and its gray picture in one entry (`Drawings`).
- `interpolate::between` makes the frame from the two RGB pictures ([gpu](gpu.md#frame-interpolation)).
- The key of a pair names its placing (`Source::look_id`). Thus a new placing gets new features.
- A made frame of a placed clip is already placed (`Sampling::Placed`). The draw takes only its edges, its opacity and its composite mode from `place::Placing`.
  - The draw uses the placing that the frame was made with. Thus during a drag in the viewer, a made frame moves only when it is made again.
- An exact source frame, the first frame of a file, a piece played backward and a still take the usual path.
- The RGB of the pair is 32-bit float, in the timeline color space (`Form`). In an SDR timeline, an HDR frame is tone-mapped into it.
- A picture with an alpha channel keeps it through the pair. The RGB has three channels, thus the alpha is a second picture (`Matte`).
  - The draw makes each frame of the pair twice (`Look::with_alpha`): its colors by its Alpha Mode, and its alpha as gray (`AlphaUse::Matte`).
  - The colors have the alpha in them (`AlphaUse::Multiplied`). Why: a mix of two such pictures gives the mix of the two frames over any picture below.
  - `interpolate::matte_between` makes the gray picture from its own pair. The `Engine` holds that pair beside the pair of colors. Why: otherwise each pair would push the other out at each frame.
  - AI Retime makes the gray picture with a flow of its own, from the gray pair. Thus the edges of the gray picture and of the colors can differ.
  - With the frame rate conversion of macOS, Frame Blend makes the gray picture. Why: its session holds one pair, and the gray pair would push out the pair of colors.
  - At a shot change, the gray picture comes from the same frame as the colors.
  - The layer goes over the layers below as Premultiplied (`Matte::of`). With a composite mode, the draw first takes the alpha out of the colors (`AlphaUse::TakenOut`). A media with the Alpha Mode Premultiplied keeps its colors.
  - The Alpha Mode None makes no gray picture, and its colors have no alpha in them.
  - A retimed clip with alpha gets no job of the clip level (`Setup::keeps_alpha`). It stays at the timeline level ([playback](playback.md#the-render-cache)).
  - A job of the clip level with AI Upscale and no retime makes the alpha of the enlarged frame (`VideoFrames::shown`).

Seeks:

- A reader seeks exactly (`VideoReader::seek`). It seeks to a keyframe at or before the target, then decodes on and drops the frames before the target.
- While the first frame lands after the target, it seeks further back. Why: MP4 seeks by decode time, and open GOPs show frames from before their keyframe.
- A reader that only looked for the keyframe (`VideoFrames::keyframe_time`) decodes on from it (`VideoReader::from_keyframe`).
- A piece played backward decodes forward from the keyframe before its pictures, as many pictures at a time as a memory budget holds (`VideoFrames::reversed_frames`).
- The player reads through the same `VideoFrames`, and both draw with the same `Screen`.
- The viewer plan can leave Upscale off, and can read the render cache and a proxy (`preview_plan`, `Cache::apply`, `apply_proxies`). Exports read the timeline as stored unless `VideoSettings::use_proxy_media` is on (`export::prepare`, `use_proxies`).

Pictures:

- `VideoFrames::next_layers` gives the layers of each frame as they are decoded, as the player gets them.
- `Maker` decodes by the route that `route::plan` gives each frame ([gpu](gpu.md#routes)). A frame stays on the GPU where the drawing reads it there (`Gpu::gpu_pictures`).
- `player::picture` makes one `Picture` of the layers, as the player does.
- `VideoFrames::next_frame` draws that picture with the viewer's `Screen`, on the shared off-screen wgpu device (`screen::offscreen`).
- Thus the export and the viewer have one draw path: `crates/vidcut-av/src/screen/picture.wgsl` ([playback](playback.md#the-viewer-thread)).

## Smooth Cuts

A Smooth Cut morphs its outgoing picture into its incoming picture ([spec §8.11](../spec/dissolves.md#811-dissolves-pp-645-747-758761-895-1114-1159-1173)).

- `render::flatten` puts the incoming side over the outgoing side. Its `Over` holds a `render::Smooth`: the `Retime` of the Process and the keys of the curve.
- Each side takes Nearest. With Faster, each side stays on one source frame (`Pace::of` at the speed 0).
- Each side is one whole picture of the timeline size. Why: the models take whole RGB frames, with no alpha.
- A side with a placed picture or played backward is one side as a compound clip is (`VideoPiece::Flat`). A gap is a flat side of black, and it is clear over the layers below.
- In a frozen compound clip, a flat side holds one frame of its track (`Span::flat`).
- A composite mode alone does not make a placed picture here (`without_mode`). `Smooth::mode` holds the mode of the outgoing clip.
- A side is a file, a generator's picture or a compound clip (`Side`). Why: a Solid Color acts as a still in a Smooth Cut ([spec §8.11](../spec/dissolves.md#811-dissolves-pp-645-747-758761-895-1114-1159-1173)).
- A compound clip is one side (`VideoPiece::Flat`). `flat_pieces` makes the plan of that clip alone, and its inner tracks draw nothing in those frames.
- `FlatSide` draws these pieces with a `VideoFrames` of its own, into a float frame of the timeline size. Thus its tracks, transitions and titles take the usual path.
- `FlatSide` keeps the alpha of the side, premultiplied. `VideoFrames::smooth_frame` mixes the alpha of the two sides at `Smooth::at` (`interpolate::matte_between`). A side that is a file or a generator is opaque.
- A flat side in a compound clip keeps the `Placed` list of that compound clip (`VideoPiece::Flat`).
- A nested timeline with an active timeline grade also renders through `VideoPiece::Flat` at the host timeline's size (`nested_flat_pieces`). `FlatSide` passes `timeline_grade`, `grade_from` and `grade_pace` into its inner `VideoFrames`.
- With Faster, a gradient with keyframes stays on one source frame (`Generated::held`).
- `VideoFrames::smooth_frame` draws the current frame of each side into 32-bit float RGB at the size of the timeline (`Look::fitted`, `Source::rgb_from`). `ColorSides` draws a generator's picture the same way.
- `interpolate::between` makes the frame at `Smooth::at`.
- The made frame replaces the incoming layer, at full weight. With no `Smooth::mode` and no flat side, it covers the outgoing layer, and the layers below are not in the plan.
- With a flat side, `Smooth::clear` is true. The made frame carries the mixed alpha as its matte. `Smooth::lay` gives it a place in the layers, in the mix of its compound clip.
- With a flat side, the layers below show through. They stay in the plan, also when that side covers the frame. `VideoFrames::smoothed` sets the weight of the outgoing layer to 0.
- With a `Smooth::mode`, the layers below stay. `Smooth::lay` gives the made frame that mode, and `VideoFrames::smoothed` sets the weight of the outgoing layer to 0.
- The key of the pair holds both files, both frames, both looks and both sides. The time of the outgoing frame orders the pairs. Why: the session of macOS takes times that go up.
- The morph has no shot-change test. Why: a Smooth Cut always joins two shots.
- The morph takes the decoded frames. AI Upscale does not enlarge them.
- The morph draws each side with no frames around it. Thus an interlaced side gives only the rows of its own field ([gpu](gpu.md#deinterlacing-and-hdr)).

## Timeline colors

Each mix occurs in the timeline color space ([spec D50](../spec/dissolves.md#decisions)).

- `Screen::for_export` draws each frame into `Wide`: 32-bit floats in the code values of the timeline (`VideoFrames::with_timeline`).
  - Each layer, title and subtitle goes there as in the viewer.
  - Why: a color above 1 or below 0 stays between the layers ([spec D75](../spec/transform.md#decisions)).
- `fs_lut` then runs the output LUT on `Wide` (`VideoFrames::with_output_lut`, [the LUT files](README.md#lut-files)). A black piece of the plan goes through it too. The render cache holds no output LUT.
- Then `fs_encode` writes each plane of the encoder's pixel format from `Wide` (`Screen::encoded`, `Screen::draw_pending`).
  - It converts the timeline colors to the output space with CAT02 chromatic adaptation (`color::output_gamut`, `color_spaces::adapted`).
  - SDR-range spaces use signed power curves (`signed_pow3`) so float exports keep negative and above-1 values without clipping.
  - Converting an SDR-range timeline to PQ or HLG maps 1.0 to 100 nits (`SDR_PEAK`). HDR and DaVinci Wide Gamut timelines keep 203 nits (`REFERENCE_WHITE`).
  - A YUV output is in limited range, with BT.2020 matrix for Rec.2020 SDR, PQ and HLG, and BT.709 matrix for SDR and P3 spaces (`Tags::for_space`).
  - An RGB output is in full range, and its tags say so (`color::tag_frame`).
  - HDR to SDR tone-maps with the math of the viewer's `fs_screen`.
  - 4:2:0 chroma is sited left, and 4:2:2 chroma top-left (`color::chroma_location`). These are the default sites of H.264 4:2:0 and of MPEG-2 4:2:2.
  - A chroma sample is the mean of the pixels in a box the size of its block, at its site. A pixel that the box covers in part has less weight.
  - The frame and the encoder get that chroma location.
  - The values are rounded once, at the end.
- `color::tag_frame` gives the frame its color tags.
- The frame keeps the HDR10+ and Dolby Vision metadata of its source.
- `frame.render` of a timeline frame and the storyboards use the same draw (`renderer::frames`, `FrameReader::rgba`). Their output is RGB.
- `frame.render` of a media and the tiles convert each picture of the file directly to RGB.

To the encoder:

- With NVENC, the encoder takes CUDA frames (`gpu_output`).
  - wgpu copies the planes into a buffer that Vulkan shares with CUDA (`Shared::out`).
  - CUDA copies them into the encoder's frame (`Shared::empty_into`).
  - The writer thread waits for the draw and makes that copy (`screen::filled`). Meanwhile the next frame decodes and draws.
  - Two shared buffers take turns. Before a draw uses a buffer again, it makes the copy of that buffer's last frame if the writer has not made it yet.
  - Why: the decode and the draw of a frame do not wait for the copy of the frame before it. The draw never waits for the writer thread.
- With VideoToolbox and GPU decoding, the encoder takes frames of the decoder's device. `fs_encode_unorm` draws the planes into the IOSurface of the frame (`Sink::Surface`).
- The other encoders take frames in memory. wgpu reads the planes back (`Sink::Memory`), or queues readback on `vidcut-readback` (`Sink::QueuedMemory`, `screen::filled`).
  - VA-API frames, and AMF frames on the decoder's Direct3D 11 device, then go up to the encoder's device (`Upload`).
- When a hand-off to the encoder fails, the frames go through memory to the end of the export. The report tells why (`through_memory`).
- Why: a frame stays in GPU memory from the decoder to the encoder where this is possible (AGENTS.md rule 9).

The size of the file ([spec §10](../spec/export.md#10-quick-export-ch-39-pp-788790-40954096-41044109)):

- `VideoSettings::written_size` gives the size that the encoder gets. H.264 and HEVC round an odd side up. DNxHR rounds an odd width up, but DNxHR 444 keeps it. The other codecs keep the side.
- `VideoSettings::drawn_size` gives the size of the draw:
  - With no `video.width` and `video.height`, the size of the timeline.
  - With a custom size of the timeline's shape, the written size.
    - Why: a custom size fits the picture into the file's size with one draw ([spec §10](../spec/export.md#10-quick-export-ch-39-pp-788790-40954096-41044109)).
  - With a custom size of another shape, the smallest size of the timeline's shape that covers the fit of the frame in the file (`frame_drawn`).
    - Why: the whole frame of the timeline fits into the file, centered, with its bars ([spec §10](../spec/export.md#10-quick-export-ch-39-pp-788790-40954096-41044109)).
    - Where the fit has whole sides, the draw has the size of the fit, and `scale_whole` uses the factor 1.
- `export::validate` refuses a `video.width` or `video.height` outside `TIMELINE_SIDE`.
- When the draw is not at the written size, `VideoFrames::written_at` and `Screen::write_at` keep the written size.
  - This occurs with a rounded side of the timeline, and with a custom size of another shape.
- `Screen::encoded` then draws that `Wide` as one picture into a second `Wide` at the written size (`scale_whole`). `fs_encode` reads the second `Wide`.
  - Why: the fit of a layer is at the size of the timeline ([spec §13](../spec/order-of-operations.md#the-fit-to-the-timeline)). A draw at the written size gives another factor and other bars.
  - `Level::centered` gives one factor for both axes and centers the picture. It takes the smaller factor, so that the whole picture fits.
  - 1281 x 720 into 1282 x 720 has the factor 1. Thus the picture moves by half a pixel and has half a pixel of black at each side.
  - The draw is the shader of the layers (`fs`), with the timeline's resize filter kernel (`filter_kernel`, `WIDENS`). Colors outside 0 to 1 stay between the two `Wide` pictures.
- `VideoSettings::rounded` gives the `Rounded` that the export plan, the Export page and the report show.
- An encoder can round a side by itself. av1_nvenc does this.
  - `rounded_by_encoder` reads the finished file when a side is odd. A difference goes in the report.
  - The plan and the Export page cannot show this. Why: only the file tells the size.

## Sound

- `AudioMix` mixes the lanes sample-exact: clip gains, cross fades, de-click fades at cuts, and clips at other speeds, stretched with their pitch kept.
- A piece of a clip with volume keyframes carries them (`Keyed`), and its `gain_db` is 0.
  - `AudioMix` multiplies each sample by `Keyed::gain` at the place of the sample on the keyframes' frames (`Keyed::at`).
  - Thus the player and the export play the same curve ([spec D81](../spec/audio.md#decisions)).
- `Resampler::new` converts each source to the layout of the mix. The export and the player get this conversion through `AudioMix`.
  - A source of one channel goes to each side of a mix of two channels at its full level (`swr_set_matrix`).
- A piece holds the channels of its stream that its track plays, and the `TrackFormat` of the track (`render::Heard`).
  - `render::played` gives them: the channels of the clip, cut to the channels of the track.
  - The piece leaves `render::Heard` out for a whole stream of one or two channels on a Mono or Stereo track (`TrackFormat::spreads_mono`). Then `Resampler::new` converts the stream as above.
  - Else `Resampler::heard` sets a matrix (`heard_matrix`). Channel k of the piece goes to speaker k of the track type (`speakers`, in the order of [spec §6](../spec/timeline.md#6-track-model-pp-647-649-716-721-727), Track types).
  - `swr_build_matrix2` gives the mix of all the speakers of the type into the layout of the mix (`downmix`). The piece uses the columns of its channels.
  - A piece of one channel goes to each side as above only on a Mono or Stereo track. On another track, it is on speaker 1 of the type.
  - Why all the speakers: FFmpeg refuses a layout with one speaker of a pair. A stereo clip on an LCR track has the left and the center only.
  - An Adaptive type of more than 24 channels has the 24 speakers of 22.2 (`channel_layout`). Its other channels have no column.
  - The source that `AudioMix` opens ahead is known by its file, stream, start and `render::Heard`.
  - Why a matrix: the stream's own layout does not tell which channels the track plays, or in which order.
- A piece has the Pan of its clip (`pan` of an `AudioPiece`), or its pan keyframes (`pan_keyed`). `PanLaw::clip_gains` gives the gain of each side.
  - The pan of a clip adds to the pan of its track ([spec §9](../spec/audio.md#9-audio-pp-642-649650-743744-771-773-778779), Track pan). `PanLaw::db` gives the law of the sum.
  - A strip has the `PanLaw` of its track (`PanLaw::of`): `PanLaw::Mono` on a mono track, `PanLaw::Stereo` on the other tracks.
  - `MONO_PAN` holds the measured gains of the mono law. Between two rows, the square root of each gain changes in a straight line.
  - Why the square root: near 100, the far gain falls as the square of the distance to 100.
  - In a mix with no buses, the strip of the track applies the gains of the track pan (`PanLaw::track_gains`). Thus each lane applies the gains of the sum, divided by the gains of the track pan.
  - A side that the track pan makes silent has the gain 1 on the strip. Its lanes apply the whole gain of the sum. Thus a clip pan toward that side is heard.
  - Why: the track pan comes after the equalizer of the track. A strip mixes the clips of its lanes before it, so it cannot apply the pan of each clip.
  - In a mix with buses, each lane applies the gains of its clip pan alone. `feed_into` applies the gains of the sum, divided by the gains of the clip pan, for each block of `Feed::pans`.
  - Why: a send gets the clip pan without the track pan. In an overlap of two clips, a block takes the pan of the first lane that plays.
  - When `pan_keyed` is present, `AudioMix` reads `Keyed::pan_at` at each sample.
  - `AudioMix` multiplies each left channel of the mix by the left gain and each right channel by the right gain (`channels_of`). A center and the LFE keep their level.
- A piece has the `noise_reduction` of its clip when it changes the sound.
  - `Denoiser` is a spectral gate with its own short-time Fourier transforms. It reads ahead of the piece, as `Isolator` does.
  - It gets the sound after Voice Isolation and before the Dialogue Leveler.
  - Each channel has its own noise profile, which starts at the first frame of the piece.
  - The profile of a bin follows the lowest level of that bin, and it rises slowly.
- A piece has the `reverb` of its clip when `Reverb::heard` is true.
  - `Reverberator` gets the sound after the Dialogue Leveler and before the equalizer.
  - `reverb::echoes` gives the echoes of the early reflections: a delay, a gain and the signs of each echo.
  - On two channels, an echo adds the other channel with its sign (`cross`). On one channel, it has its own sign (`mono`).
  - `Tone` is the shelves of the early reflections. A `Filter` runs it on the sum of the echoes.
  - `reverb::tail` gives the late path as a `Tail`: the delay lines (`Line`), the `Graphic` of the output and the delay of the input.
  - Each `Line` has a length, a gain, the filters of its decay, and the signs of its input and output.
  - Above the top band, `graphic::graphic` holds the level of the top band.
  - `Graphic::loudest` gives the highest gain of the filters of a line, up to half the sample rate. At 1 or more, `reverb::tail` lowers the gain of the line to the level of its loudest band.
  - The decay of each band comes from Reverb Time and Brightness. `graphic::graphic` makes the filters for the levels of the bands.
  - `Late` runs the lines. A Hadamard mix sends the output of each line into all the lines.
  - `Late` sends its sum through the `Graphic` of the output, which sets the energy of the bands, and then through `Tone::late`.
  - The output adds three parts: the sound with `reverb::direct_gain`, the echoes with `reverb::early_gain`, and the late sum with `reverb::late_gain`.
  - A piece that continues the one before keeps the echoes and the late sound that it holds. They stop at the end of the piece.
  - The first piece of a clip is `opens`. It gets a new `Reverberator`, also where it continues the piece before.
  - `push_audio` does not join a piece that `opens` a clip with a Reverb to the piece before.
  - A lane of more than `MOST_CHANNELS` channels gets no `Reverberator`.
    - `unheard_reverbs` finds the pieces with a Reverb on these lanes. It takes the channels of each lane from `strip_mask`, as the mix does.
    - Their media go in the note `reverb_not_heard` of the export.
  - The `Reverberator` sets a subnormal number to zero in its lines, in its filters (`Filter::flush_subnormals`) and in its output.
- A piece has the `compressor` of its clip when it changes the sound.
  - `Dynamics::clip` runs after the equalizer and before the gain and the Pan. It adds no delay.
  - Each channel gets the same gain, from the highest peak of the channels.
- A piece has the `leveler` of its clip when the switch and a process of its Dialogue Leveler are on.
  - `Leveler::clip` makes it with the rule of a clip. That rule follows the level of the speech before.
  - `Leveler` reads ahead of the piece, as `Isolator` does, so the look ahead adds no delay.
  - It gets the sound after `Denoiser`. `Reverberator` gets the sound after it.
  - At the start of a piece that does not continue the one before, a new `Leveler` starts with no history.
- A piece has the `equalizer` of its clip when it changes the sound.
  - `Filter` runs the bands one after the other on each channel, before the gain and the Pan.
  - Each band is one biquad filter. The player and the export use the same `AudioMix`, so they give the same sound.
- Each audio track gets a `Strip` in the plan (`render::flatten_lanes`). It names the lanes of the track, its Dialogue Leveler, its inserts, its Dynamics, its equalizer, its pan and its fader.
  - A piece carries only the gain of its clip. The fader of its track is the `gain_db` of the strip.
  - That fader is `Project::fader_db`: the fader of the track with the faders of its VCAs added. -100 in the sum is silent.
  - The mute and the solo of the VCAs act through `Track::in_mix`, as the mute and the solo of the track do.
  - The inner tracks of a compound clip get the track that holds it as their `host` (`Inner`).
  - The strip of an inner track goes `into` the strip of its host. `render::strip_for` makes the strip of a host before the strips that go into it.
  - A nested timeline audio clip renders through `AudioPiece::Submix` (`Submix`, `AudioSubplan`) instead of expanding inner tracks directly. `SubmixReader` runs an inner `AudioMix` on Main 1 (`B1`) and feeds its channels into the host clip and track strip.
  - A piece is `silent` when a fader in its chain of hosts is at the bottom (`fader_silent`).
  - `AudioMix::planned` mixes the lanes of each strip apart. `Feed::levelled` runs the `Leveler`, and `Feed::pre_fx` applies Trim, Polarity and pre-FX stages.
  - `Feed::inserted` runs the inserts, then `Mixed::run_stages` runs post-FX stages in `EffectsOrder`, and `Mixed::finish_pan` applies unrouted pan.
  - `Feed::pull` gives that mix before the fader, with the gain of the fader. `Feed::gather` and `AudioMix::mix` apply the gain.
  - A strip whose Compressor has a `Sidechain` gets a `SidechainMix` as its `key` (`render::sidechain_of`).
  - The `SidechainMix` holds the lanes and strips of the source track and of the tracks of its compound clips.
  - Its first strip is that of the source track, with its leveler, Dynamics and equalizer, and no mute, solo, fader or pan. The other strips keep theirs.
  - That first strip has the stereo law at the center. Thus each channel of a mono source passes at 0 dB.
  - The Dynamics of that first strip have no `key`. Thus its Compressor reads its own sound.
  - The `ducking` of the `SidechainMix` dips its lanes as the ducking of the source track does (`duck::planned`). `duck::hear` measures it with the ducking of the plan.
  - Why: the measured Source comes after the equalizer, the Dynamics and the Ducker of its track, and before its fader.
  - `Mixed::run_stages` reads the `SidechainMix` through an `AudioMix` of its own. `Dynamics::run_keyed` gives that mix only to the detector of the Compressor.
  - The `SidechainMix` seeks with its strip (`Mixed::seek_key`).
  - A track inside a compound clip has its `Sidechain` off in the plan, as its ducking is.
  - The pan of a strip is the pan of its track as heard (`Track::heard_pan`). In a mix with no buses, `AudioMix::arrange` gives it to each lane of the strip too.
  - `Feed::pull` gives the mix of a strip. `Feed::gather` mixes the lanes of the strip and pulls each strip that goes `into` it.
  - A strip with no host goes to the buses of its track. In a mix with no buses, such as a `SidechainMix`, it goes into the mix of the plan.
  - Why: the Dynamics are not linear. They must hear the mix of the track, after the faders of its inner tracks.
- The plan holds the buses of the timeline (`BusMix`) with their ids, `B1` first, and the index of the bus that is its sound (`RenderPlan::bus`).
  - `render::flatten` sets that index to the monitor bus of the timeline (`Project::monitor`). Thus playback and `analyze.loudness` hear that bus. An export sets it to its first Output Track.
  - The plan holds the buses also when no track has sound. Thus each Output Track of a silent range has its bus and its channels.
  - `Project::buses` gives the buses of the open timeline. A timeline with none of its own has one: `Bus::first`, a stereo Bus 1.
  - `render::planned_buses` gives each bus its format, its fader, `silent` for a mute, `BusMix::outputs`, `BusMix::sends`, `BusMix::vca_faders` and `BusMix::vca_mutes`.
  - The fader of a bus is `Project::bus_db`, with static VCA faders added. Automated VCAs pass as curves (`Strip::vca_faders`, `Strip::vca_mutes`, `BusMix::vca_faders`, `BusMix::vca_mutes`).
  - `Routed::apply_level` evaluates bus fader and VCA curves per sample after pre-fader bus sends (`BusSent`) and before bus outputs and post-fader bus sends.
  - `bus_send_matrix` routes a Stereo bus send into a Mono bus at -3 dB per channel and ignores the pan of the bus.
  - Each strip of a timeline track gets the `outputs` of its track. A track with no outputs and no heard sends gets no strip and no lanes.
  - Each strip of a timeline track also gets the heard sends of its track (`StripSend`). `AudioMix::arrange` gives each send a `Fed` to its bus.
  - `AudioMix::mix` gives a send with `pre` the mix of the strip before the fader. The outputs and the other sends get the mix after the fader.
  - `feed_into` adds the mix of a strip to a bus. It applies the level of a send to each sample as it adds, with no copy of the mix.
  - A muted track, or a track that a solo silences, stays in the plan when it has a heard send with `pre`. Its strip is `muted`.
    - A `muted` strip has no outputs and only its sends with `pre`. `AudioMix::mix` gives it no meter.
    - The inner tracks of its compound clips go into it, unless they are silent inside the clip (`Inner::quiet`).
  - A track with its fader and its VCAs at the bottom keeps its outputs and its sends (`Project::in_mix`).
    - Its strip is `silent` (`Mixed::silent`). `AudioMix::mix` gives its outputs and its sends without `pre` no sound and no meter, until a fader preview moves the fader.
    - Why: a fader that starts at the bottom is heard at once in a preview, with no new plan.
  - The fader of a track with a heard send with `pre` does not make its pieces `silent`. The fader still acts on the outputs and the sends after it.
  - A send of a Mono track has its own pan (`StripSend`). `feed_into` takes it in place of the pans of the strip and of the clips (`Sent::aim`).
  - The strip of a timeline track carries the automation of its track as a `Curve` for each control, on the samples of the plan (`render::automated`). Each `Curve` has the `Ramp` of its `Param`.
    - `render::automated` reads the points through `Project::followed`. While the Automation button is off, the strip has no curves.
    - With fader points, `gain_db` holds only the VCA. `Mixed::automate` multiplies each sample by the fader of the `Curve` there.
    - `Mixed::automate` gives each sample where the mute `Curve` is at 1 no sound. A send with `pre` gets the sound before it.
    - The pan `Curve` takes the place of the pan of the track. `Mixed::pans` reads it once in each block of `PAN_STEP` samples for `feed_into`.
    - A strip that goes `into` another and the strips of a `SidechainMix` have no `Curve`.
  - A send of another track has no pan of its own (`planned_audio`). It takes the pans of the strip and of the clips, as the outputs do.
  - The `format` of a strip is the format of its track. Its lanes convert each source to that layout (`Resampler::heard_in`), and the strip runs in it.
  - `AudioMix::arrange` gives each strip a `Fed` for each of its buses, and for the strip that it goes `into`.
  - A `Fed` holds a matrix from `placed`. `placed` puts each speaker of the strip on the speakers of the bus, by the rules of the spec.
  - Into a mono bus, `placed` gives each speaker the power sum of its two gains into a stereo bus. The measured values of the spec follow from this rule.
  - The pan of a strip acts in `feed_into`, on each `Fed`. Thus the pan does not act on a mono bus.
  - `pan_sides` multiplies each left channel of the strip by the left gain and each right channel by the right gain. A center and the LFE keep their level.
  - A mono strip into a bus with L and R is `Placing::Panned`. Its gains come from the mono law at the pan of the track plus the pan of the clip (`mono_gains`).
    - Into a bus with a C, `mono_gains` puts the pan between C and the near side, on a scale two times as wide.
  - An Adaptive track into a bus, by an output or by a send, is `Fed::adaptive`. Its channel k goes to the speaker k of the bus type (`speakers`) at 0 dB. Its other channels go nowhere.
  - Why not `placed`: the speakers of an Adaptive type are only the usual layout of its channels. The bus takes the channels by number.
  - `Feed::pans` gives the clip pan of each block from the lanes (`Lane::pan_at`), at the output sample of the strip (`Mixed::at`). Thus the look ahead of the leveler does not move the pan.
  - `AudioMix::through_buses` processes buses in topological order (`render::bus_order`) across outputs, bus sends and bus sidechain edges.
    - Each bus runs its inserts (`Inserted::process_slice`, including `Denoiser::process_slice`) and `Dynamics::bus` (`AudioMix::run_bus_dynamics`) in `EffectsOrder` before its fader.
    - A bus sidechain reads the source bus after its fader. A Stereo source bus keys off channel 0 only (`Dynamics::run_keyed_with`).
    - `AudioMix::read_metered` collects `StripMeter` peaks and `DynamicsMeter` gain reductions for `Levels::strips`.
  - `aimed` puts the pan of the bus (`BusMix`) into the matrix of each of its outputs, once, in `AudioMix::route`. The pan of a bus has no keyframes, so the mix of a block does not change.
    - A bus of two channels or more multiplies its left and right columns by the gains of its pan law. An output to a mono bus keeps its matrix.
    - A mono bus into a bus with L and R takes its gains from `mono_gains`, as a mono strip does.
  - The sound of the plan is its bus, converted to the channels of the mix (`conversion`). That matrix comes from `swr_build_matrix2`.
  - Why: a track mixes in its own format. Thus the channels of a bus or an export do not change the Dynamics, the equalizer and the leveler of a track.
  - The first `OutputTrack` of an export (`AudioSettings::tracks`) is the bus of its plans. Left out, the channels of that track are the channels of its bus.
  - Each `OutputTrack` is an audio stream of its own. `output_tracks` gives the bus, the channels and `OutputTrack::normalize` for each track. The first is the sound of the plan.
  - `AudioMix::add_tracks` adds the other tracks to the mix. Each is a bus, converted to the channels of its track (`conversion`).
  - `AudioMix::read_tracks` gives the sound of each track from one mix. Thus the lanes and the strips run one time for all the tracks.
  - The `Writer` has an `AudioOut` for each track. The streams follow the video stream, in the order of the tracks.
  - `sound_plan` sends each track to Bus 1. `AudioMix::bused` mixes its strips with no buses, in the channels of the plan. Thus the buses do not change what a transcription hears.
  - `Dynamics::track` runs the Expander or Gate, the Compressor and the Limiter in this order, then Make Up. Each module has its own detector.
  - The lanes of a strip get the peaks of its top strip, after its fader, for the meters.
  - A seek clears the Dynamics and the filters. A new plan at the same sample keeps the state of a strip that did not change.
- A strip has the `leveler` of its track when the switch and a process are on.
  - `leveler::fits` keeps it only where the track has one or two channels.
  - `Leveler::track` makes it with the rule of a track (`leveler::track`).
  - That rule cuts and lifts by fixed levels in dBFS. Its lift waits for a time of speech, and its Reduce Background for a quiet time.
  - Two `Detector` values find the speech, one for the lift and one for Reduce Background.
  - Its `Leveler` reads ahead through `Feed::gather`, so the look ahead adds no delay.
  - It runs on across clip edges and gaps. A frame of digital silence does not change its measure.
  - A seek and a new plan start it again (`Mixed::restart_look_ahead`, `Leveler::restart`).
  - At its start, Reduce Background is already at its full depth.
  - Why: the `Leveler` holds the sound that it read ahead, and the lanes go back to the sample of the plan.
- A strip has the `inserts` of its track that are heard, while `Track::effects_in` is on.
  - `Mixed` keeps an `Inserted` for each one, with its `Denoiser`, `Reverberator` or `HostedPlugin`.
  - `Feed::inserted` runs them in their order. Each one gets the sound of the inserts before it.
  - A `Denoiser` reads ahead through the inserts before it, as the `Leveler` reads ahead through `Feed::gather`.
  - A `Reverberator` runs in place on each block. A `HostedPlugin` reads ahead by its `latency_samples` (`HostedPlugin::read`).
  - Clip audio plugins (`AudioPiece::Source`) run in `Lane::mix_into` via `run_clip_plugins` after `Filter` and `Dynamics`, before clip gain and pan. They stop at the clip's last sample.
  - Each `HostedPlugin` runs VST3, AU or CLAP processing in a child process (`run_host_worker`).
  - `worker_exe` locates `VIDCUT_PLUGIN_WORKER` or `vidcut` next to the executable, and falls back to `LocalPlugin` in process when absent.
  - A missing, disabled or crashed plugin passes dry audio and reports via `AudioMix::unheard`.
  - Track and bus inserts run on across clip edges and gaps. So Reverb and plugin tails decay after a clip.
  - A new plan restarts each look-ahead insert (`Mixed::restart_look_ahead`) and updates unchanged `HostedPlugin` instances in place. A seek resets each insert (`Mixed::clear`).
  - A strip of more than `MOST_CHANNELS` channels gets no `Reverberator`. `unheard_reverbs` gives the media of its lanes for the note of the export.
  - So the effects of a strip act on the whole track, also between its clips.
- An export of a range starts the sound of the plan before the range (`render::flatten_led`). `RenderPlan::lead` gives the frames before it.
  - `lead_for` takes the longest pre-roll of heard track inserts, bus inserts and spanning clip FX, capped at the range start.
  - `ops::inserts::lead_frames` uses `memory_secs` (`FORGOTTEN_DB`) for Reverb and `Denoiser`, and `plugin_lead_frames` (strictly under `PLUGIN_MEMORY_SECS`) for plugins and clip FX.
  - The lanes, the strips and the ducking cover the lead. The picture does not.
  - `AudioMix::skip_lead` mixes the lead and drops it. The export and `tracks_loudness` call it.
  - So the inserts at the range start hold the sound before it, as in an export of the whole timeline.
  - The other plans have no lead (`render::flatten_lanes`).
- `Curve` gives the biquad stages of a clip equalizer and of a track equalizer (`equalizer::track`). `Filter` and `response_db` take either.
- A track at the bottom of its fader (`fader_silent`) keeps its lanes, and its pieces are `silent`. `AudioMix` gives such a piece no sound.
  - Each lane names the timeline track at the top of its chain of hosts (`LaneTrack`). A fader preview of that track goes to all its lanes.
  - `AudioMix` applies the preview one time, at the top strip, after the Dynamics and the equalizer of that strip (`Mixed::run_stages`).
  - Why: a fader preview ([playback](playback.md#sound)) can raise the lane with no new plan.
- A clip with speed keyframes gives a sound piece for each section. A piece that plays on into the next section is `joined`.
  - `AudioMix` plays a run of joined pieces through one `Stretch`, with the speeds of all their sections (`Paced::mapped`).
  - The `ElasticWave` of the clip sets the window of the `Stretch`. `GeneralPurpose` has a longer window than `Voice` and `Off`.
  - At `Varispeed`, the `Stretch` resamples the source in place of the stretch. The pitch then changes with the speed.
  - The pieces come from `Clip::heard`. At `Off`, a clip with speed keyframes gives one piece at 100%.
  - A run plays in one direction, forward or backward. Where the clip turns, a new run starts.
  - Over an ease, a piece has the speed of its frame on the curve (`Pace::rate`).
  - Thus a speed keyframe makes no de-click dip, and the pitch stays.
- With `audio.loudness` and any track with `OutputTrack::normalize` on, `analysis::tracks_loudness` measures each Output Track with its ducking.
  - `track_loudness` calls `loudness_gain` only where `normalize` is on (`AudioMix::set_track_gain_db`). The gain reaches the target, with the true peak under a ceiling.
  - Tracks with `normalize` off keep their level and put `None` in `Report::loudness` and `AudioNote::loudness`.

Ducking ([spec D76](../spec/audio.md#decisions)):

- `render::flatten_lanes` adds a `Ducking` to the plan for each ducked track with lanes (`duck::planned`).
- A `Ducking` names the lanes of its track, its `Dip`, and a `DuckSource` for each source clip near the range.
- The sources start Hold + Recovery Time before the range, and end Lookahead + Rise Time after it. Why: a range then dips as the whole timeline does.
  - By level, they reach further by the release lag, two blocks and the filter (`duck::reach`).
- `duck::hear` puts the parts where the sources are active into `Dip::active`, in samples of the plan (`Dip::heard`).
  - By speech, it reads the `VoiceActivity` of the file (`analysis::speech_frames`).
  - By level, it reads the peak of each 1 ms of the file (`Env::fine_audio_levels`), with the gain of the clip (`analysis::loud_frames`, `keyframes::Gain`).
- `session::export_media` calls `duck::hear_with`, which measures what is missing. A missing speech detector needs `download`.
- `AudioMix::ducked` gives each lane its `Dip`.
  - By speech, `Dip::gain_db` is the lowest gain of the active parts near the sample: their fall, full dip and recovery.
  - By level, `DipGrid` puts the plan on the grid of the timeline. `Dip::heard` then makes the blocks of the gain (`duck::Steps`).
  - `duck::Steps` keeps a target and a start gain for each block where the gain is not 0 dB. A sample takes the filter's step from the start gain toward the target.
  - `duck::Steps` puts the Hold and the Rise Time of the curves on the blocks (`HOLD_ROUNDING`, `RISE_ROUNDING`).
  - Each run of active blocks fills the blocks from its fall start. Its fall starts from the target of the block before.
  - Why a table: the filter needs the blocks before the sample, and the mixer asks for each sample.

Voice Isolation:

- A piece with Voice Isolation (the `isolation` of an `AudioPiece`) goes through an `Isolator` in its lane, after the speed stage.
- `VoiceIsolation::heard` gives a piece its `isolation`. With the switch off or at Amount 0, a piece has none. Thus the model does not run.
- The `Isolator` runs DPDFNet at 48 kHz on the CPU runtime of tract, with one model state for each channel. A mono file in a stereo mix has one state.
- At another mix rate, `Resampler::between` converts on each side of the model.
- The model's output lags its input by two of its windows. The isolator reads that far ahead and drops as much. Thus the voice stays in sync.
- The Amount mixes the voice with the dry sound.
- The model starts fresh at another clip, at a seek and at the start of a range.
- A piece that plays on from the last piece with the same Amount keeps the model running, as through a cross fade.
- In playback, a lane without the model plays dry, and `AudioMix::unheard` tells why.

## Errors and logs

- FFmpeg logs only fatal errors, unless `VIDCUT_AV_LOG` asks for more ([tools](../tools.md)). Why: decoders that recover after a seek log harmless errors.
- A real failure comes back as a vidcut error that tells what failed.

## The GUI's exports

- GUI media exports are `background`.
- Quick Export lists the presets marked `quick_export`. It sends one with `overwrite` and no range.
  - The presets of one `family` are one item. The first of them with `quick_export` gives the item, and its Resolution menu lists all of them.
- The Export page ([spec §10.1](../spec/export.md#101-export-page-pp-41034132)) draws its panels in `export_page_ui`.
  - The render settings (`Render`) start from a preset. They send the changes as `set` overrides, with per-clip names and `overwrite`.
  - `Render::more` holds the additional outputs, and `Render::output_tab` the open tab. `more_tab` draws the rows of an additional output, including `DataBurnIn`.
  - When burned-in subtitles are active and an additional output sets `DataBurnIn::None`, `draw_with` draws a clean pass for `Drawer::more_frames_matching` before the burned-in pass.
  - `PresetTransfer` handles asynchronous preset update, import and export dialogs on the Export page.
  - The plan on the page counts and lists the files of all outputs, with the additional outputs after their output.
  - The default type of ProRes, DNxHR, TIFF and OpenEXR comes from `VideoCodec::fixed_profile`, not from the plan. Why: the label stays the same while a plan runs or fails. The encoders use the same default (`VideoSettings::named_profile`).
  - Before Add or Update Job, `start_render` checks the paths with `written_twice_in`. Two equal paths show the prompt `ask_duplicate_paths`, and nothing is sent.
  - The page shows `export.plan` as the params change, and the export as a shell command.
  - The range comes from the `RenderRange` of the open timeline. `in_out` sends `in..out`, with `start` or `end` in place of a mark that is not set.
  - `filtered` sends `in..out` too. Its pick sets the marks at the span of the clips that meet the filter (`ops::clip_filter::span`).
  - A mark that is set while the range is `filtered` changes the range to `in_out` (`ops::set_marks`). A filter of `all` does the same.
  - On the page, the viewer shows the timeline. Why: the page renders the timeline. Another page gives back the earlier mode.
  - On the page, `Workspace::mark` and `Workspace::clear_marks` call `export_mark` and `export_clear_marks`. Thus the keys and the Mark In, Mark Out and Clear buttons of the viewer follow the rules of the page.
  - On the Cut page, timeline marks go through `mark_in_out` and `export_clear_marks` too. Why: there, the marks also switch the render range.
  - `Workspace::thumbnail_timeline` draws the Thumbnail timeline. Each picture is the clip alone with its grade (`render::graded_frame`).
  - The tile workers make the pictures (`Tiles::clip_job`). The key of a picture holds a digest of the clip, its media and the project settings. Why: a change of the grade gives a new key, and the old picture leaves the tile memory as other tiles do.
  - The session's `Selection` holds the clips selected in the strip in `thumbnails`, apart from its `clips`. Why: the Color and Deliver pages share one selection, and the timeline has another (measured).
  - The clip at the playhead is selected too. `thumbnails` holds it only after a Ctrl-click or a Shift-click on it.
    - Why: a move of the playhead then needs no request. The former clip leaves the selection and the new clip comes in, as measured.
  - `pick` gives the `thumbnails` of a click. A plain click gives an empty list and seeks the timeline player when the playhead is not in the clip.
  - `top_at` gives the clip of the top track at a frame. A plain click on a clip under another clip keeps that clip in `thumbnails`. Why: the outline stays on the top clip.
  - `Strip` keeps the list of clips for one project snapshot and the next expiry time (`ops::clip_filter::next_expiry`) for Modified Clips. Why: the digests and the pieces are made once for each change of the project, not for each frame.
  - `ops::clip_filter::prior` finds the clip one or two places before the clip at the playhead, with `ops::clip_filter::top_at`. Why: `grade.apply` with `prior` needs the order of the strip in the core.
  - `ExportUi::strip_focus` is on after a press in the strip and off after a press in another place. `Workspace::strip_grades` then gives the clip at the playhead and the clips that take a grade.
    - Why: Ctrl+C and Ctrl+V copy the whole grade when the strip has the focus, and one node when it does not.
  - The Color page draws the same Thumbnail timeline. `Timeline.clip_filter` holds the filter of each timeline (`ClipFilter`).
  - `ops::clip_filter::admits_at` decides if a clip meets the filter at a timestamp. The strip numbers the clips that meet it, from 1, as measured.
  - `gui::clip_filter::menu` draws the filters. It greys the filters for features that vidcut does not have, and greys Clips in Bin while the Media Pool is closed.
  - `ops::clip_filter::after_edit` compares grades after each edit in `Editor::apply`. When a clip's grade or active color group grade changes, it clears `Clip.rendered` and updates `Clip.grade_modified`.
  - `export::completed_clips` collects the clips whose Individual Clips outputs finished before completion or cancellation. `render.ended` passes them to `ops::clip_filter::mark_rendered`.
  - Graded and Ungraded use `Grade::is_active`, as the render does. Why: a node or a value that changes nothing does not grade a clip, as measured.
  - `ops::clip_filter::strip` gives the clips of the strip in their order. On the Export page, the strip uses the filter only with Individual Clips.
  - With a filter, `render_range_menu` has In/Out Range and All Filtered Clips. A pick of All Filtered Clips also sets Individual Clips.
  - With Individual Clips, `Render::params` sends the filter as `clip_filter`.
  - `filter_prompts` opens the two prompts of the filter (`FilterPrompt`).
    - Unable to Apply Filter opens when a filter is on and Single Clip is set. Apply Filter sets Individual Clips.
    - Cancel keeps Single Clip. The prompt then stays closed for that timeline and filter until the page opens again.
    - Cannot Render Single Clip opens at a click on Single Clip while a filter is on. Clear Filter sets Single Clip. The timeline keeps its filter.

The render queue:

- `Project.queue` holds the jobs (`RenderJob`) in the project file. Thus a job and its status stay after a quit.
- `queue::list_all` and `queue::all_project_queues` scan known projects (`render_caches::known_projects`), recent projects and sibling `.vidcut` files for Show All Projects (`ProjectQueue`).
- `ReviewJob` tracks completed queue jobs when `ExportUi.review_before_upload` is on, exposed in `GuiState.pending_review` (`PendingReview`) and cleared by `approve_pending_reviews`.
- `MediaStorage` browses a job's output folder (`export::resolved_job_target`) for Reveal in Media Storage.
- `render.add` keeps the open timeline and the export params of the job (`ops::render::add`). It fixes the range in frames. Why: a later change of the marks does not change a job.
  - With `per_clip`, it also changes `clip_filter` into the `clips` that meet it. Why: a later change of a clip does not change a job.
- `render.update` gives a job new export params in the same way (`ops::render::update`). `Live` and the headless session check its files as they check those of `render.add`.
- The pencil of a job loads its params into the render settings (`Render::load_job`), the reverse of `Render::params`. `Workspace::edit_job` opens its timeline and sets its range in one `apply`.
- Before it adds a job, `queue::existing` checks the job as `render.add` does, and finds the files that are there. `Live` and the headless session refuse them without `overwrite`. A dry run returns them, and the page asks its prompt from them.
- `queue::plan` picks the jobs that `render.start` renders. It opens the timeline of each job in a copy of the project (`ops::render::source`).
  - It finds the files that are there with `export::prepare`, as the export does. Thus it also finds the frames of an image sequence and the subtitle files.
  - A completed job without `again`, or a file without `replace`, makes `Plan::refuse` refuse the request. A dry run returns the plan instead. The page asks its two prompts from it.
- In a running GUI, `Live::start_queue` starts one export job for each queue job, from the top. `JobInfo::render` names the queue job.
- When the export job ends, the core records its result with `render.ended` (`queue::status`). Without a GUI, `render.start` renders the jobs one after the other, and records each result.
- After a job of the open timeline completes, `Live::rendered_from` gives the first frame of its range, and the timeline playhead goes there.
- Each change of the queue is an undo step. `mutate` sends each request of `Request::in_queue` to `ops::render::change`, as it sends other edits to their ops.
  - `render.ended` is not a step. `Editor::recorded` changes the project and its `rev`, and it adds no step. Why: a render is not an edit of the user. A step for it would clear the redo list, and Ctrl+Z after a render would take back only a status.
  - An undo step changes only the fields of its edit. Thus an undo of a timeline edit keeps the queue, and an undo of a queue step keeps the status of the other jobs.
  - When another program changes the project file, `Store::load` copies the status of each job and `Clip.rendered` into the last saved project (`ops::clip_filter::copy_rendered`). Thus render statuses are not in the step of that change.
  - `apply` refuses these requests in a batch. Why: `Live` and the headless session check the files of `render.add` and `render.update` before the core gets them.

Cancel:

- `jobs.cancel`, or a foreground client that leaves, sets the cancel flag of the job ([live](live.md#jobs)).
- The frame loop and the light and loudness measurements check this flag.
- A GUI that quits removes leftover partial files in `threads::exit_now` (`temp::remove_left`).

## Timeline exports

- An `.otio`, `.otioz` or `.otiod` output (`export::timeline_format`) writes the edit, not pictures ([spec D40](../spec/interchange.md#decisions)).
- `export::timeline` takes only a range, `overwrite` and subtitle files. It writes the document of `otio::export` through a partial path.
- A bundle adds the media of the edit (`bundle::plan`, `bundle::write`), with byte progress and cancel.
- In the GUI, an `.otio` runs as a task (`Live::project_task`), and a bundle runs as a job.

## Subtitles

- `subtitles_as` tells how the tracks that `subtitles` names go out with media. They go as files beside it (the default), as streams in it, or into the picture.
- Streams and burn-in take the shown track, unless `subtitles` names other tracks.
- `export::prepare` refuses a container without subtitle streams, burn-in without video, and more than one track to burn.
- It gives each output the cues of its range, in its own frames (`subtitles::Subtitles`).

**Files.**

- The files are SRT, unless `subtitle_format` tells otherwise. Without `subtitles`, a timeline export writes each track that has cues.
- `subtitles::beside` names each file after the output, with the language of the track. With several tracks, a track without a language adds its name.
- Beside media, the cues start from zero (`export::subtitles_beside`). Beside a timeline file, they keep the timecode of the timeline ([spec D58](../spec/subtitles.md#decisions)).
- An existing file stops the export before it starts, unless `overwrite` is set (`export::refuse_existing`).
- `export::write_subtitles` writes the files through partial paths after the output is done.
- An IMSC1 file warns of cues with more lines than their region holds ([spec D64](../spec/subtitles.md#decisions)). The warnings go in the notes (`export::subtitle_notes`).

**Streams.**

- `SubtitleOut::add` opens the FFmpeg encoder of the container: mov_text in MP4, MOV and M4A, SubRip in Matroska, and WebVTT in WebM. It encodes each cue before the header is written.
- The stream has the name of the track, and its language as an ISO 639-2 code (`three_letter`). The stream of the shown track is the default.
- `subtitles::dialog` turns the markup of a cue into the override codes that the encoders read.
- Cues that overlap become one cue for each stretch of time (`subtitles::segments`). Why: mov_text samples cannot overlap. Where the muxer allows it, each place keeps its own stretch.
- The place of a cue goes to SubRip as a tag (`subtitles::ass_tag`), and to WebVTT as a `line` setting. mov_text has no place.
- The alignment of the lines does not go into a stream. Why: the SubRip tag moves the block with its lines, and WebVTT centers the block on its position.

**Burning in** ([spec D61](../spec/subtitles.md#decisions)).

- `VideoFrames::with_burn` draws the cues over each picture that they span, in both runs of a two-pass encode.
- `SubtitleStyle::for_cue` gives a cue its style, and a word its style on top of that. A field that a style leaves out keeps the style of the level above.
- `subtitles::shown` gives what each cue draws at the frame ([spec D69](../spec/subtitles.md#decisions)). It gives the pieces, the spoken word in its color, the words not yet spoken, and the size of a pop.
- `burn::draw` lays out the cues with cosmic-text: shaping, right-to-left text, and fallback fonts for the letters that the first font does not have.
  - `Linked` puts the fonts that Windows links to Tahoma before the fonts of cosmic-text for each script. `emoji_split` gives a letter with an emoji look its own span in Segoe UI Emoji ([spec D65](../spec/titles.md#decisions)).
  - `add_instance_faces` gives a face to each named instance of a variable font, by the family name that Windows gives it ([spec D65](../spec/titles.md#decisions)).
  - Titles and Text+ share these fonts.
- `burn::paint` draws one picture for each run of cues that share a place and a style. A popping word is a picture of its own over it.
- `SubtitleStyle::block_box` places the block. The point of the longest line that `anchor` names goes to the `position`, else to the middle of the picture. Without an anchor, it is the middle. The width comes from the `widest` field of `Laid`. The alignment moves only the shorter lines.
- The last lines laid out stay in a `ByBytes` with a fixed limit (`laid_line`, `LINES_BYTES`). Why: exports use them, also with no viewer. Workers that need the same line wait on the first one instead of drawing it twice.
- In an export, `Subtitles::burn_ahead` starts `vidcut-burn-N` worker threads that paint up to `BURN_AHEAD` distinct upcoming subtitle keys ahead of the frame loop.
- Each worker keeps its pictures in `store::global`, and `Subtitles::hold_at` takes the ready pictures for the frame. If no worker has started that frame yet, the caller paints it.
- The player's `Subtitles` keeps the pictures while the same pieces show (`Subtitles::burned`). Thus a pop draws only its word again.
- The pictures go onto the frame in the draw of the viewer.

## Titles

- A title is a generated picture in the plan: a `VideoPiece::Generated` that holds a `Generated::Title` ([spec D65](../spec/titles.md#decisions)).
  - Its `ShownTitle` holds the clip, the title and where the piece is in that clip (`Run`). `Run::top` places a scrolling title on each frame.
  - The drawing of a scroll carries its start (`Sprite::lift`) and its travel in the clip (`Sprite::travel`, from `Title::scroll_travel`).
  - The start puts the middle of the first line's em box on the bottom edge one frame before the clip. It uses the baseline as drawn, on a whole pixel.
  - Its `placed` pictures are those of a generator ([placed pictures](#placed-pictures)). Thus the Transform, Cropping, Dynamic Zoom and Composite of its clip work on the whole picture of the title.
  - A title never fills the frame. Thus the tracks below it show through its clear parts.
  - A title takes the path of the other pictures through a dissolve, a wipe, a Push, a Slide and a compound clip.
- `player::titles::laid` gives the key of the drawing of a title at one frame, and the move of its text (`Move`).
  - The key holds the title with the values of that frame (`ShownTitle::sampled`), the size and the colors.
  - The key has no position and no rotation of the text (`steady`). Thus a scroll and keys of the position or rotation of the text keep one drawing.
  - Keys of the zoom of the text change the key. Thus such a title is drawn again on each frame.
  - The move holds the whole pixels that the text moves, and its turn about its pivot. `Run::top` gives the move of a scroll.
- `player::titles::frame` draws the drawing. It is a clear picture the size of its blocks, premultiplied, in 32-bit floats.
  - Each block of the title goes over the blocks before it, at its place.
  - In an HDR timeline, it converts the colors as for burned-in subtitles.
- `player::titles::placed` gives the `Placed` that puts the drawing at its place in the frame, with the move.
  - The layer of the title holds it (`Sampling::Within`). The screen puts it before the `placed` pictures of the clip.
  - Thus the GPU moves the text. The Transform, Cropping, Dynamic Zoom and Composite of the clip then work on the moved text.
  - The `Placed` has no crop. The screen draws the moved text into a picture of the frame size (`Mixes`), and the edge of that picture cuts it after the turn.
- `laid` gives no move in these cases. Then the drawing holds the place of the text at that frame, cut to the frame. It is drawn again on each frame.
  - The blocks of the title move by different amounts. An example is a lower third whose two lines have different keys.
  - The drawing is larger than `LARGEST` pixels on a side.
- `VideoFrames::title_frame` keeps the last drawings of titles in an `Lru` (`TITLES_KEPT`). Thus a title that does not change is drawn once.
- `burn::title_blocks` draws each `TitleBlock` of a title with the code of the burn-in (`lay_out`). `burn::title` merges the blocks into one `Sprite`.
  - `lay_out` takes a `Typeset`: the text, its layers and its `Rules`. `Rules::Title` gives the size, the line gap, the tracking and the seat of a title. `Rules::Plain` gives the line gap of a subtitle.
  - Why: each kind of text has its own measured rules, and one engine shapes and draws them all.
  - A block lays out its text at its Zoom Y. A block with another Zoom X is then stretched across about its pivot, by `TitleBlock::stretch`.
    - `turned` does the stretch and the turn in one step. It maps each pixel of the result back to the drawing.
    - A stretch below 1 takes the mean of several samples across each pixel. Thus thin strokes do not drop out.
    - A turned block is first cut to the part that the stretch puts in the frame (`inside`).
    - Why: a title with equal axes draws as with one zoom.
  - A `TitlePart::Backing` block lays out the two lines at the lower line's values and draws only their box (`Typeset`, its `bare` field).
    - The rows of the upper line (`Laid`, its `above` field) stand above the point of the lower line.
    - The `drop` field of `Typeset` brings the top of the box down to where the upper line starts.
  - `lay_out` strokes the outlines of the glyphs with zeno. When a glyph has no outline, it grows the drawn letters instead (`dilate`).
  - A stroke goes over the letters. An `outside` stroke goes behind them, at the same width.
  - A title or a subtitle with a shadow or a box keeps its layers in floats (`Typeset` and `Sprite`, their `float` field). This is what Resolve does ([spec D65](../spec/titles.md#decisions)).
    - `lay_out` rounds the letters with their stroke to 8 bits, and the box to 8 bits. The shadow stays in floats.
    - It then lays the box, the shadow and the letters over each other in floats.
    - A title or a subtitle with no shadow and no box rounds to 8 bits once, at the end.
    - A title of several parts, for example a lower third with its shape, is in floats when one part is. Then `merged` rounds each other part to 8 bits before the join.
  - `Edge` holds its width in pixels of the picture. `burn::title` and `burn::paint` take the timeline height for this, because a width is in pixels of the timeline.
  - A title has spans, each with its own face, size, weight, slant, underline and color.
  - Its kind aligns it, and title safe wraps it. It has one box behind the block, and its anchor places it.
- Titles draw in each export and in `frame.render`, whatever the subtitle settings are.

## Placed pictures

The plan:

- A placed clip ([spec D75](../spec/transform.md#decisions)) is a source piece with `placed` pictures (`render::Placed`). They are the picture of its clip, then the pictures of the compound clips around it.
- `Placed::of` and `Placed::at` take the picture through `ops::picture::working`. It puts a transform or a crop that is off back at its usual values. Thus the export, the viewer and the OpenTimelineIO export draw the same picture.
- `Placed.mapped` holds the map of the clip's scaling over the fit ([spec](../spec/order-of-operations.md#input-scaling-pp-292293)). `VideoPlan` sets it from the probed size of the media (`place::map_of`).
  - Why the probed size: a proxy or an upscale has another size. The map must not change with it.
  - `place::level` and `Placing::over` take the fitted rectangle, then map it about the middle of the frame (`place::mapped_rect`).
  - Thus each later stage works on the mapped picture. A stage does not know the scaling.
  - A clip with a map never takes the place of the layers below (`VideoPlan::fills`).
- `render::flatten_lanes` lays it over the tracks below, as an `Over` of a `VideoPiece::Mix` without a ramp.
- A clip at its usual values goes over the same way where its mapped picture leaves bars. Black is under it when no other layer is. A bar can be a part of a pixel ([spec §13](../spec/order-of-operations.md#the-fit-to-the-timeline)).
- Where its fitted picture leaves no bar ([spec §13](../spec/order-of-operations.md#the-limit-for-a-thin-bar)), it takes the place of the layers below (`place::fills`). Inside a placed compound clip, it takes the place of the layers of the compound.
- A picture with an alpha channel (`VideoInfo::alpha`) fills the frame only with the Alpha Mode None (`Media::opaque`). Otherwise it goes over the layers below by its Alpha Mode ([playback](playback.md#gpu-pictures)).

The pictures:

- `VideoFrames` decodes a placed layer as the player does. The shader places it at the size that it shows.
- `place::Placing` maps each pixel of its frame back to the picture (`Placing::level`).
  - `place::sized_back` maps a pixel back through Input Sizing (`InputSizing`) as one projective homography: flips, Pitch and Yaw, scale, Rotate, then Pan and Tilt. `place::chain` puts it in front of Edit Sizing.
  - A non-zero Pitch or Yaw on Input Sizing sets `LEAN_OUTSET` on `Level::outset`.
  - Why one map: the two make one transform of the source ([spec §8.35](../spec/framing.md#835-input-sizing-pp-295-3455-3460-34983500)). A crop between them would lose the picture outside the frame.
  - `Picture::sampled` gives the Input Sizing of the frame (`InputSizing::at`). Its keyframes (`SizingKey`) blend as the keyframes of a corrector do, with `Dissolve::at`.
  - `Sizing` holds Pan and Tilt in widths and heights of the frame. Why: a placement does not know the size of the timeline, and the draw can be smaller.
  - `Screen::set_resize_filter` sets the timeline's `ResizeFilter`. Each layer uses its clip's `ClipResizeFilter` or the timeline filter (`layer_kernel`, `filter_kernel`, `kernel_kind`).
- The coverage of a pixel is the product of the smoothed edges, the soft crop edges and the opacity (`place::Placing::at`).
  - The shader finds the distance of each edge in pixels (`cut`). A coverage that is not more than the rounding error of these numbers is 0.
  - Why: with Use Alpha off, an effect divides the colors by the alpha (`effect_taken`). A rounding error then gives the full color to a pixel outside the picture.
- A composite mode (`Placing::mode`) mixes in R'G'B' (D75). The shader mixes it with the layers below (`mixed`).
- Contiguous mask layers directly below a Foreground layer pair on the main stack and inside `MixDraw` (`mask_run`, `Screen::mattes`). Unpaired matte layers fall back to Normal and keep their opacity.
- A transition with two sides is one `place::Mix`. `crossing` makes one `Placed` that both sides share.
  - The two sides add up. Neither side has its own composite mode.
  - The `Placed` holds the mode of the outgoing side on that frame, or of the incoming side if there is no outgoing clip (`mode_at`). That mode mixes the `place::Mix` with the layers below.
  - Where both sides fill the frame and the crossing has no mode, the plan leaves out the layers below. Inside a placed compound clip, it leaves out only the layers of that compound clip. Nothing of them shows.
- A wipe, a Push or a Slide draws each side into its own picture. `fs_motion` wipes or moves them and lays them over the layers below ([playback](playback.md#the-viewer-thread)).

A compound clip ([spec D75](../spec/transform.md#decisions)):

- A compound clip is one picture of the frame size. `render::expanded` puts the compound clip in the `Placed` list of each clip inside it.
- `place::Mixes` makes one `place::Mix` for each compound clip in the frame.
- `MixDraw` draws the parts of a `place::Mix` over transparent, in a picture of its own. `place::Placing` draws each part by its own `Placed` only.
- A part with a composite mode reads `Below`. It holds a copy of that picture only (`IN_MIX`). `fs_mode` mixes by the alpha below, and thus a part with nothing below it stays as it is.
- `MixDraw::finished` then places that picture as one layer:
  - `blur::canvas_bind` maps it and covers it by `Mix.placing`: transform, edges, soft edges and opacity. The shader reads it as `made` 6.
  - With effects, `blur::Blurred::canvas_effects` places it with no opacity (`bared`), then runs the effects. The grid pictures of a Glow come from the same `Spare`. `blur::shown_bind` then shows it with the opacity.
  - The outer pass mixes it with the tracks below, by the mode of `Mix.placing`.
- Each layer has a `place::Extent`: the rectangle of its picture on the frame, and its grid of source pixels.
  - `Level::keeps` tells if a level leaves its picture where it was, with no crop. Then the extent goes up to the next level (`kept`).
  - A `place::Mix` with one part crops in the extent of that part (`Placing::within`). A `place::Mix` with more parts crops in the frame (`Extent::whole`).
  - A side that cuts no whole pixel cuts nothing. Thus the effects inside a compound clip with no crop can still spread past the extent.
  - The viewer draws the crop of a compound clip in the same extent (`extent_of`).
- One part alone gives its composite mode to the `place::Mix` (`parts_of`). A mode on the compound clip replaces it. A transition inside gives no mode (`run_mode`).
- A clip that fills its frame removes the layers under it from the plan (`Layer::hides`). A compound clip at its usual values with no ramp passes this on. Thus the tracks below it are not decoded. A Smooth Cut with a flat side keeps them (`Smooth::clear`).
- `Screen` keeps one picture for each depth of nesting in the frame. All the compound clips of the frame share them. A frame with no `place::Mix` frees them.

A transition at an edge of a compound clip ([spec §8.18](../spec/compound-clips.md#818-compound-clips-pp-10521054-1126)):

- `render::expanded` keeps the compound clip on its track as a clip with no tracks (`hollow`). Thus `transitions::playing` still finds the transition, and the other side plays as usual.
- `edges_on` gives the compound clip its edges. A dissolve gives its frames, and a dip to color the half of its side.
- `expanded` widens the compound clip to reach those frames. Thus the hidden frames play (`inner_layout`).
- `Around::at` gives the picture of the compound clip for a frame. `Placed::ramp` is the level of the dissolve. `place::level` multiplies it with the opacity.
- A wipe, a Push or a Slide has `Mix::moving`. Each part of that mix is one side, and `Mix::outgoing` tells which side.
- `MixDraw::moved` draws each side into `Moves` and moves the two sides onto the canvas. A side that is missing is a gap.
- The outgoing side's composite mode goes on the mix. `Ramp::moved` keeps the level of a side at 1.
- A Smooth Cut needs each side as one picture ([Smooth Cuts](#smooth-cuts)). `Nest::flat` holds the widened compound clip for it. A side that cannot morph plays as a dissolve.
- `crossing` makes one `Placed` that both sides share. It is no picture. `place::parts_of` makes a `place::Mix` of the two sides, with `added` set.
- `MixDraw::lay` adds the parts of such a `place::Mix` (`Gpu::adding`). Thus the two sides add up, then go over the layers below.
- The sides of such a `place::Mix` take no composite mode (`MixDraw::lay`).
- `edge_fades` finds the sound fades at an edge. A fade of a picture block goes to its sound block (`Project::tied`).
- `AudioPiece::Source` holds them in `edges`. The mix multiplies them with the gain.
- `clip_fades` gives the fades of a clip ([spec §9](../spec/audio.md#9-audio-pp-642-649650-743744-771-773-778779)). Their curve is `Curve::Power`. They go in `edges` too. Thus the player and the export play the same fades.
- A clip fade gives the gain 0 outside its clip, for example in the handle of a cross fade.

Dynamic Zoom and keyframes (D75):

- The `render::Placed` of a piece has a `Run`: where the piece starts in its clip. `VideoPiece::part` and `Placed::after` move the `Run` with the piece.
- `VideoFrames` gives `place::Placing` the `Run` of the frame. `Placed::zoomed` gives the Dynamic Zoom box of that frame.
- A clip inside a compound clip keeps the `Run` of its own frames (`render::inside`). In a reversed compound clip, the `Run` goes backward. In a frozen one, it holds its frame (`Run::held`).
- `Placed` also holds the keyframe frame of the piece (`source`). On a clip with a speed, it is a frame of the retimed source.
- `Picture::sampled` reads each keyed value of the picture at that frame.
- `Effect::sampled` reads each keyed value of an effect at that frame. `Working::of` then builds the work of the effect from plain values.
- `layer_size` fits the layer for the closer Dynamic Zoom box (`DynamicZoom::closest`), the largest zoom key, the largest Input Sizing scale (`InputSizing::largest_scale`) and the map (`place::detail`).
- The viewer and the export both take this `Placing`. Thus there is one draw path.
- The composition of a `Placed` picture holds the motion paths of its patterns ([model](model.md#motion-paths)).
  - `place::Placing` takes the keyframe frame to the frame of the file with the clock of the piece (`Placed.clock`, `FileClock::frame`). `Pattern::area_at` then gives the box of the pattern there.
  - Why: a path is on frames of the file. The keyframe frame of a clip with a speed is a frame of the retimed source.
  - A path shares its samples with the project, behind an `Arc`. Thus a placed picture and `Placed::after` copy no sample, and two plans of one project compare them by their place in memory.
  - The key of a render cache holds only the paths of the patterns that masks follow (`Placed::hold`). For one frame, it holds only their boxes on that frame.

Soft crop edges:

- `place::Level` holds the crop (`shown`), the hard edges that it draws (`edge`), its soft edges (`place::Soft`) and its `opacity`.
- The crop softness and the width of the mapped picture give the length of the fade. A softness above 0 grows `edge` past the crop by the fade.
- `place::Placing::bounds` and `place::Placing::share` use `edge`. The handles in the viewer use `shown`.

## Effects

The effects of a picture ([spec §8.16](../spec/effects.md#816-effects-pp-765-3526-3536)):

- `place::Placing` holds the effects of the picture and of the compound clips around it, the inner ones first (`Placing.effects`).
  - The effects of a compound clip that mixes first are on its `place::Mix` ([placed pictures](#placed-pictures)).
- Each `place::Working` holds the blend, Use Alpha and the `place::Work` of its kind.
  - An effect that is off, or at a blend of 0, is left out (`Working::of`).
- `place::OnFrame` holds what an effect takes from the placement at the frame:
  - The size of the picture on the frame: its mapped size, multiplied by each Zoom X and each Zoom Y.
  - The middle of the picture on the frame, through the levels. A Dynamic Zoom box does not move it.
  - The rotation of the picture (`OnFrame.turn`).
- `place::Blurring` holds the sigma of each channel across and down, in pixels of the canvas, and the border.
  - The sigma is that of `GaussianBlur::spreads` for the size of the picture on the frame.
  - A blur with no sigma and Use Alpha on is left out.
- `place::Tiling` holds the grid of a Mosaic Blur.
  - That is the cell shape, the size of a cell, the step between columns, the origin and the size of the box.
  - It also holds Blur Alpha and Whole Cells Only.
  - The size of a cell comes from the area of the picture on the frame (`MosaicBlur::CELL`).
  - The origin is the middle of the picture on the frame, moved by Position and the offsets.
    - Position is a point of the picture. Thus it turns with the picture. The offsets and the cells keep the directions of the frame.
  - Its sizes are in samples. Antialias Result gives two samples for each pixel.
  - The origin is reduced by two steps and two cell heights. That keeps it exact at a high Pixel Frequency.
- `place::Glowing` holds what `fs_glow` needs for a Glow.
  - `place::GlowSpread` holds the sigma of each color across and down, for one glow, and its grid. The sigma comes from the area of the picture on the frame (`Glow::SIGMA`).
  - `place::GlowNoise` holds the Atmosphere noise at this frame. `Placed.frame` gives the frame of the clip.
  - `Effect::moves_by_itself` is true for a Glow with Atmosphere, and for a Film Grain without Freeze or with Freeze keyframes. Then `render_cache` keeps a frame for each frame of the clip, and not one frame for a still.
- `place::Graining` holds what `fs_grain` needs for a Film Grain. `place::GrainTile` holds what makes its picture of noise.
  - With Freeze, the grain is that of `OnFrame.held`: the clip frame of the latest Freeze keyframe. In a composition, `first_reaching` finds the first clip frame whose composition frame reaches that keyframe.
- `place::Shading` holds the shape of a Vignette: its radius, its cells, its boxes and the place of its first cell.
  - The fit of the picture sets its size (`OnFrame.fit`). Thus a Zoom and a Pan do not change the shape.
- `place::Sharpening` holds the gain of each band of a Sharpen, for the brightness and for the colors.
  - A Sharpen with all gains at 0 and Use Alpha on is no work at all (`Sharpening::still`).
- `place::Converting` holds the two curves, the matrix, the two OOTFs, the `GamutMapping` and the `Toning` of a Color Space Transform.
  - `Converting::white` is the nits of 1.0 for the ST2084 and HLG curves: `REFERENCE_WHITE`, or `SDR_PEAK` with the 203-nit box off.
  - `place::Toning` holds the tone mapping method, the `Light` of each side and the two steps between scene and display light. It also holds the custom peaks, the sliders and the input luminance weights.
  - `place::GamutMapping` holds None, Clip or `GamutMapping::Compress` with the knee, maximum and output luminance weights.
  - `TransformGamma::light` gives the kind of light of each gamma. `Toning::of` decides the steps from the two kinds.
    - A scene side holds the top of its curve, if the curve has one (`Curve::top`). An HDR side holds its peak and the limit of its display light.
  - `color_spaces::Curve` gives each curve as a kind and twelve numbers (`Curve::shader`). One kind serves all the curves of one form.
  - `color_spaces::between` makes the matrix through CIE XYZ, from the primaries and the white of `TransformSpace::primaries`.
  - `color_spaces::adapted` adds a linear CAT02 between the two whites. `Converting::of` takes it when Use White Point Adaptation is on.
    - The whites of the CAT02 come from `TransformSpace::adapts_to`. It is the white of the matrix, except for DCDM: the DCI white.
  - `TransformGamma::ootf` gives the OOTF of a gamma: its scale, its gain and its two curves. `Ootf::curves` gives the usual two: Rec.709 and Gamma 2.4.
    - With Use HDR Standard Conversion off, an HLG gamma has the HLG OOTF. Its curves are `Curve::HlgCamera` and `Curve::Hlg`.
    - `Curve::HlgCamera` is the HLG kind with a gamma of 1: the HLG camera curve alone.
    - Thus the OOTF uses the curves of the menus, and no second copy of them.
  - With both OOTF boxes on, `Converting::of` gives no inverse OOTF.
  - `color_spaces::auto_ootf` sets the two OOTF boxes from `OotfDomain` when an edit changes an input or output gamma.
  - `Converting::pre_divide_post_multiply` defaults to true. An Effects-page `ToolType::ColorSpaceTransform` node sets it from `Node::pre_divide_post_multiply`.
  - The same input and output, no OOTF, no gamut mapping and no tone mapping is no work at all (`Converting::still`).
  - Use timeline is an item of `TransformSpace` and `TransformGamma`. `TransformSpace::on` and `TransformGamma::on` give the item for a timeline.
    - `Screen::draw` sets each Use timeline to the timeline color space before it places the layers (`Picture::on_timeline`).
    - Why there: each picture goes through `Screen::draw`, and only it knows the timeline color space of the frame.
    - Elsewhere, Use timeline gives the SDR timeline. The size and the bounds of a layer do not change with it.
  - `color_spaces` also has the primaries and the matrices of the scopes and the HDR metadata. Thus each set of primaries is in one place.

The draw:

- `Screen::draw` draws a layer with effects into a picture of its own, with no opacity (`bared`).
- `blur::Blurred` keeps that picture for each such layer. It also keeps two pictures for the passes.
- `blur::steps` gives the passes of one effect: a pipeline and its parameters for each pass. `blur::effects_into` runs them.
- `fs_blur` blurs across and then down, in passes (`blur::passes`).
- `fs_mosaic` makes the mosaic in three passes (`blur::mosaic_bytes`):
  - The color of a cell is the mean of a box. The first two passes make a table of these means, across and then down.
  - Only the columns and the rows that hold a middle of a cell get a mean. Thus the cost does not grow with the size of a cell.
  - The third pass finds the cell of each pixel and reads its color from the table (`mosaic_nearest`).
  - With Antialias Result, the third pass finds the cell of each of the four samples of a pixel, and takes their mean.
  - The third pass applies Blur Alpha and Whole Cells Only to each sample (`mosaic_alpha`). With Use Alpha off, it does not.
- `fs_glow` makes the last pass of a Glow (`blur::glow_into`):
  - `fs_glow_mask` draws the mask of the shiny parts into a picture of its own. All the blurs read it, and `fs_glow` reads it for Source Recovery.
  - A large sigma blurs on a coarse grid (`blur::GlowGrid`). Why: the cost of `fs_blur` grows with the sigma, and a glow can have a sigma of hundreds of pixels.
    - `fs_glow_cells` takes the mask to the grid with a tent filter. A box filter moves the small details by up to half a cell.
    - `fs_blur` then blurs on the grid, and `glow_blurred` reads the grid with a cubic curve.
    - The blurs of one Glow share a grid where they can. A grid with a sigma of less than a fixed number of cells gets smaller cells.
  - A small sigma blurs each pixel, through the same `fs_blur`.
  - The tail window of the blur is in `blur_end`.
  - `blur::Blurred` keeps the grid pictures of a Glow in an `Lru` (`Spare`). A change of the frame size clears it. Its size bounds the bytes.
  - `glow_atmosphere` makes the noise in the shader, with no picture of its own.
- `fs_grain` makes the last pass of a Film Grain (`blur::grain_into`):
  - `grain::tile_bytes` makes a picture of noise at the size of the canvas, with an inverse Fourier transform. Why: a filter of that spectrum in the shader costs more at each frame.
  - `grain::amplitudes` adds the folds of the spectrum at each frequency of the canvas ([spec §8.16](../spec/effects.md#816-effects-pp-765-3526-3536)).
    - A ring that is wide in cycles for each pixel of the frame gives a flat sum. Then it uses a flat spectrum. Why: that sum has many folds, and they change nothing.
    - A canvas with fewer pixels than the frame keeps the mean of the frame's pixels in each of its pixels (`grain::Shrunk`). `Screen::set_frame_size` gives the frame.
    - On such a canvas the spectrum also holds Softness, and `fs_blur` does not soften the noise. Why: a Gaussian curve of less than one pixel blurs too little.
  - `blur::Blurred` keeps two of these pictures in an `Lru` (`Tiles`). A change of the frame size clears it. Its size bounds the bytes.
  - `fs_grain_noise` reads that picture at the shift of this frame (`grain::shift`). It applies `grain_bent` or Symmetry per channel, then blends Saturation and applies gains.
  - `fs_blur` softens the noise. With Detail Loss, it also blurs the colors without their alpha, into two of the `Spare` pictures.
- `vignette::cells` makes the shape of a Vignette in compute passes, before its one fragment pass:
  - The `mask` entry fills the cells. The `run` entry makes each box blur, one line at a time, with a running sum.
  - Why: a running sum costs the same at each box width. The widest boxes are hundreds of cells wide.
  - The cells are 32-bit floats in a storage buffer.
  - `Blurred` keeps the two buffers (`vignette::Cells`). Each frame makes the cells again, so there is no cache to keep up to date.
  - The effects of a compound clip use the same buffers (`Blurred::canvas_effects`).
- `fs_vignette` reads the cells and mixes the Color (`vignette_shape`, `vignette_mixed`).
  - `vignette_mixed` uses `mixed`, the formulas of a layer's mode, with two rules of its own.
  - Divide takes a Color below 0 as 0. Hue with a gray Color takes a fixed hue.
- `fs_sharpen_taken` writes the colors that a Sharpen works on into one of the two pictures.
- `sharpen::planes` makes the changes of a Sharpen in compute passes, before its one fragment pass:
  - The `split` entry makes the plane. The `linked` entry makes the links. The `sweep` entry makes one half sweep of a solve.
  - The `collect` entry adds a solve to the result, with the gains of two bands. Thus the result needs no buffer for each band.
  - A half sweep writes only the pixels of one color of a checkerboard, and reads only the other color. Thus it works in place.
  - A half sweep and the `collect` entry work on differences from the plane. Thus a flat area has a change of exactly 0, and rounding does not move it.
  - The planes are 32-bit floats in storage buffers.
  - `Blurred` keeps the buffers (`sharpen::Planes`) until the size changes. Each frame makes the planes again, so there is no cache to keep up to date.
  - The color planes are made only when a color gain is not 0. At a Sharpen Chroma of 1 the color gains are 0 (`Sharpening`).
- `fs_sharpen` adds the changes to the colors. Each change is for the output, so the colors need no second conversion.
- `fs_color_transform` does a Color Space Transform in one pass.
  - `curve_decoded` gives the linear light of a code value. `curve_encoded` gives the code value of the linear light.
  - Each switches on the kind of the curve. The kinds are a power, a power with a linear toe, and four forms with a log.
  - `decoded` and `encoded` work on the three values. They add the kinds PQ and HLG, because HLG uses the luminance of the three.
    - PQ uses `decode` of `transfer.wgsl` and `encode` of `picture.wgsl`. HLG uses `hlg_scene` and `hlg_signal` of `transfer.wgsl`.
    - Thus the timeline and the effect share one copy of each HDR curve.
  - `scene_to_display` and `display_to_scene` do the OOTF with `encoded` and `decoded`.
    - Each takes a `Look`: the kinds and the numbers of two curves. The tone steps, the inverse OOTF and the forward OOTF each have one.
  - Tone Mapping uses the same two functions for its steps between scene and display light. `reach` gives the scale of an HDR side.
    - `tone_levels` finds the peaks, the top, the low end and the limit from the two curves: `decoded` at the codes 0 and 1.
    - Why in the shader: the curves are only in WGSL. A second copy in Rust could drift from the first.
    - `tone_mapped_scene` runs each method in input-gamut scene light: Clip, Simple (`simple_fwd_one` and `simple_inv_one`), Luminance Mapping, DaVinci (`drt_ab`) and Saturation Preserving.
    - `sat_compressed` runs Saturation Compression in output-gamut linear light after the matrix, with a two-piece quadratic spline and luminance restoration.
    - `displayed` does the steps after the matrix and gamut mapping. Then the display light stops at the limit, when there is one.
    - The codes of the low end and of a gray at the top, through the same steps, bound the code (`fs_color_transform`).
    - Why on the code: for each curve without HLG, a stop on the code is a stop on the light. HLG takes its luminance before the stop.
  - With the same color space in and out, it skips the matrix. Why: a code value far above 1 can decode past the range of a 32-bit float, and 0 × infinity is NaN.
  - `finite` keeps the values of each step in the range of 32-bit floats. Why: an infinite value through a matrix with values of two signs gives NaN.
  - It always works on the color without its alpha and multiplies the output by the alpha. Use Alpha does not change it.
- A canvas with fewer pixels than the frame draws a frame with a Sharpen whole, at the frame size (`place::whole_frame`, `Working::at_frame_size`).
  - A second `Screen` draws the layers, the compound clips, the adjustment clips and the timeline grade at the frame size (`Screen::draw_whole`).
  - `Blurred::scaled` then scales that picture onto the canvas once. The subtitles and the output LUT come after it.
  - Why the whole frame: the Sharpen of an adjustment clip or a compound clip works on the layers below it or inside it.
  - A frame with a side larger than the largest texture of the GPU keeps the canvas size. The second `Screen` never draws a whole frame itself.
  - An export keeps that second `Screen` until it ends. The viewer frees it at the next frame with no such Sharpen.
  - In such a frame, `VideoFrames` makes its pictures at the frame size (`VideoFrames::made_size`). These are the titles, the generators and the retimed, upscaled and Smooth Cut frames.
- The last pass of an effect mixes its result with the picture that came in, by the blend (`effect_mixed`).
- `blur::landed` ends each effect, of each kind. A clip effect has no mask, thus `blur::landed` copies the result.
- With Use Alpha off, the first pass takes the colors without their alpha (`effect_taken`). Thus a clear part of the picture does not make it darker.
  - The area around the picture stays black, and the last pass keeps the alpha of the picture that came in.
- A Glow and a Sharpen also take the colors without their alpha with Use Alpha on (`glow_taken`, `fs_sharpen_taken`), as measured ([spec §8.16](../spec/effects.md#816-effects-pp-765-3526-3536)).
  - A Sharpen multiplies its result by the alpha again. A Glow with Use Alpha on mixes its result with those colors, and gives it the alpha of `fs_glow`.
- Then the layer goes over the layers below, with its opacity and its mode, as other layers do (`blur::shown_bind`).
  - A layer in the normal mode draws its premultiplied colors as they are (`placed`). Why: `mosaic_alpha` can give more color than alpha, or color with no alpha. That color adds to the layers below.

## The grade

The grade of a clip (`model::Grade`, the `grade.set` request, the Color page):

- A grade is a list of nodes (`GradeNode`). Each node is a corrector (`model::Corrector`) or a mixer (`GradeTool`).
  - A corrector can hold one video effect (`GradeNode::effect`). `ops::grade` edits it through `grade.effect.add`, `grade.effect.set`, `grade.effect.key`, `grade.effect.reset` and `grade.effect.remove`.
  - Each input holds a link (`GradeLink`): the number of a node and the output that the link leaves, RGB or key. The number 0 is the picture that comes in.
  - A link also holds the order in which it was made (`made`). Two links are the same when they leave the same output, whatever their order.
  - A link from a splitter also holds which of its three RGB outputs it leaves (`GradeLink::output`).
  - `Grade::output` is the link that goes out.
  - `Grade::alpha` is the Alpha Output of a clip grade (`AlphaOutput`), with the link that gives the alpha of the clip.
    - `Grade::ends_mut` gives both links. Thus a renumber, a removed node and `stamped` change the alpha link as they change the output.
    - A splitter output does not go to the alpha link, as it does not go to a key input. The key slot of a link reads channel 0 only.
      - Thus `ops::grade::checked` refuses it, and a removed node whose input is a splitter leaves the alpha link empty.
    - `Grade::stacked` keeps the alpha link of the last layer that has one.
  - Why: a key output can go to an RGB input, and an RGB output to a key input. The place of a link gives only the kind of its input.
  - `ops::grade::checked` refuses a number past the last node, a node on its own input and a loop.
  - It also refuses a key from a node with no key output, and a picture from a key mixer (`gives`).
  - It also refuses a corrector without one input and a mixer without an input.
  - It also refuses a splitter without one input, a combiner without three inputs and a link from a splitter into a key input.
  - `ops::grade` changes the tree for `grade.add`, `grade.remove`, `grade.connect`, `grade.input.remove`, `grade.alpha.add` and `grade.alpha.remove`. A removed node gives each node after it one number less (`renumbered`).
  - After `grade.add` and `grade.connect`, `stamped` gives each new link the next `made` number. After `grade.add`, `walked` numbers the nodes again, in the order of a walk from the source.
  - Why: the node numbers then follow the measured rule of the spec (§8.21).
- A clip grade holds node stack layer 1 in its own nodes and the layers after it in `Grade::layers`. Each layer is a `Grade` of its own.
  - `ops::grade::stored` gives one layer (`Grade::layer`), and `store` puts it back (`Grade::with_layer`). Thus each request changes one layer and numbers its nodes from 1.
  - `with_layer` removes the usual layers at the end. Thus a clip with one changed layer stores no empty layers after it.
  - A lower `node_stack_layers` count moves the layers above it to `Grade::kept_layers`, in each clip of the project (`ops::grade::count_layers`, `Grade::counted`). A higher count moves them back.
  - `ops::grade::clear_layers` resets each layer for `grade.clear` with `all_layers` (`Grade::reset_layers`). It keeps `kept_layers`.
- A shared node (`SharedNode`) is in `Project::shared_nodes`. Each copy holds its number in `GradeNode::shared`. `ops::shared` has the requests.
  - `GradeNode::shared_part` gives the settings that each copy shares. `GradeNode::take_shared` gives them to a copy, and keeps its links, its place and its Magic Mask.
  - `ops::grade::edited` gives the grade before and after each change to `ops::shared::took`. A changed copy changes `SharedNode::node`.
  - `took` then gives the new settings to the other copies at once, with `synced`. Why: a later change in the same `apply` can be on another copy, and that copy must not hold the old settings.
  - `append_graph` gives the copies that it adds the settings of their shared nodes first (`ops::shared::current`). Why: a still keeps its copies as they were at the grab, and `took` must not take those settings.
  - Why: a change finds its copy by its settings, not by its number. The numbers change when a node is added or removed.
  - After each request, `ops::shared::synced` gives the settings of the shared node to each copy that differs, in each timeline and compound clip. It unlinks a copy of no shared node.
  - Why: a copied clip, grade or still brings its copies. The copies then follow the shared node.
  - `synced` writes only to the tracks that hold such a copy. Thus a request that changes no copy copies no track.
  - The timeline grade and a group grade hold copies. `each_node` also walks `Timeline::grade` and each grade of a group (`ColorGroup::grades_mut`).
  - The import of a timeline unlinks the copies in its timeline grade and its group grades (`Grade::unshared`). Why: the file has no shared nodes.
  - Each shared node has a label, and no two have the same label. `share` gives a node with no label one. `took` refuses a change that breaks this (`labels_free`).
  - `CopiedNode::shared` carries the link of a copied node. `ops::grade::paste` then makes the target a copy (`GradeNode::take_shared`).
  - A group grade has no keyframes. Thus `took` refuses a keyframe on a shared node with a copy in a group grade (`in_group`).
  - `grade.cleanup` sets the place of each node (`cleanup`, `spread`). The column comes from its longest path from the source. The row comes from the nodes that take its picture.
  - With an `area`, `filled` then stretches the columns and the rows to fill it. The nodes never come closer than in the grid.
  - `grade.swap` and `grade.paste` change the settings of correctors, not the tree. A copied keyframe keeps its distance from the start of its clip (`start_of`).
  - `grade.apply` puts a whole clip grade in other clips (`ops::grade::apply`). The keyframes keep their source frames, because a clip grade keeps its keyframes on source frames.
  - `put_whole` passes each whole grade that goes into a clip to `grade_mattes::fit`. A matte node on an item of another clip gets a matte of this clip.
    - Why there: `grade.apply`, a still and Append Node Graph all put the grade into the clip in that one place.
    - A matte of this clip that is out of the pool stays on the node. Thus a removed matte gives 0, and Undo gives it back.
  - `grade.ripple` (`ops::ripple::ripple`) compares the JSON of two `CopiedNode` values, part by part. Why: one comparison covers each setting of a corrector, also a new one.
    - A part that only one side has goes whole. Why: a part at its usual value is left out of the JSON, and a part of it could be incomplete.
    - A Custom curve of one channel goes whole (`WHOLE_LISTS`). Why: the points of two curves do not mix into a valid curve.
    - Each target then takes the changed parts on a copy of its own settings, and `grade.paste` stores it.
    - `on_keys` puts the same parts on each keyframe of the target. A keyframe leaves out a part at its usual value, so `on_keys` adds that part first.
    - When the keyframes of the source changed, they go whole, and `on_keys` does nothing.
  - `grade.append_node` (`ops::grade::append_node`) makes a grade of one copy of the corrector. `append_graph` adds it to each target, as for Append Node Graph.
  - A mixer input that took a removed node takes nothing. Thus a mixer keeps the place of each input.
  - A removed or extracted node loses the links from its key output, and the links from its RGB output to key inputs (`unkeyed`). The other links that took its picture move (`retake`).
  - A serial node takes the picture of the node before it. The oldest link that took that picture then takes the picture of the new node (`oldest_taker`).
  - A serial node after a key mixer takes the key of the mixer. The oldest link that took that key then takes the picture of the new node.
  - Why: a key mixer has only a key output. The links between key and RGB ports carry the key through the new corrector.
- `Placing::new` adds the grade after the effects of the clip, as the last `place::Working` (`Work::Grade`).
  - Thus the grade runs after the effects and before the composite mode and the opacity ([spec §13](../spec/order-of-operations.md#13-order-of-operations-pp-287296-3407)).
  - A grade at its defaults is left out (`Grade::is_usual`): one corrector at its defaults.
- `Graded::of` makes the tree into a list of passes on numbered textures (`grade::Pass`). A grade with only copies is no grade.
  - First `Grade::stacked` joins the node stack layers into one tree. Each layer gets the numbers after the layers under it.
  - A link from the picture that comes into a layer becomes the `output` link of the layer under it. Thus a layer takes the result of the one before it.
  - Why: the passes, the thumbnails and the render cache then need no case for layers.
  - `grade::complete` tells if the grade works. Else the grade does nothing, as in the spec (§8.21).
  - It works when something goes out, each input of a corrector has a link, and each node goes somewhere.
  - It also needs a link on each Parallel Mixer and Layer Mixer. A Key Mixer with no link gives a key of 1. A node that gives only its key goes somewhere.
  - `grade::order` puts each node after the nodes on its inputs.
  - Texture 0 is the picture of the clip. A node writes on the texture of its first input when no other node reads it later. Else a `Copy` pass first gives it a new texture (`Registers`).
  - Why: most trees then need no texture more than the picture.
  - A corrector that is off or at its defaults takes the texture of its input. It costs no pass.
  - A `Correct` pass runs `grade_into` with the `Grading` of the corrector and its key (`grade::Key`). The key is the share of the change that the pass keeps.
  - A corrector with no window that is on has one key for all pixels (`Key::Flat`, `KeyOutput::of`). It is from 0 to 1.
  - A corrector with a window that is on gets a `Key` pass first. It draws the key of the windows into a texture (`Key::Map`). The `Correct`, `Layer` and tap passes of the corrector read it.
  - The key texture comes from the same `Registers` as the pictures. It is free again after its last use (`Registers::used`).
  - A corrector takes a link on its key input (`GradeNode::key_from`). A key mixer takes links on its key inputs. `GradeNode::links` gives each link to `grade::order`.
  - The plan has a picture slot and a key slot for each node and for the source (`picture_of`, `key_of`). A link between an RGB port and a key port reads a second slot.
    - The key of node v as a picture is in picture slot v plus the slot count. A `Gray` pass makes it with `fs_key_gray`: R, G and B are the key.
    - The gray picture takes the alpha of the source texture. Why: each picture of the grade has the alpha of the clip.
    - The picture of node v as a key is in key slot v plus the slot count. A `Luma` pass makes it with `fs_key_luma`, from the colors without their alpha (`grade_luma`).
    - `converted` adds these passes after node v, only when a node reads them. `Uses::all` counts the readers of a gray picture, and `Uses::counts` the readers of a luma key.
    - The stages after them read the slot as any picture or key. Thus no stage looks at the kind of the link on its input.
    - A gray picture reads the source for its alpha. Thus the source stays until the last `Gray` pass.
    - `grade::passed` takes a gray picture as a picture from the source. A Parallel Mixer with a gray picture on an input thus has the source as its base.
  - The link of the Alpha Output counts as one more reader of a key slot. After the last node, an `Alpha` pass changes the output with `fs_key_alpha`.
    - It clamps the key to 0 to 1 and puts it in the place of the alpha. The colors without their alpha get the key as their alpha.
    - Why: the alpha of the media is not in the measured alpha. The picture of a clip is premultiplied, and the placement composites it as any clip with alpha.
    - The alpha of the picture also holds the crop and the soft edge. These go too.
      - Why: `Blurred::layer` draws the picture with its crop before the effects and the grade. Thus the nodes get the cropped picture.
      - `blur::shown_bind` then shows the layer with no crop of its own. Thus the crop does not cut the Alpha Output.
    - An Alpha Output with no link gets an `Alpha` pass with a key of 1.
    - `Grade::stacked` takes the Alpha Output of the last layer that has one, also with no link.
    - The plans that read the picture into a node for analysis leave the Alpha Output out (`mask_plan`, `solo_plan`).
  - `key_steps` gives the steps of the key of a node. Each step folds one key into the key so far (`KeyFold`, `key_join`), in the order of the spec ([spec §8.21](../spec/color-nodes.md#821-color-page-nodes-pp-33853399-34093415)).
    - A corrector folds the key of its windows first, then the key of its qualifier, its Magic Mask and the key on its key input. A key mixer folds its Mask inputs, then its Matte inputs.
    - A qualifier at its usual values is no step. The Matte of the Qualifier row folds as a Matte input. The Mask of the row folds as a Mask input.
    - The last step clamps the key and applies the Key Output.
    - A Magic Mask that is the only step takes its key with no join (`KeyFold::alone`).
  - `shape_of` tells if the key of a node is one value for all pixels (`Shape::Flat`) or a texture (`Shape::Map`). Flat keys fold on the CPU and cost no pass.
  - A `KeyFold` pass folds a texture key with `fs_key_fold`. A node with windows and no key input keeps its one `Key` pass.
  - A `Qualify` pass makes the key of a qualifier with `fs_key_qualify`, from the picture that comes into the node (`Qualifying`).
    - `Qualifier::parts` gives the parts that are on in the mode (`QualifierMode`). In `Lum`, the Hue and Sat parts are off.
    - In `Rgb`, the pass takes the smallest key of the channels that are on (`Qualifier::rgb_edges`). In `Hsl` and `Lum`, it takes the product of the parts.
    - In `ThreeD`, `Qualifier::pack_three_d_strokes` packs enabled positive and negative `QualifierStroke` polylines into a storage buffer (`qualifier_strokes`). `fs_key_qualify` evaluates distance in `Qualifier3dSpace` (`Yuv`, `Hsl`, `Hsp` or `Lab`) with `Qualifier3dMode` falloff.
    - When `Qualifier::despill_chroma` is active in `ThreeD`, a `Pass::Despill` pass (`fs_key_despill`) suppresses spill along the keyed chroma axis while preserving luma.
    - A node with only a qualifier and the Qualifier row at its usual values keeps its `Qualify` pass (`key_qualify_into`).
    - `Qualifier::uses_phi` enables the Q remap for `Lum` and for `Hsl` with a part off. `Rgb` and `ThreeD` do not remap.
    - Matte Finesse runs inside `key_qualify_into`: Blur Radius (`Qualifier::blur_sigma`) runs before Q, then Clean Black and Clean White (`Qualifier::clean_params`, `Qualifier::clean_sigma`, `fs_key_clean`) run after Q.
    - Morph (`Qualifier::morph_radius_px`) runs last with `fs_key_morph_disk`, using separable `fs_key_morph_box` bounds for larger radii.
    - Why: this matches the measured order of Blur Radius, Q, Clean Black, Clean White and Morph ([spec §8.28](../spec/color-windows.md#828-qualifier-pp-32383256-3263-3436)).
  - A `Mask` pass makes the key of a Magic Mask with `fs_mask_key`, from the maps of the frame (`Masking`). A `KeyFold` always follows it ([analysis](analysis.md#subject-masks)).
    - A Magic Mask with no map of the frame is the flat key 1 (`unmapped`). It needs no pass.
  - A key on a key input with a Blur Radius other than 0 gets a copy and a `KeyBlur` pass. `key_blur_spread` gives the sigma of each axis from `KEY_BLUR_STEP` and the frame height.
    - A Blur Radius below 0 then adds a `KeySharpen` pass. It gives twice the key minus its blur, as measured (spec §8.21).
  - `cut_off` tells if a corrector takes its key input from the key output of a corrector that is off. Its key is then 0, and it reads no key from its links.
  - A Key Mixer skips an input from the key output of a corrector that is off, as an input with no link (`switched_off`).
  - `Uses::counts` counts the readers of each key, from the last node back. A node counts its own key only when it is on and needs it. Only then do the keys on its links count.
  - Why: each key texture is then free after its last reader, and a key that nothing reads costs no pass.
  - The same walk adds the reads of a picture that a luma key or a second texture (`Uses::twice`) needs. Each node then has all its readers before the walk comes to it.
  - A key mixer makes no picture. `grade::passed` and the counts of the pictures skip it.
  - A splitter has a picture slot for each output (`split_slots`). Output 0 has slot v. Output j has slot v plus j + 1 times the slot count.
    - Thus the plan has `SLOTS` picture slots for each node: the picture, the key as a picture, green and blue.
    - A `Spread` pass gives one channel of the input in R, G and B, for each output that a node reads. An output that no node reads costs no pass.
    - `grade::passed` gives each output its own path. Thus the base of two outputs of one splitter is the input of the splitter.
  - A combiner takes the texture of its first input that has a link. A `Take` pass then puts the channel of each other linked input into it.
    - A `Clear` pass sets the channel of an input with no link to 0.
  - A matte node has no input. Its picture comes from the file of a pool item (`MatteNode`, `Pass::Matte`).
    - `render::mattes_of` gives one `MatteFile` for each `(media, MatteTiming)` pair that the matte nodes of a grade name. `Placed::mattes` carries them.
    - `VideoFrames::matte_frames` reads the frame of each entry for the source frame of the clip (`MatteFile::frame_at`, `MatteTiming::frame_at`).
    - When `Loop` is off and the frame falls outside `0..frames`, `matte_frames` omits the frame so `Pass::Matte` outputs 0.
    - `VideoFrames::matte_picture` reads it with a `VideoFrames` of its own, at the timeline size. Thus the file takes the input stage of a clip.
    - The picture with no alpha stays on the GPU (`Handoff::Held`). The alpha side comes back as a float frame with its alpha.
      - Why: a held frame keeps only RGB.
    - `MatteFile::alpha` is there only when a matte node of the pair has `lum` off. Why: only that output reads the alpha of the file.
    - The frames go with the layer to the screen (`MatteFrame`, `Matted`). `Blurred::mattes` puts them into textures of that layer (`MatteTexture`).
      - The node thumbnails of the clip read the same textures (`Blurred::layer_mattes`).
    - A `Matte` pass draws a texture into a register with `fs_matte`.
      - With `lock` on, `matte_map` maps through the clip Edit transform (`Spot::matte_locked`).
      - With `lock` off, `matte_map` ignores the Edit transform and chains `Spot::matte_free` with `place::sized_back` of `MatteTransform::as_sizing`.
      - Integer shifts take one texel directly, and fractional shifts or scaling resample with `resize_weight`.
    - Outside the matte, each value is 0. A pool item or timing with no texture also gives 0: the pass clears the register.
    - The key outputs have key slots of their own (`KEY_SLOTS`, `key_of`). `matted` gives the Alpha a `Luma` pass with `lum` on.
    - A `Spread` pass gives each color that a node reads. Thus an output that no node reads costs no pass.
    - In `Graded::tapped`, each matte node adds an opaque `Pass::Gray` of its Alpha output and emits a `Tap` for its grayscale preview.
  - A corrector whose picture no node reads gives only its key. It gets no `Correct` pass, except in `Graded::tapped`, where its thumbnail shows its picture.
  - `Keying::shaped` gives each window in pixels of the timeline frame, in the order of the join ([spec §8.23](../spec/color-windows.md#823-windows-pp-32653279)). `fs_window_key` makes the key, with the Key Output.
  - `track_on` gives the matrix of a tracked window in pixels of the timeline frame, with y down.
    - `Shaped::track` holds its inverse. `window_moved` maps each pixel with it before `window_one` and `window_curve` read the pixel.
    - Why: the key of a tracked circle is its own key at the place that the inverse of the matrix gives ([spec §8.23](../spec/color-windows.md#823-windows-pp-32653279)).
    - A polygon has the identity as `Shaped::track`. `moved` moves its corners before they go to whole pixels. Why: the measured polygon fits this.
    - A linear window has the identity too. `shaped_on` puts its corners in pixels of the frame and moves them (`Outline::Linear`, `quad`).
      - `ramp` holds half the width of the ramp of each side, in pixels of the frame.
      - It is the distance from the moved side to the moved outer end of the softness at the first corner of the side.
      - `inside` is the sign that makes the distance to a side positive inside. It changes when the matrix mirrors the window.
      - Why: each measured ramp has one width along its side. Without a track, this gives the key that the window has in its own frame.
  - A curve goes to the GPU as two closed paths of lines: the inner and the outer path (`flattened`, `mitred`).
  - A curve with dragged softness points gets each path from its own points: the curve points with their moves (`inner`, `outer`).
    - `flatten_into` halves each Bezier segment until its handles are within `FLAT_ERROR` pixel of the chord, `FLAT_DEPTH` times at most.
  - A curve with Soft 1 needs a blur of its hard key. `curves_blurred` draws up to `CURVE_CHANNELS` such keys into the channels of one texture (`fs_window_curves`).
    - It blurs each channel with its own sigma, as the Gaussian blur of an effect. `texel_spread` gives the sigma in texels.
  - With more soft curves, `key_runs` splits the windows into runs. Each run is one draw of `fs_window_key`.
    - A run passes the state of the join to the next run in a texture of the `KEY_SLOTS`. The last run writes the key.
  - The grade works on textures of the render size. `texel_map` maps each fragment to a pixel of the timeline frame.
  - `texel_map` gives `back` the index of the texel, not its middle. Why: Edit Sizing acts on a window about the pixel W/2, H/2 ([spec §8.23](../spec/color-windows.md#823-windows-pp-32653279)).
  - `back` of `Work::Grade` maps a pixel of the work texture to the timeline frame. A clip chains its placement and its fit. The timeline grade uses `frame_back`, and a thumbnail `shot_back`.
  - Why: a window moves with the Edit Sizing of its clip, but the grade works after Edit Sizing ([spec §8.23](../spec/color-windows.md#823-windows-pp-32653279)).
  - A corrector with the key 0 also takes the texture of its input. A Layer Mixer that reads it gives it no `Layer` pass.
  - A `Parallel` pass adds the change of one input: mix + input − base.
  - `grade::base` finds the base: the nearest node that each path to each input goes through. An input counts for its own path.
  - `grade::passed` gives these nodes for each node, from the source, in the order of `grade::order`.
  - A `Layer` pass puts one input over the mix of the inputs before it, with the composite mode of the mixer. The passes go in input order.
  - The `Layer` pass mixes by the key of that input. Thus the input past the first needs the whole change of its corrector (`Uses::over`).
  - When other nodes also read that corrector and its key is above 0 and below 1, the corrector gets two textures (`Uses::twice`).
  - One texture holds the whole change for the Layer Mixers (`Uses::whole`). A `Layer` pass in Normal with the key gives the other texture, for the other nodes.
  - A corrector that is off gives no `Layer` pass. The mix of the inputs before it stays.
  - A Layer Mixer that is off mixes in Normal. A Parallel Mixer that is off mixes as when on.
  - An input with no link gives no pass.
  - The last pass copies the output to texture 0.
- `Graded::tapped` makes the same passes for the node thumbnails ([gpu](gpu.md#the-node-thumbnails)). Each `Tap` names the texture with the output of a corrector, after its passes.
  - A corrector that a Layer Mixer reads, with a key above 0 and below 1, then always gets two textures (`Uses::twice`). One holds its output for the thumbnail.
  - A corrector that is off taps the texture of its input, with a key of 1. Thus the later thumbnails do not show its change.
- `graded_into` runs the passes. Each texture past 0 has the size of the picture. They stay between draws in the spare textures, in the slots after `KEY_SLOTS`. One limit holds all spare textures (`SPARE_TEXTURES`).
  - A node effect emits `Pass::Effect` before `Pass::Correct` and `Pass::Despill`. When the node key is not 1, `Pass::KeyBlend` blends the node result once against the node input.
- `fs_grade_mix` makes a `Parallel`, a `Layer`, a `KeyBlend`, a `Spread`, a `Take` or a `Clear` pass in a scratch texture. A copy then takes it back.
  - `Layer` uses `mixed`, the composite of the timeline, on the colors without their alpha. Thus a Layer Mixer and a track give the same mix.
  - The alpha of the first input stays. The correctors do not change the alpha, so all inputs have the same alpha.
- `grade.set` and `grade.get` refuse a title or a generator. The Color page takes its clip with `topmost_by` and `takes_effects`, so it skips them.
- `grade.printer` moves the Offset by printer points (`ops::grade::printed`). One point is Step Size times Density Increment of each channel (`ColorPrefs`).
- `grade.auto_color` runs the neural or legacy Auto Color of [spec §8.25](../spec/color-correction.md#825-auto-color-pp-117-771-31283129):
  - `editor::auto_color_looks` makes the `RenderPlan` of one frame and pairs it with the legacy flag (`false` with `tool`, else `ColorPrefs::use_legacy_auto_color`).
  - That frame has no transitions and no timeline grade. The clip and its track are on, as in `render::flatten_clip`.
  - In neural mode, the corrector is at its usual values in that frame. In legacy mode, only its Lift and Gain reset.
  - `Env::auto_balance` renders that frame in float (`still::floats_sized`). `BALANCES` keeps recent results keyed by mode and plan.
  - Neural mode runs `auto_color::balance` in `vidcut-av` to give six `exposure` and three `white` values (`AutoResult::Neural`). With `gpu.acceleration` on, it runs in `compute::ops` and a GPU failure returns an error that names `gpu.acceleration`. With it off, the CPU runs the model.
  - Legacy mode runs `auto_color::balance` in `vidcut-core` to give Lift and Gain (`AutoResult::Legacy`).
  - `ops::grade::auto_color` writes the `AutoColor` tool in neural mode, or Lift and Gain in legacy mode.
- `grade.qualifier.pick` is the picker of the RGB, LUM and 3D modes ([spec §8.28](../spec/color-windows.md#828-qualifier-pp-32383256-3263-3436)):
  - `editor::qualifier_pick_looks` makes the `RenderPlan` of one frame, as for Auto Color in neural mode (`node_input_plan`). The corrector is at its usual values, and the plan stops at the node. A locked node gets an error before the render.
  - `Env::picked_colors` renders that frame once in float and samples pixels along `place` or `places`. `PICKS` keeps recent results keyed by plan and points.
  - `Qualifier::picked_many` applies `QualifierPickOp` (`Pick`, `Add`, `Subtract`, `AddSoft` or `SubtractSoft`) to ranges or 3D strokes. `ops::grade::qualifier_pick` writes them as `grade.set` does.
- The Auto Color tool (`Corrector::auto_color`) holds `exposure` and `white` numbers (`grade_auto`).
  - `ToolGrading` passes `exposure` and `white_scale` directly to `fs_grade` and `fs_grade_stats`.
  - `fs_grade` applies the tool first, before step 1. `fs_grade_stats` also applies it. Thus the tone stage filters the luma that it changes.
  - A tool that is off keeps its values and does nothing. `Corrector::changes_nothing` does not count it, and the render plan uses that test.
  - `Corrector::is_usual` counts a tool that is off. Thus a keyframe that holds only such a tool keeps it in the project file.
- `Grading::of` changes the values of a corrector into the numbers that `fs_grade` uses:
  - Temp and Tint give one 3×3 matrix. It adapts the white of 6500 K to the new white, with the Bradford cone matrix.
  - The new white is at 6500 K minus Temp, in CIE 1960 uv. `ISOTEMPERATURE` is the table of Robertson (1968). `white_xyz` reads it linearly in mired.
  - Tint moves the white along the isotemperature line. Its direction is the mean of the unit directions of the two rows, weighted as the row values.
  - The way back from the cones is `BRADFORD_BACK`, the inverse of the Bradford matrix rounded to 4 decimals. The renders fit this matrix to 6e-8, and the exact inverse to 1.6e-4 only.
  - At Temp 0 and Tint 0, the matrix is the identity. The rounded inverse would move the colors by 1.6e-4 there, and the renders show no change.
  - `wheel` keeps Gain at `WHEEL_LEAST_GAIN` or more, and the stored Lift at `WHEEL_MOST_LIFT` or less. Lift also stops where the slope reaches `WHEEL_STEEPEST` ([spec §8.20](../spec/color-correction.md#820-primaries-palette-pp-118-31413159)).
  - Saturation and Hue give one 3×3 matrix.
  - Contrast is a curve about the pivot (`ContrastCurve`). Its knots give exact Hermite segments, with no table.
  - Each Log color is a curve (`LogCurve`). Between Low Range and High Range it is a Bezier curve, solved to 1e-12.
  - Shadows, Highlights and Midtone Detail give the tone stage (`Tone`). The changes of Shadows and Highlights add into one curve of the luma.
  - `tone_tables` holds the measured change of each control at the `TONE_AMOUNTS`. Each change is a table of `TONE_SIZE` values from 0 to `TONE_TOP`.
  - Between the amounts, a cubic through the four nearest amounts gives the change.
  - Below 0, the curve is a line through 0, with the mean slope from 0 to `TONE_LOW`. Above `TONE_TOP`, it continues with its slope from `TONE_HIGH` to `TONE_TOP`.
  - Each Custom curve gives a table of `CURVE_TABLE` changes (`curve_table`). Entry i is the curve at i / `CURVE_STEPS`, minus that input, times Intensity / 100.
  - `curves::chain_with_handles` builds each Custom curve chain from its anchors and optional `curve_handles`, and `curves::on_chain` evaluates it.
  - Neutral curves with no custom handles give no table. The flag in `boost.z` then skips `grade_custom`.
  - `SoftClipGrading::of` converts active `SoftClip` channels into threshold and knee half-width values for `fs_grade`. Default channels stay inactive.
  - Each Hue and Sat curve gives a table of `HSL_TABLE` values (`hsl_table`). Entry i is the curve at i / `HSL_STEPS`.
  - `curves::hsl_chain` makes the Bezier chain of a Hue and Sat curve from its anchors. A hue curve gets the repeated anchors before and after it.
  - The table of Hue vs Hue holds the turn in radians, with the sign of the stored list. The other tables hold the gains.
  - With all six curves at their usual lists, there is no table. The flag in `boost.w` then skips `grade_hsl`.
- The tone stage needs a filtered luma. A fast guided filter makes it on a smaller copy of the luma (`grade_into`):
  - `tone_filter` gives the size of the copy and the radius of the box. The scale is the width divided by `TONE_SCALE_WIDTH`, from 1 to `TONE_MOST_SCALE`.
  - The radius is the longer side divided by `TONE_RADIUS_STEP`, rounded up, then divided by the scale. Thus the filter reaches the same part of the picture at each size.
  - `fs_grade_stats` makes the copy. Each copy pixel is one bilinear read of the luma, at the center of its block. It keeps the luma and its square.
  - Box blurs (`fs_boxes`) give their means. The border pixels repeat.
  - `fs_grade_coef` gives the coefficients of a guided filter. A box blur gives their means.
  - `fs_grade` reads the coefficients back to the full size with a bilinear read. They apply to the full-size luma.
  - The copy and the boxes use two spare textures of the copy size (`GRADE_SLOTS`).
  - Why a guided filter: it keeps edges and ramps. Thus a ramp keeps its shape, and only the detail near an edge changes.
  - Parts of the canvas with no picture count as black in the filter. The grade keeps them empty.
- The tone stage:
  - The colors are multiplied by the ratio of the curve to the filtered luma, from 1 to `TONE_GAIN`. The stage then adds the rest of the curve.
  - Where the filtered luma is 0 or less, the ratio is 1.
  - Thus a positive Shadows or Highlights keeps the ratios of the colors. A negative one keeps their differences.
  - Midtone Detail adds the luma minus the filtered luma. A parabola of the new luma weights it, so that black and the top of the range stay.
- `fs_grade` applies the parts in this order:
  1. Shadows, Highlights and Midtone Detail.
  2. Color Boost.
  3. Temp and Tint.
  4. Lift, Gamma, Gain and Offset of each color.
  5. The master values of Lift, Gamma and Gain, on the luma.
  6. Contrast, then the Custom curves: the R, G and B curves on each color, the Y curve on the luma of step 5. Lum Mix sets how much of the luma comes from the master values and the Y curve.
  7. The Log wheels.
  8. Saturation and Hue.
  9. The Hue and Sat curves (`grade_hsl`).
  10. Soft Clip (`grade_soft_clip`), using `grade_hermite` on each active RGB channel.
- The grade works on the colors without their alpha, as an effect with Use Alpha off does.
- Below 0 and above 1, the Contrast curve and the Log curves continue on straight lines.
- `grade_custom` reads the table of a curve at `CURVE_STEPS` × input, linear between the entries. Below 0 and above 1 it continues on a line, with the slope of the last `CURVE_SPAN` entries.
  - Why a table: the renders read the curve from a table with the same step. Thus the shape between the entries is the same.
- `grade_hsl` finds the hue, the saturation and the luma of its input once. Each curve reads its table at one of them, linear between the entries.
  - The gains of Hue vs Sat, Lum vs Sat and Sat vs Sat multiply into one saturation gain about the luma.
  - Hue vs Lum and Sat vs Lum give one luma gain. It adds gray, so Cb and Cr stay.
  - Hue vs Hue then turns the colors about the gray axis, and puts the luma back.
  - Why a table of `HSL_STEPS`: the renders keep a spike 0.08 wide at its full height. A coarse table cuts the top off.

The timeline grade (`Timeline::grade`, `grade.set` with `timeline`, the Timeline switch of the Color page):

- It has the math of the grade of a clip. `Working::graded` makes the same `Work::Grade` for both.
- `RenderPlan::timeline_grade` holds the grade of the open timeline. A plan of a source, of a generator or of the render cache has none.
- `Screen::draw` runs it on the whole canvas after the last layer (`Screen::set_timeline_grade`, `Blurred::composed`).
  - The canvas is then `Wide`. Thus the grade gets float colors.
  - A gap and the bars around a smaller picture get the grade. The filter of the tone stage reads them, as in the spec (§8.20).
  - A gap is a black layer of the draw (`VideoFrames::solid_frame`), in the player, the export, `frame.render` and the storyboard. Thus it takes the same route as a picture.
  - With alpha output, the gap layer is transparent. The grade keeps a pixel with no alpha empty.
  - A draw with no layer has no grade, as it has no output LUT. An example is the draw of the viewer before its first picture.
- The burned subtitles go on the canvas after the grade (`TitleOver`). Then `fs_lut` runs the output LUT.
- The viewer gets the grade from the player (`Shown`). `Player::preview_grade` shows a dragged grade before the project has it.
- An export gets it with `VideoFrames::with_timeline_grade`. `frame.render`, the storyboard and `FrameReader` get it in `Finish`.
- The render cache holds no timeline grade. Thus a change of the timeline grade renders nothing again.
- An export with a timeline grade copies no frame ([bypass re-encode](#bypass-re-encode)). A grade that draws nothing does not count (`Grade::is_active`).
- An OTIO file of vidcut keeps the grade in the vidcut metadata of the timeline (`otio::Imported`).

The keyframes of a grade (`GradeKey`, the `grade.keys` requests, the Keyframes panel of the Color page):

- `GradeNode::keys` holds the keyframes of a corrector or a Key Mixer (`GradeNode::takes_keyframes`), in the order of their frames.
  - The other mixers have none.
  - Each `GradeKey` holds every value of the node but its windows, its `GradeKeyKind`, and its `start` and `end`.
  - The values of a corrector are its `Corrector` values, its `KeyInput`, its `Qualifier` and its `KeyOutput`.
  - The values of a Key Mixer are a `KeyMix` for each input and its `KeyOutput`.
  - `GradeWindow::keys` holds the keyframes of each window (`WindowKey`), in the order of their frames. Why: each window has its own keyframe track (spec §8.23).
  - The window of a `WindowKey` has the shape of its window, and no track, moves, keys or `auto_key` (`GradeWindow::untracked`). `ops::grade::checked` refuses others.
  - The mix list of each keyframe has one `KeyMix` for each input of the node. `ops::grade::checked` refuses other lists.
  - A keyframe of a clip grade is on a source frame, as a `Keyframe` of an effect is. A keyframe of the timeline grade is on a timeline frame.
  - `ops::grade::checked` refuses keyframes on the other mixers, frames out of order, two keyframes on one frame, and a `start` or `end` past `LAST_PROFILE`.
- `GradeNode::corrector_at` gives the values on a frame:
  - Before the first keyframe, they are the values of the corrector itself.
  - After a Static keyframe, or after the last keyframe, the values of that keyframe hold.
  - After a Dynamic keyframe, `Dissolve::at` gives the weight of the next keyframe. `Corrector::blended` then mixes each value linearly.
  - Why linear: the renders of the spec equal a grade with no keyframes at the blended values (spec §8.22).
  - A curve blends at each step of its render table: `CURVE_STEPS` for the Custom curves, `HSL_STEPS` for the Hue and Sat curves. The blend has a point at each step.
  - Why: the curve of a frame between keyframes is the blend of the two curves at each input (spec §8.34). A blend point by point gives another curve.
- `GradeNode::key_output_at` gives the Key Output on a frame in the same way (`KeyOutput::blended`).
  - Invert cannot blend. It keeps the value of the keyframe before the frame.
- `GradeWindow::at` gives a window on a frame in the same way, from its own keyframes (`GradeWindow::blended`).
  - The Size blends by its scale (`circle_scale`, `linear_scale`), and `circle_size` or `linear_size` gives the Size back.
  - Why: on a circle, the radius moves in a straight line (spec §8.23).
  - On, Invert, Mask, the name, and a point list of another length keep the value of the keyframe before the frame.
- `GradeNode::key_input_at` and `GradeNode::mix_at` give the Key Input and the mix of a Key Mixer in the same way (`KeyInput::blended`, `KeyMix::blended`).
- `GradeNode::qualifier_at` gives the qualifier in the same way (`Qualifier::blended`). The switches and the buttons keep the value of the keyframe before the frame.
  - Invert, Mask and Matte keep the value of the keyframe before the frame.
- `Dissolve::of` finds the joints of the curve once: where the straight line touches the start curve and the end curve.
  - `root` scans `STEPS` points for a change of sign, and then halves the step `HALVINGS` times.
  - Where no line touches both curves, the joint is where the slopes of the two curves are equal.
  - There, a line touches the curve that is farther from w = u. It ends where it meets the other curve.
- `Grade::at` gives the grade of one frame, with no keyframes and the values of that frame. Each path that draws a frame takes it:
  - `Placing::new` gives `Working::graded` the clip grade at the source frame of the placement. `Picture::sampled` does the same.
  - The player gives the viewer the timeline grade at the playhead (`Shown`).
  - `VideoFrames::grading_from` gives an export the timeline frame of its first frame. Each drawn frame then sets the timeline grade of its own frame.
  - `frame.render` and the storyboard give `Finish` the timeline grade of their frame.
  - `Grade::at` also keeps only the maps of a Magic Mask on its frame (`Grade::is_masked`).
  - `Grade::at` also keeps only the matrix of each window track on its frame (`WindowTrack::held`, `Grade::is_tracked`).
  - `Grade::at` gives each window with its Frame mode keyframes on its frame (`GradeWindow::placed_at`). The result has no `moves`.
    - A Frame mode keyframe holds a change of each number of the window, not the values (`GradeWindow::moved`).
    - A change in Clip mode then moves the window on all keyframes. Resolve does this for Size and Pan.
    - `GradeWindow::moved` and `GradeWindow::unmoved` add and take off the change with no limit, so each undoes the other. `GradeWindow::bounded` puts each number in its range where the window is drawn or keyed.
    - A change of the points counts only on a shape with the same number of points (`WindowMove::points`).
    - The keyframes of a window and its Frame mode keyframes make one list (`listed_around`). On a tie, the keyframe of the window comes first.
    - Next to a Frame mode keyframe, the window blends linearly. Between two keyframes of the window, `GradeWindow::at` gives it.
    - Between two Frame mode keyframes, `GradeWindow::move_at` gives the change. Before the first entry of the list, the change of `GradeWindow::move_at` goes on `GradeWindow::at`.
    - Why: the measurements show one list with linear blends next to a Frame mode keyframe (spec §8.23).
- `ops::grade_keys` changes the keyframes for `grade.keys.add`, `grade.keys.set`, `grade.keys.move` and `grade.keys.remove`.
  - `at` is a timeline time. On a clip, `Clip::content_at` gives its source frame (`ops::grade::frame_of`).
  - A new keyframe takes the values of the node on its frame, and the `start` and `end` of `Settings::dynamics_profile` (`GradeNode::key_here`).
  - `ops::grade_keys::add_marks` puts a Static keyframe with `edl` on each edit of the video tracks (`edl_frames`). `ops::grade_keys::remove_marks` removes only those.
  - With `GradeNode::auto_key` on, a change first adds a Dynamic keyframe on its frame (`GradeNode::auto_keyed`). `grade.set`, `grade.printer`, `grade.clear` and `grade.auto_color` call it (`ops::grade::auto_keyed`).
  - A change of a window goes to the keyframes of that window (`GradeWindow::change_at`). With `GradeWindow::auto_key` or `GradeNode::auto_key` on, it first adds a Dynamic keyframe to the window (`GradeWindow::key_here`).
  - A new keyframe of a window takes the window on its frame with its Frame mode keyframes (`GradeWindow::placed_at`).
  - `window` limits a request to the keyframes of one window. Without it, a request acts on the node and on each window (`ops::grade_keys`).
  - The Keyframes panel shows one row for each node, with the keyframes of the node and of its windows (`GradeNode::marks`).
  - `ops::input_sizing` changes the Input Sizing keyframes for a request with `sizing`. They are on the picture of the clip, not in the grade (`InputSizing::keys`).
  - Why not in the grade: a color group makes a new grade from the clip grade (`ops::color_groups::graded`). The Input Sizing stays with the clip.
  - The Sizing track of the panel has the number `SIZING`. In All mode, `key_commands` sends a request for the nodes and one for the Sizing track, in one `apply`.
- `grade.set` and `grade.printer` change the values with `GradeNode::change_at`:
  - The keyframe on or before `at` changes (`GradeNode::changed_key`). Before the first keyframe, the corrector itself changes.
  - A Static keyframe, or the corrector itself, and the Dynamic keyframe right after it are a pair.
  - The other keyframe of the pair takes only the values that changed (`Corrector::carried`). Each channel of a wheel is one value.
- `key_gain`, `key_offset` and `key_invert` change the Key Output in the same way (`GradeNode::change_key_output_at`, `KeyOutput::carried`).
- `grade.window.set` changes a window in the same way, on the keyframes of that window (`GradeWindow::change_at`, `GradeWindow::carried`).
  - Each point of a polygon or a curve is one value, and so is each softness move of a curve.
  - An added window has no keyframes. A removed window takes its keyframes with it.
- The `key_input_` fields of `grade.set` change the Key Input in the same way (`GradeNode::change_key_input_at`, `KeyInput::carried`).
- The `qualifier_` fields change the qualifier in the same way (`GradeNode::change_qualifier_at`, `Qualifier::carried`).
  - A Width or a Soft alone moves the other value by the measured rule (`Qualifier::with_hue_width`, `Qualifier::with_hue_soft`).
  - A request with both takes them as they are. Thus `ops::grade::checked` refuses a Soft above 2 times the Width.
- The `mix_` fields change an input of a Key Mixer in the same way (`GradeNode::change_mix_at`, `KeyMix::carried`).
  - `grade.connect` and `grade.input.remove` change each mix list (`GradeNode::mix_lists_mut`).
- All of these changes use one rule (`GradeNode::keyed_change`).
- `grade.clear` with `node` or `keep_nodes` puts these values back to the usual values in the same way. The keyframes stay.
- Each of these changes, and a change of the keyframes, refuses a locked node (`ops::grade::unlocked`). Requests for all nodes skip it.
  - It also puts back `KeyOutput::default`. With `palette`, only the values of that palette go back (`GradePalette`).
  - `grade.clear` alone gives `Grade::default`, with no keyframes.
- `Picture::retimed_to`, `Picture::scale_times` and `Picture::retarget` move the keyframes of a clip grade with the keyframes of its effects.

A made frame of a speed change ([which source frame](#which-source-frame)):

- The effects of the clip work on each source picture before the frame between them is made, as in the spec (§13).
- The effects of a compound clip around it work later, at the draw (`render_cache::held`). A file of the render cache also holds none of them.
- The draw that places a source picture also blurs it (`Sampling::Colors`). It covers the whole frame, because the blur spreads past the picture (`placed_look`).
- The made frame holds colors only. The later draw thus takes its alpha from the placement at that frame (`Sampling::Placed`, `Blurred::made`):
  - It draws the colors of the made frame with no edges (`blur::opened`).
  - It draws the coverage of the picture, and blurs it by the same effects (`blur::mask_bind`).
  - The layer takes its colors from the first and its alpha from the second. It thus has no color at an alpha of 0.
- A frame from a file of the render cache holds the effects up to the last checked effect ([playback](playback.md#the-render-cache)). With a Retime Process, it holds all the effects and the grade.
  - `VideoFrames` gives it a placement with only these effects (`Sampling::Placed`, `render_cache::held`). The coverage takes only these effects.
  - The draw takes the later effects from the placement of the frame. It joins the colors and the coverage into one picture, then blurs it by these effects (`Blurred::made`).

The colors mode (`VideoFrames::colors_only`):

- A job of the clip level of the render cache draws in this mode ([playback](playback.md#the-render-cache)).
- A placed layer gives the colors of each frame over the whole frame (`Look`).
  - With a Retime Process, a frame between two source frames is a made frame.
  - A frame on a source frame, or with no frame before it, takes the colors of that frame (`VideoFrames::colors_frame`).
  - Why the whole frame: a file has one size, and the bounds of a picture change with its keyframes.
  - A layer that plays backward gets the colors of each of its frames when its source frame decodes (`VideoFrames::reversed_frame`). Why: the placement can change from frame to frame.
  - The memory budget of backward play then counts pictures at the size of the frame (`VideoFrames::reversed_frames`).
- The draw then places no layer. Thus the file holds colors only, and the cache needs no alpha.
- A layer of such a file has `made` (`render::Shape`). The draw places its frames with `Sampling::Placed`, over the whole frame, as it places a made frame.

The passes:

- A large sigma needs many taps. A pass of at most 128 pixels of sigma keeps each draw short.
- The first pass takes each pixel. A later pass takes each nth pixel.
- The passes before it already blur the picture by more than n pixels. Thus the gaps do not show.
- Above a sigma of 128 pixels, Black and Replicate borders thus differ a little from one pass.

## The Gallery

The stills of the Color page ([spec §8.31](../spec/color-grades.md#831-gallery-and-apply-grade-pp-3050-33323348-33613366-3400-3405)):

- `Project::stills` holds each `Still` in the project file. A still holds copies of the grades, not links to them. Thus a later change of the clip does not change the still.
- `Project::albums` holds each project `Album`, in creation order. `PowerGrades` holds shared PowerGrade albums (`p<N>`) and stills (`pg<N>`) in `Env::powergrades_dir`.
  - `NextIds::album` gives the next still album ID, and `PowerGrades::next_album` gives the next PowerGrade album ID. Stale IDs give an error.
  - `validate` refuses a project with no album, an album with no name, and a still whose album is not in the project.
  - `Entry::powergrades` records `PowerGradesDelta` changes so undo, redo and history restore revert PowerGrade edits and cross-album moves without overwriting concurrent library edits.
  - `sorted_albums` orders both album lists by `AlbumSort` (`DateCreated` or `Name`) and `SortOrder` (`Ascending` or `Descending`).
- `Still::track` and `Still::shot` keep the place of the clip at the grab. `ops::gallery::number` gives the still ID from them at each read.
  - Why: a grab, a delete or a move of a still can change the third number of other stills.
- `Project::memories` holds each `Memory`, in the order of its slot. A memory holds what a still holds, with a `slot` in place of an album and a label.
  - `validate` refuses two memories in one slot, and a slot that is not a letter from A to Z.
- `ops::gallery` holds the edits: `grab`, `remove`, `apply`, `append`, `label` and `get`.
  - `grab` takes a `Holder`: an album, or the slot of a memory. Thus Save Memory draws its picture as a grab does.
  - `copy_to_memory`, `copy_from_memory`, `clear_memory`, `load_memory` and `apply_memory` change the memories. Copies share picture files across albums and copy OpenEXR files when crossing into PowerGrades.
  - `load_memory` stores one node stack layer with `ops::grade::store`. `apply_memory` and `apply` share `given`.
  - `load_memory` refuses a grade with keyframes. Why: Load Memory of keyframes is not measured.
  - `add_album`, `rename_album`, `remove_album` and `move_stills` change the albums. `remove_album` takes out the stills of the album with it.
  - `album_of` gives the album of a grab: the album of the request, else the first album.
  - `ops::gallery::color_clip` gives the topmost clip at a frame that takes a grade. The Color page uses it for the clip at the playhead too.
  - `apply` puts a copy of the clip grade into each target with `put_whole`. It gives the copy the node stack layers of the project first (`Grade::counted`).
  - `Still::source` (`StillSource`) holds the first, the grabbed and the last frame of the clip, and the source timecode of its frame 0. Why: the clip can change or go after the grab.
  - `apply` places the keyframes of a copy of the clip grade for each target (`placed`). `shift` gives the frames that they move. `held` gives a node the values of its last keyframe at or before a frame.
  - The source timecode is in seconds in the still. `shift` compares it in frames of the open timeline. Why: a distance stays the same count of frames at another frame rate.
  - `ops::grade::apply` keeps the first nodes of each clip with `preserved`, one node stack layer at a time (`kept_nodes`). A kept node takes the inputs and the place of the node that it replaces.
  - A number that the clip does not have gets an empty corrector. It keeps the label of the node of the still.
  - `apply` refuses a timeline grade with keyframes. Why: the measurements cover the clip grade only.
  - `append` adds the nodes of one layer of the still to each target with `ops::grade::append_graph`. A link from the picture that comes in moves to the output of the target.
    - The keyframes of a clip grade stay as they are. Thus they keep the frames of the still in each mode of Apply Grades Using.
    - `append` refuses a timeline grade with keyframes. Why: only the keyframes of a clip grade are measured.
- The picture of a still:
  - `editor::still_looks` gives the plan of the frame: `render::flatten` of one frame, with no sound.
  - `Env::still` draws it, and `AvEnv` writes it with `export::still`. This path draws as the export of a frame does, with the timeline grade and the output LUT.
  - `still::write_exr` writes the 32-bit float planes into an OpenEXR file with lossless PIZ compression.
  - Why OpenEXR: the file keeps each value of the float picture, also outside 0..1.
  - The name of the file is a digest of the plan. Thus the measure step and the edit agree on the file, and the same frame and grades give the same file.
  - The file goes into the folder of `PlaybackFiles::stills_in`, beside the proxies. `Env::stills_dir` gives that folder.
  - An undo or a delete keeps the file. Why: a redo then needs no new picture.
- `gallery.grab` draws before the edit, as `grade.auto_color` does.
  - In the GUI, `Live::measuring` draws the picture on `vidcut-measure`. The edit then runs with a heard-only `AvEnv`, which only finds the file.
  - A change of the frame or of the grades in that time gives a new plan. The edit then finds no file and gives a conflict.
  - Without a GUI, `work_first` draws on `vidcut-stills`, outside the lock of the project file.
- The GUI:
  - `Workspace::gallery_panel` draws the panel. `Gallery` keeps the textures of the pictures in an `Lru` of `STILLS_KEPT` entries.
  - `still::exr_rgba` reads a picture at the height of the tile, on `vidcut-still`. It averages the pixels into the smaller size, then clamps them to 8 bits.
  - The live `Selection` holds the selected stills in `stills`. `selection.set` changes it, and a still that leaves the project leaves it.
  - A `gallery.apply` with no `clips` in the Clip mode gets the clips selected in the Thumbnail timeline and the clip at the playhead (`Live::edit_at`).
  - `Gallery` holds the open album, sort mode, Preview Memory snapshot (`PreviewSnapshot`), wipe state (`WipeParams`), split screen state (`SplitScreenMode`) and visibility switches.
  - `gui.gallery`, `gui.wipe` and `gui.split_screen` change these settings (`Workspace::set_gallery`, `Workspace::set_wipe`, `Workspace::set_split_screen`), and `gui.state` reports them.
  - `Workspace::memory_bank` draws the memories. Dropping `Dragged` on a memory sends `gallery.memory.copy`. Dragging `DraggedMemory` onto the grid or an album sends `gallery.memory.to_still`.
  - `Workspace::save_memory`, `Workspace::load_memory` and `Workspace::toggle_preview_memory` drive Color > Memories and its shortcuts.
  - `Screen::set_wipe` composites the float32 frame with a byte-budgeted `WipeStill` (`WIPE_STILLS_BYTES`, `still::exr_floats`, `fs_wipe`) decoded off-thread before scopes and the display LUT.
  - `Workspace::split_screen_view` caches `SplitScreenMode` plans in `Lru` (`SPLIT_CELLS_KEPT`) and renders cells using `Cells::show_plan`, `Screens::draw_shown` and cached still textures.
  - A `gallery.memory.load` or `gallery.memory.apply` with no `clips` gets the targets of `gallery.apply` (`Live::color_targets`).
  - Change Label edits the label in place, in `label_field`.
  - `Workspace::shown_album` gives the open album. An album that left the project gives the first album.
  - A `gallery.grab` with no `album` gets the open album (`Live::edit_at`). Thus a script grab and a GUI grab go into the same album.
  - `Workspace::album_list` draws the Albums list. A drag of a still carries `Dragged`, and a drop on an album sends `gallery.move`.
  - `Workspace::remove_album_window` asks before `gallery.album.remove`.
  - `ops::gallery::export_stills` and `ops::gallery::import_stills` export and import stills with `StillFormat` images and `StillSidecar` `.drx` files.
  - `still::export_still_image` encodes float32 OpenEXR stills to DPX, Cineon, TIFF, JPEG, PNG, PPM, BMP, XPM or OpenEXR, optionally baking a `Cube` display LUT.
  - `still::import_still_image` decodes imported images (or creates a placeholder for `.drx`-only imports), optionally applies a `Cube` output LUT, and writes content-hashed OpenEXR files.
  - `Workspace::export_stills_window` drives the Export Stills dialog. `ungraded_original` and `version_split_projects` build the Versions and Versions and Original split-screen cells.
  - `number_outline` and `draw_clip_number` draw single or double rainbow outlines around graded clip numbers on the Thumbnail timeline.

## Color groups

Clips that share a Pre-Clip and a Post-Clip grade ([spec §8.33](../spec/color-grades.md#833-color-groups-pp-33763382-3400)):

- `Project::color_groups` holds each `ColorGroup`, in the order in which they were made. `Clip::color_group` names the group of a clip.
  - `ColorGroup::pre` and `ColorGroup::post` hold the two grades. Each has one layer.
  - `ColorGroup::versions` holds the versions of the group (`GroupVersions`). The version in use keeps its grades in `pre` and `post`.
    - Its `GroupVersion` holds no grade. The grade requests and the render then read only `pre` and `post`.
    - `ColorGroup::grades` and `grades_mut` give each grade of a group, also the grades of its versions. The shared nodes and `validate` walk them.
  - `NextIds::color_group` gives the next ID. Thus an ID is not used again.
  - `validate` refuses a group with no name, and a group grade with layers, keyframes or a Magic Mask.
  - `validate` also refuses a clip whose group is not in the project, and a copy in a group grade that differs from its shared node.
  - `ops::grade::store` refuses a group grade with keyframes. It first gives each copy the settings of its shared node (`ops::shared::current`).
- `ops::color_groups` holds the edits: `add`, `assign`, `unassign`, `rename`, `remove`, `collapse` and `get`.
  - `proposed_name` gives the name of a new group: the name of the last group made, with its number one higher. A name with no number gets " 1".
  - `remove` takes the group out of each clip, also in the other timelines and in the compound clips.
  - `collapse` joins the Pre-Clip grade, layer 1 of the clip and the Post-Clip grade with `ops::grade::appended`. The other layers stay.
- `ops::group_versions` holds the version edits: `add`, `load`, `rename`, `remove` and `step`.
  - `listed` gives the list, with Version 1 for a group with no `versions`. `put` leaves out a list of only Version 1.
  - A change of version moves `pre` and `post` into the version that the group leaves. They then get the grades of the new version.
  - `fresh_name` gives "Version" and the lowest free number. `problem` gives the faults that `validate` refuses.
  - `Workspace::grade_version_key` sends these requests in a group mode of the Node Editor (`shown_level`).
- `GradeOf::Group` names a group grade by a clip of the group and a `GroupGrade`. The grade requests take `group` for it.
  - `grade.keys.add`, `grade.keys.set`, `grade.keys.move` and `grade.keys.remove` take no `group`, because a group grade has no keyframes.
  - Thus `ops::grade::stored` and `store` give and take a group grade as they do a clip grade.
  - `ops::grade::key_frame` gives no frame for a group grade. Thus an edit there adds no keyframe, also with Auto-Keyframe.
  - `grades_of` gives each group once, also when the request names several clips of it.
  - `ops::gallery::apply` and `append` in a group mode give each corrector its values at the grabbed frame (`frozen`). They then remove its keyframes.
  - `apply` keeps the first nodes with `preserved`, as in the Clip mode.
- The render:
  - `around` joins grades into one `Grade`, in order. The first grade is its base, and the others are its layers. `Grade::stacked` then runs them in order.
  - `render::grouped` changes each clip of a group that has a grade, before the plan (`graded`):
    - `Picture::pre_clip_grade` gets the Pre-Clip grade.
    - `Picture::grade` gets the clip grade and the Post-Clip grade, joined.
  - `Placing` runs `pre_clip_grade` before the effects of the clip, and `grade` after them ([spec §13](../spec/order-of-operations.md#13-order-of-operations-pp-287296-3407)).
  - Why a field of `Picture`: each path that places a picture carries it, with no case for groups. These are the plan, the transitions, the compound clips and the preview of the player.
  - The render cache keys each piece by its picture. Thus a change of a group grade makes the pieces of its clips again.
  - `validate` and `ops::picture::checked` refuse `pre_clip_grade` on a clip.
  - The pictures of the nodes join the two grades (`clip_shot`). Thus a node has the number that the Node Editor gives it.
  - The plans of Auto Color and of the Magic Mask stop the grades at the node that they measure (`solo_plan`). For a node of the Pre-Clip grade, the plan has no effects.
- OTIO keeps `ProjectMeta::color_groups` and the group of each clip in the metadata of vidcut.
- The GUI:
  - `GradeLevel::PreClip` and `GradeLevel::PostClip` are the two modes of a group. `Workspace::shown_level` gives the Clip mode on a clip in no group.
  - `Workspace::graded_wanted` and `Workspace::with_group` set the two grades of the picture for the live preview, as `render::grouped` does. Thus a dragged value of a group grade shows at once.
  - `ColorGroups` holds the current group, the Group Name dialog and the Delete prompt (`color_group_windows`).
  - `Workspace::keep_color_group` makes the group of a new clip at the playhead current. `gui.page` with `group` sets it, as Load does.
  - `group_items` draws the group items in the menu of the thumbnail at the playhead. `Workspace::group_act` sends their requests.
  - Collapse Group Grades and Remove from Group send each target clip that is in a group.

## Grade versions

The versions of the grade of a clip ([spec §8.36](../spec/color-grades.md#836-grade-versions-pp-157158-3054-31103111-33513360)):

- `Clip::versions` holds `GradeVersions`: the local versions (`GradeVersion`), the number of the version in use, and `remote`.
  - The grade of the version in use is `Picture::grade`. A local version in use holds no grade.
  - The render, the stills, the copies and each grade request read and write `Picture::grade`. A version adds no case to them.
  - `Clip::grades` and `Clip::grades_mut` give the grade of the clip and the grades of its other local versions.
  - A speed change, a new frame rate and a source move map the keyframes of the stored versions as those of `Picture::grade` (`Clip::kept_grades_mut`).
  - A speed change, a paste at another rate and a source move leave the grade of a clip on a remote version as it is. `Clip::shares_grade` and `Picture::keeping_grade` do this.
  - New subclip limits and an OTIO import at another frame rate map the keyframes of the remote versions too.
- `Media::remote_versions` holds the remote versions of a media item, each with its grade. The clips that use one share it.
  - `ops::grade_versions::linked` runs after each request, after the shared nodes and the masks. It compares each clip that uses a remote version with the clip before the request.
  - A clip whose grade changed and whose version did not change gives its grade to the remote version. Then each clip that uses a remote version gets its grade.
  - A new clip and a clip that changed its version get the grade of the remote version.
  - `ops::grade::count_layers` and `ops::shared::each_node` walk the remote versions too. A stored version then keeps its layers and its shared nodes current.
- `ops::grade_versions` holds the edits.
  - `switched` puts the grade of the clip into the version that it leaves (`stash`). It then puts the grade of the new version into `Picture::grade` (`enter`, `ops::grade::put_whole`).
  - `fresh_name` gives the name of a new version.
  - A delete or a move of versions first gives each version with no name its shown name (`fix_names`). The numbers of the remote versions that clips use then change with the list (`renumbered`).
  - `for_new_clip` gives a new clip remote version 1 while the project setting `remote_versions` is on. `make_clip` calls it, and the import does not.
  - The import keeps the versions of each clip (`ops::grade_versions::imported`). A remote version with another grade in the project becomes a new local version.
  - `stores_filled` gives a first remote version to each media item that a remote clip uses and that has none. `linked` runs it, and a batch runs it before each command.
  - `validate` refuses a wrong `current` and a grade in the local version in use (`ops::grade_versions::problem`). It also refuses a remote clip with a grade that is not its remote grade.
- `GradeVersion::render_disabled` and `GradeVersion::flat_pass` are the render flags of a version. `ops::grade_versions::flag` sets them.
- An export takes the grades of each flat clip off in its copy of the project, as `VideoSettings::flat_pass` says (`ops::grade_versions::flat_passed`).
  - A flat clip loses its clip grade and its group. With `FlatPass::Always`, the timelines lose their grades too.
  - `ops::grade_versions::is_flat` tells if a clip is flat. `ops::grade_versions::in_use` gives the version in use, local or remote, with its flags.
  - `prepare` takes `RenderPlan::timeline_grade` off the plan of a flat clip of `per_clip`.
- `ExportParams::commercial` makes an `Output` for each version of a clip (`ops::grade_versions::passes`).
  - Each version renders from a copy of the project in which the clip uses that version (`ops::grade_versions::rendered_with`).
  - The project of the editor does not change, and each clip keeps its version in use.
  - `ClipName` holds the folder of the clip and the Alt folder. `clip_path` puts them in the path.
- OTIO keeps `Clip::versions`, and the remote versions of the media of the clip, in the metadata of vidcut. The import unlinks the shared nodes in each version (`Grade::unshared`).
- The GUI:
  - `version_items` draws the version items in the menu of each thumbnail. `Workspace::version_act` sends their requests.
  - `Versions` holds the New Version and the Version Name dialogs (`version_name_window`).
  - `Workspace::grade_version_menu` is Color > Grade Version. `strip_targets` gives the selected thumbnails and the clip at the playhead.
  - While two clips or more use the remote version of the clip at the playhead, their thumbnails show a link badge (`theme::REMOTE_LINK`).

## Compositions

The composition of a picture ([spec §8.19](../spec/compositions.md#819-compositions-pp-1332-1385-1403-1420-21082111-2472-2480-2483-24902492-2500), [model](model.md#compositions)):

- `Placing::new` samples each node at the frame of the composition that the picture shows (`Placed.clock`, `Composition::start`). Then `place::composed` makes the composition into a `place::Program` (`Placing.composed`).
  - A program is a list of `place::Stage` values. Each stage runs one `place::Op` on numbered registers: it reads the registers of its inputs and writes one register.
  - Register 0 holds the clip's own picture at the start. The program ends with its result in the register `Program::out`.
  - `Composition::picture_order` gives the nodes that feed the MediaOut node, each before the nodes that take its picture. It also counts the nodes that take each picture.
  - A node that passes its picture on gives the register of its input. These are a Tracker with Operation None, a tool with `pass_through` and a tool with no work. A tool works in place on the register of its input when no later node reads that register. Else it writes a free register.
  - A Merge reads two registers and writes a free register. A register goes back to the free list after its last read (`Registers::freed`).
  - A node that makes its own picture, as the MediaIn node and a Text+, takes its masks and its Blend through `place::masked`. That gives an `Op::Clear` and an `Op::Merge`. The Merge puts the picture over the clear register, with the masks and the Blend.
  - A tool with `multiply_by_mask` and a mask works with no mask and a Blend of 1. Its picture then goes through `place::masked`, with the masks and the Blend of the tool.
  - Why: with Multiply by Mask, the tool of the spec works on the full picture, and only the multiply takes the masks and the Blend.
  - A Tracker with Operation None gives its input, with or without `multiply_by_mask` (`Tool::operates`). Why: with Operation None, the masks of the spec do not change its output.
  - `place::masked` frees the register of the picture only when no later node reads it (`Registers::idle`). Thus a tool that passes its input on keeps the register of its input for the other nodes.
  - A node gives no picture when its picture input has none (`Tool::gives_from`). When the MediaOut node gets no picture, or the joins make a loop, the program is one `Op::Clear`. The clip then shows nothing, and `RenderPlan::broken_composition` stops an export (`Composition::shows`).
  - It works in the pixels of the picture, upright. A size in the composition follows these pixels, not the frame.
- `Working::of_blur` gives the work of a Blur tool:
  - Fast Gaussian and Gaussian give a `place::Blurring` for `fs_blur`. A channel that is off has a sigma of 0.
  - Box, Bartlett and Multi-box give a `place::Boxing`: the width of one box across and down, and the number of boxes.
  - Clipping Mode None gives the black border. Frame and Domain give the replicate border.
- An effect tool gives the work of its clip effect, through `Working::of`. Its sizes follow the picture, as on a frame of the same size (`place::OnFrame`).
  - With `blur_alpha` off, a Gaussian Blur has no sigma on the alpha.
- A Merge with a foreground gives an `Op::Merge`, which holds a `place::Merging`. Without a foreground, it gives the register of its background.
- A Tracker with Match Move gives an `Op::Merge`. Its background is the background of the Tracker. Its masks and its Blend are those of the Tracker.
  - `place::match_fit` finds the pivots, the turn and the steady size. It reads the place of each pattern on the frame of the file and at its reference (`place::referred`).
  - On the frame of the file, each place has the offsets of its pattern. At the reference, it has none. The outputs and the picture of Match Move use the same places.
  - `place::matched` makes the map of the move and its inverse from them.
  - It weighs each pattern by its fade (`place::eased`). `place::smoothed` gives the reference place of Start & End: a Catmull-Rom curve through the path.
  - FG Over BG reads the foreground through the inverse map, with the mode, the operator and the slider of the Tracker (`Tracker::merging`).
  - BG Only reads the background through the map, and FG Only reads the foreground through the inverse map. Their `Merging.replaces` is on: the result is the moved picture, not a sum.
  - Why: the masks of the spec limit where the moved picture replaces the background. In BG Only and FG Only, a clear part of the moved picture stays clear there.
  - BG Over FG puts the background, through the map, over the foreground. The masks and the Blend mix the result with the foreground, as in a Merge.
  - FG Only with masks or a Blend also gives two stages. The second puts the moved foreground into the foreground as it comes in.
  - With nothing on the Foreground input, FG Only, FG Over BG and BG Over FG give the register of the background.
  - A path gives the reference frame on frames of the file. `Composition::start` makes a Custom Time of the composition into a frame of the file.
- A Merge with a foreground and a moving Tracker first give a `place::Chained`. It holds the background register, the foreground, the `Merging` and the registers that it reads.
  - `place::materialize` draws a `Chained` into a free register (`place::expand`).
  - A node keeps its `Chained` when each node that takes its picture moves it (`place::held_back`).
  - With Flatten Transform on, `place::expand` draws the inner `Chained` onto the needed pixel box (`place::Bounds`, `Program::register_sizes`). Then the outer node reads that picture shifted into its texture.
  - Those inputs are the foreground of a Merge, the foreground of FG Over BG and FG Only, and the background of BG Over FG (`place::chain_input`).
  - The registers of a kept `Chained` stay held for each node that takes it.
  - At such an input, the node holds the `Chained` as its foreground (`place::Fore`). At another input, it draws it first (`place::plain`).
  - `place::expand` draws a kept foreground on the pixels of the node that takes it. The two maps join into one (`place::after`). Thus the foreground is read once.
  - Edges other than Canvas on the node that takes it give a `place::Fold` in `Merging.fold`. It holds the list of `place::FoldStep` transforms and edges, the canvas frame size, and the map after them.
    - The shader applies each `merge_fold` step in order before the final map. Then the read applies the edges of the kept node.
    - A chain keeps up to `place::MAX_FOLDS` steps. Beyond that limit, the kept node draws its own picture first.
    - Why: each Merge applies its edges to the place in its own input ([spec](../spec/compositions.md#the-merge)).
  - The background of the kept node goes through the map of the node that takes it, with the filter and the edges of that node.
  - The masks of the kept node read through the same map (`Merging.mask_map`).
  - The kept node draws its sum on those pixels. The node that takes it reads that picture with no move.
  - `Merging::read_through` gives the filter and the turn of the joined map. It applies the rule of `Merging::of` to the angle of the map. The read of a Tracker has one step.
  - A node with a picture on its effect mask, or with Multiply by Mask and a mask, draws its own picture.
  - Why: the spec reads the foreground once through the joined transforms ([spec](../spec/compositions.md#the-merge)).
- A Tracker with Corner Positioning or Perspective Positioning gives an `Op::Merge` as Match Move does. It gives no `place::Chained`. Its map is a `place::Lookup`.
  - `place::cornered` reads the place of each corner pattern on the frame of the file.
  - With Perspective, `place::squared` gives the projective map from the unit square to the four places. The lookup is a `Lookup::Plane`, a 3 × 3 matrix.
  - With Bi-Linear, the lookup is a `Lookup::Bilinear`: the four places and an affine map. Perspective Positioning reads at the bilinear point. Corner Positioning solves for it in the shader.
  - It reads the foreground with the Linear filter and the Canvas edges, whatever the Tracker holds. `Merging.widens` is off: the kernel does not get wider where the foreground gets smaller.
  - BG Only gives the register of the background. BG Over FG reads the background with no move.
- A Text+ gives one `Op::Text` for each shading element that is on, back to front. The `Inking` of the op holds the text and its elements.
  - `ShadingElement::uses_tool_image` selects elements that read a connected node input texture. `ShadingElement::uses_clip_image` marks clip fills, which `render::tag_text_clip_colors` tags with `TimelineSpace`.
  - `burn::inked` resolves Clip fills with `VideoReader::open_as` (`gpus::decoding`), cached readers and `ByBytes` float RGBA frames in `TimelineSpace`, and Brush fills with an `Lru`.
  - With `SortBy::Distance`, or with per-character order overrides (`TextPlus::has_char_order_override`), one `Op::Text` holds all the elements.
  - `TextPlus::drawn_with_overrides` gives the order and includes elements enabled on any character. With `SortBy::ZPosition`, a stable sort by Offset Z follows the sort by Priority.
  - An `Op::Merge` puts each element over the elements behind it.
  - With no element on, an `Op::Clear` gives a clear register.
  - The masks and the Blend of the Text+ then go through `place::masked`.
  - `Merge::lookup` gives the affine map from a pixel of the output to a pixel of the foreground. It holds the flip, Size, Angle, Center and Invert Transform. `Lookup::affine` makes it a `Lookup::Plane`.
  - The mode, the operator, the edges and the sliders go to the shader as they are.
- A Background gives an `Op::Make` into a free register. Its `place::Making` holds a `place::Painting`: the fill, the four colors, the gradient line in pixels and the stops. It also holds the interpolation space, the offset, the repeat and the samples.
  - `place::masked` adds the masks and the Blend, as for a Text+.
- A Fast Noise gives an `Op::Make` with a `place::Noising`. It holds the center in pixels, the noise cells for each pixel and the turn. It also holds the depth of Seethe at the frame, the levels and the colors.
  - For its gradient, it holds the interpolation space, the offset, the repeat and the samples.
  - A mask on a map input first gives a white `Painting` through `place::masked`, in its own register. The `from` of the `Op::Make` holds these registers.
  - `place::masked` then adds the masks and the Blend.
- A Plasma gives an `Op::Make` with a `place::Rippling`. Each `place::Ring` holds the middle of a circle in pixels, its shape and its size.
  - The size is 1 ÷ (the width × Scale × Circle Scale). Thus the distance in pixels times the size gives u ([spec](../spec/compositions-tools.md#the-plasma-tool)).
  - The phases hold Phase plus the phase of each channel. `fs_plasma` joins the values of the rings by the operation.
  - `place::masked` then adds the masks and the Blend.
- A Mandelbrot gives an `Op::Make` with a `place::Escaping`. It holds the middle of the frame in pixels, the place in the plane and the size of one pixel in the plane.
  - It also holds the turn, the escape limit, the iterations, the gradient method and the color values.
  - `Escaping::ACROSS` and `Escaping::ZOOM_STEP` give the size of one pixel from the width and the Zoom.
  - `fs_mandelbrot_level` steps the point of each pixel until it leaves the set. It writes the level of the point and a flag into the spare texture.
  - `escape_band` finds the band of the Iterations method by a test of logarithms. Thus 32-bit floats give the same floor as exact numbers.
  - `cs_escape_span` finds the lowest and the highest level with atomics. Order-preserving bits of the floats go into a storage buffer.
  - `fs_mandelbrot` scales the levels of Continuous Potential to 0..1 and gives the colors ([spec](../spec/compositions-tools.md#the-mandelbrot-tool)).
  - `place::masked` then adds the masks and the Blend.
- A Day Sky gives an `Op::Make` with a `place::Skying`. `Skying::of` finds the place of the sun from the latitude, the longitude, the date and the time.
  - It also holds the values of the sky model for the luminance and the two chromaticities, and the exposure of the tone mapping.
  - `Skying::HAZE_LEAST` and `Skying::HAZE_SPAN` give the turbidity of the model from the Turbidity.
  - `fs_day_sky` gives each pixel a direction of view and writes the light of the sky ([spec](../spec/compositions-tools.md#the-day-sky-tool)).
  - With tone mapping, the light goes to the spare texture first. `cs_sky_light` adds the logarithms of the light in each block of 16 × 16 pixels.
  - `cs_sky_light_sum` adds the sums of the blocks. `fs_sky_tone` then divides by the count of pixels and applies the tone map.
  - `place::masked` then adds the masks and the Blend.
- `Working.masks` holds the masks of a tool, a `place::Masks`. Its shapes come from `Composition::masks_on`. A mask with `pass_through` is left out. `Merging.masks` holds the masks of a Merge in the same way.
  - A picture on the effect mask of a tool gives `Masks.picture`, a `place::Picturing`: the register of that picture, its Channel, its range and its Clip.
  - `Composition::mask_picture` names that node, and `Composition::picture_order` runs it first and counts it as a read. A node that gives no picture there gives a clear register.
  - `place::Shaping` holds one mask in the pixels of the picture: a `place::Figure` for each place of the mask, its border, Solid, Level and Invert.
  - Its `place::Softening` is the blur of its soft edge.
  - A `place::Figure` holds a `place::Outline` and its middle.
  - `Shaping::tilted` turns, tilts and sizes the points of a polygon on the CPU. The shader thus gets the points in pixels.
- `Placing::over` samples the composition at the frame (`Composition::sampled`). A connected Center then holds its output (`place::point_output`), and a connected number holds its own (`place::number_output`).
  - Why: the outputs use `place::match_fit`, so they move as Match Move does. They use all three of its parts, with any Operation.
  - `Composition::followed` lists the paths that the connected values read. `Composition::hold` keeps them in the key of the render cache.
  - An `offset_position` keeps the box of its frame. An output that reads a reference place keeps the whole paths.
- A `place::MaskBase` is the size and the turn that a mask takes as its picture (`MaskBase::all`):
  - Without `connect`, or with `connect` and no `size`, it is the whole picture (`MaskBase::whole`). So is a mask that follows another output than `offset_position`.
  - With `size`, it is the box of the pattern at the frame (`MaskBase::of`). `place::composed` takes the frame of the file and gives `MaskBase::all` the boxes of the patterns on it (`place::Areas`).
  - With no path at the frame, the mask has no figure. It then covers nothing, and with Invert it covers all.
  - `Shaping::figure` puts the shape of the mask about its center, in the sizes of its base. The turn of the box adds to the turn of the mask.
  - The border and the soft edge stay parts of the width of the picture. Why: a soft edge then looks the same on each box.

The draw:

- `Slot::prepare_with` runs the composition on the converted picture, before its smaller copies:
  - `fs_composed_in` makes the upright picture with premultiplied colors and its alpha, in the picture of a `blur::Composer`. That picture is register 0.
  - `blur::run` runs the stages. The other registers are textures of the same size, which the `blur::Composer` keeps for the next frame. `blur::effects_into` runs the work of a stage, as it runs the effects of a layer.
  - `fs_merge` draws an `Op::Merge`. `merge_fore` reads the foreground through the map, with the filter of the merge and the edges. `merge_mode` gives the sum of the mode and the operator.
    - Linear on a foreground that does not get smaller reads the four nearest pixels. Nearest Neighbor reads one pixel.
    - On a pixel edge, Nearest Neighbor takes the pixel above and the pixel to the right.
    - With `Merging.turn`, `merge_fore` reads in two steps. The turn maps the pixel to a point of the picture with no turn.
    - `merge_read` reads the 4 pixel centers around that point, each with the filter. Then `merge_fore` weighs them as Linear does.
    - These reads use the map of the first step (`Merging::step_map`), which comes from 64-bit numbers.
    - Why: a point of the first step can then be exactly on a pixel edge, as in the spec.
    - `Merging::of` gives the turn of a turned Merge (`Merge::unturned`). The turn is about the middle of the frame. At Size 1, Nearest Neighbor, Linear and Box have no turn step, as measured (`read_once`). Box then reads with Linear.
    - With Invert Transform, `Merging::of` splits the inverse map with `Merging::read_through`. Thus the inverse read has the same two steps.
    - `merge_filtered` reads each other case. It weighs each pixel in the reach of the kernel, across and down, and divides by the sum of the weights.
    - Where the foreground gets smaller, the kernel gets wider: the length of each row of the map widens it on that axis.
    - `merge_mask` reads the mask of the stage. With `Merging.mask_map`, it reads the mask through that map, as Linear does, and it is 0 outside the picture.
    - Bessel reads one more pixel to the right and to the top, and its window goes on past its reach (`merge_weight`).
    - `merge_map` gives the pixel of the foreground for each kind of `place::Lookup`. `merge_unit` solves the bilinear map of Corner Positioning.
    - `merge_wide` gives the length of each row of the map, from its matrix. With `Merging.widens` off, it gives 1.
    - With the Canvas edges, it reads each pixel of the foreground in the reach of the kernel, as the spec does. It keeps the weights across in parts of `MERGE_CHUNK`.
    - The pixels outside the foreground are 0, and the sum of the weights still counts them. A reach with no pixel of the foreground gives 0 at once.
    - Thus the work for one pixel of the output is at most the size of the foreground.
    - With the other edges, each pixel of the output reads the whole reach. A full read in one pass at a small Size can stop the GPU.
    - Thus a read along the axes of a separable kernel goes in passes (`merge_columns`). `fs_merge_across` reads across into a work picture (`across_room`).
    - The work picture has a column for each column of the first step, also outside the frame with a turn. It has the rows of the foreground.
    - With a turn, `fs_merge_down` also reads down into a second work picture (`merge_rows`, `down_room`). `merge_fore` then reads four pixels from it (`merge_down_at`).
    - Without a turn, `merge_read` reads down that picture with `merge_along`. Each pass reads at most `MERGE_ALONG_MOST` pixels. Wider kernels step over pixels.
    - An axis-aligned `place::Fold` also splits into passes. A tilted fold or a corner pin stays in one 2D pass (`MERGE_FILTERED_MOST`).
    - The reach ends at `MERGE_SPAN` pixels from the corner of the foreground. Why: a Size near 0 would otherwise overflow the pixel numbers.
  - `merge_cover` stops the coverage of Normal and Screen at 1 when `Merging.clamp` is on.
  - The masks of a Merge go into one picture before the draw (`mask_room`, `mask_made`). `fs_merge` then mixes the background and the result by the mask and Blend.
  - With `Merging.replaces`, the result of `fs_merge` is the foreground that `merge_fore` reads, with no mode.
  - `made_into` draws an `Op::Make`. `fs_background` fills the register with the colors of a `Painting` as they are. The colors are not multiplied by their alpha. Thus a Merge adds them as premultiplied colors ([spec](../spec/compositions-tools.md#the-background-tool)). The stops go to the shader in a storage buffer.
  - `fs_noise` sums the layers of `fast_noise_octave` in `noise_sum`. It reads the alpha of the map registers. Its gradient uses `paint_ramp`, as `fs_background` does. Its colors are not multiplied by their alpha either.
  - Both gradients average N x N samples in each pixel, and both use `gradient_repeat` for Repeat. `fs_noise` reads the maps once for each pixel.
  - `letters_into` draws an `Op::Text`. It clears the register and copies the text into it.
    - `burn::inked` lays out the text on the CPU and draws the shading elements of the op, with premultiplied colors. It gives only the part of the picture that they cover.
    - It shapes each paragraph as one line. In a Text Box with Wrap, it then breaks the paragraph into lines (`broken`). Why: the tracking adds to the width of a line, and the shaper does not know it.
    - `broken` breaks at spaces. It breaks a word wider than the box between its letters.
    - In a Text Box with Clip, it keeps only the glyphs whose advance and font height are inside the box. It cuts no pixels.
    - A clipped line then goes from the first to the last glyph that stays. Thus a Line or Text border goes around only these glyphs.
    - On a Circle, the lines are laid out as for Point. Then a `Ring` turns each glyph about Center to its place on the circle.
    - A border on a Circle is one box for each glyph. The `Ring` turns each box as it turns its glyph.
    - On a Path, a `Track` cuts each segment into short steps and adds up their lengths. It puts each glyph at the arc length of the middle of its advance, turned to the tangent there.
    - `Bend` is a `Ring` or a `Track`. Each gives a `Stood` for each glyph and each box.
    - `spaced` makes the spaces wider by Word Spacing, after the shaper and before the lines break.
    - A `Change` sizes, shears and turns about an axis in 3D. `moved` applies the `Change` of the character, of the word and of the line in turn. `word_middles` gives the axis of each word.
    - `turning` makes a `Turn` from the three angles, in the order of a `RotationOrder`.
    - Then `place` turns the layout about Center and adds Center Z. It divides the offset from the middle of the picture by 1 + Perspective × depth.
    - `finite` drops a shape that has a point at the viewer.
    - The shading element has a `Change` too, about the axis of each character. It applies before the `Change` of the character.
    - A border box takes the `Change` of its level and of each level above it. Thus `boxes` gives each box with its `Axes`.
    - A fill fills the outlines of the glyphs or the boxes. An outline strokes them. Outside Only takes the fill away from the stroke.
    - With a gradient, each shape has a `Turn` from the picture to its mapping box (`seen_of`). The corners of the box go through the changes of the shape.
      - A glyph with no advance, such as a mark, takes the box of a glyph of its cluster (`character_boxes`). Else it takes the box of the character before it, else after it, else a square box.
      - Why: a box with no width gives no `Turn`, and `tinted` draws no shape that has no `Turn`.
    - Then `tinted` draws each shape alone and puts it over the shapes before it. `level_at` gives the place of a pixel on the gradient, and `Background::color_at` its color.
    - With an image, `fitted` adds the step from the box to the picture to the `Turn`. It holds Shading Mapping, Mapping Angle, Size and Aspect.
      - It scales the box to the picture first. Then it turns in the pixels of the picture. Mapping Aspect then scales the turned picture along its own side.
      - `tinted` then draws the place in the picture in the place of a color. Red and green hold it, multiplied by the alpha (`picture_at`).
      - Two shapes of an image that meet go into different layers, unless they have the same `Turn`.
      - Why: the blend of two places in the picture is not the place of the blend of their colors.
    - The texture of the element stays in `Letters`, keyed by `burn::Lettering`. The key holds the text, font, text values, element values, `CharKey` overrides, and picture size. Thus a still text is laid out once.
    - The key holds a gradient as a `Tint`: the level, the mapping values and the stops.
    - The key holds an image as a `Tint` with an `Imaged`: Shading Mapping, Image Edges and Image Sampling.
    - The `Op::Text` of an element with an image reads the register of the node on its color image input. `Inking` marks these elements in `images`.
      - An image element with no node on its input takes the Solid type. Thus it draws in its Color.
    - With `softness_on_fill` on, `softened` gives an image layer its colors before the blur. `fs_image_fill` reads the picture at the places in the layer.
    - With `softness_on_fill` off and softness above 0, `unmasked_image` writes picture places across the blur reach.
    - `softened` then blurs only the sharp alpha, and `fs_soft_over` multiplies the sharp fill by that alpha.
      - Pixel blends four pixels. None takes the nearest pixel. Area takes the mean of a grid of blends over a box.
      - The box has the sides of the picture. It holds the picture under the pixel: the steps to the next pixel across and down.
      - The grid has at most `IMAGE_AREA_MOST` blends on each side.
    - A text with an image does not go into `Letters`. The encoder of the composition goes to the GPU first, and then the layers.
      - Why: the layers read the picture that the encoder draws, and the picture can change on each frame.
    - With Distance, `inked` sorts the shapes of all the elements by the distance of their axes from the eye, farthest first (`far`). At Perspective 0, `far` gives the depth.
    - `layered` puts the shapes into layers. Each layer holds shapes of one element.
      - Two shapes that meet go into different layers when one of them is soft, or when they are of different elements.
      - Why: a soft shape blurs alone. The blur of a layer is then the sum of the blurs of its shapes.
      - Sharp shapes of one element can share a layer. `painted` and `tinted` keep their order.
      - With more than one element or with a gradient, a shape goes into a layer after each layer of an earlier shape that it meets. Thus over keeps the order of the shapes.
      - With one element of one color, over gives the same result in each order. Thus a soft shape goes into the first layer of no shape that it meets.
      - Each layer has room for the reach of the blur (`REACH`).
      - The count of layers has no limit. Thus each shape can have its own layer, and the order of the shapes stays.
      - A layer holds only its shapes. Thus a layer of few shapes has a small box.
    - `softened` takes the layers in batches. `Inks::drawn` draws each layer of a batch on the CPU, into one buffer. The batch goes to the GPU in one submission.
      - `SOFT_BATCH_BYTES` limits the bytes of the layer pictures in one batch. A layer larger than the limit goes alone.
      - The next batch starts when the batch before it is done. Why: the memory then has a limit, at each Softness and at each count of layers.
      - All the layers use the same textures. The GPU blurs a soft layer with the passes of the Gaussian blur, black past its edges (`blurred_between`).
    - `fs_soft_over` mixes the blurred layer and the sharp layer by the blend, with the glow as a gain. It puts the result over the layers before it.
      - It draws only in the box of the layer (`draw_step_in`). Then that box goes back into the texture of all the layers.
      - Why: the work of a layer then follows the size of its box, not the size of the text.
    - The key holds the `burn::Lettering` of each element. It holds the softness as the two spreads, the gain and the blend. `Letters` keeps the texture of all the layers.
    - The text is drawn at the size of the register. Why: all sizes of a Text+ follow the picture. Thus a smaller register gives the same text, smaller.
  - `fs_composed_out` writes the result back into the converted picture, at its stored turn.
- The converted picture then holds the alpha. Its parameters say so (`COMPOSED_ALPHA`, `COMPOSED_MODE`). Then `opacity` reads the alpha from it, and `placed` takes the colors as premultiplied.
- `Slot.converted_from` also holds the work. Thus a change of the composition draws the picture again.
- A slot without a composition drops its `blur::Composer`.
- A frame of the render cache already holds the composition (`Sampling::Placed`). The draw does not run it again.
- The composition of a compound clip runs on the picture of its tracks, before its placement (`Blurred::composed`, `MixDraw::finished`).

The masks:

- `blur::mask_made` makes the mask of a tool before its passes. It uses the two pictures of the passes and two pictures of `Worked.masks`.
  - A picture on the effect mask comes first. `fs_picture_mask` takes the level of its Channel and maps the range: (r − low) / (high − low), with a hard step when low is high. The mask is never below 0, and Clip White keeps it at 1 at most.
  - It draws each figure of a mask into one picture before the soft edge. `fs_shape` keeps the larger cover of the figures there.
- `fs_shape` draws the coverage of one mask from the distance to its edge. Each edge thus fades over one pixel.
  - `ellipse_distance` finds the nearest point of the ellipse by Newton steps. `box_distance` gives the distance to a box with round corners.
  - `polygon_distance` takes the nearest side, and the winding number for the inside.
  - Alternate takes an odd winding number as inside. Non Zero Winding takes each winding number that is not 0.
  - A border moves the edge by its pixels. Without Solid, the coverage is the band within the border on each side of the edge.
  - `joined_distance` gives the outer edge of a rectangle by its Border Style. Miter takes the larger distance across and down, thus the corners stay square.
  - Bevel also cuts each corner of the outer edge at 45 degrees. Round, each Corner Radius above 0 and an edge that does not move out take `box_distance`.
  - The inner edge of the band always takes `box_distance`. Why: a join changes only the corners that the edge moves out from.
- The Soft Edge blurs the coverage with the replicate border (`blur::soft_steps`).
  - Clipping Mode None also makes the mask beyond the picture. `blur::mask_pads` adds pixels at each side that the soft edge reaches from the shape.
  - The reach is the sum of the taps of the passes (`blur::soft_reach`). The added pixels are in two textures of `Worked`. `fs_mask_join` reads them at their offset.
  - Why: the replicate border then acts only beyond the reach, where no tap of a pixel of the picture goes.
  - The added pixels stop at the largest texture of the device. Beyond them, the replicate border acts.
  - A shape that is not in the reach of an edge adds no pixels. Clipping Mode Frame adds none.
- `fs_mask_join` joins the mask to the masks before it by its Paint Mode, with the forms of `PaintMode`. Merge is n + i × (1 − c).
  - c is the shape after Invert, and n is c × Level. i is the masks before it.
  - The first mask has no masks before it. `blur::mask_made` gives it Copy, so it is its own shape n.
- `blur::landed` ends the tool. `fs_masked` mixes its result with the picture that came in, by the mask.

The boxes:

- `fs_boxes` gives one flat box. The two end pixels take the part of the width that they cover.
- A box of more than 257 pixels takes two passes (`blur::box_passes`). The first is a box of an odd width n. The second takes each nth pixel.
- Why: a pass then has at most 129 taps on each side.
- The two passes give a box of the same width. Its ends are less sharp: each end falls within n pixels.
- A box wider than 65536 pixels gets that width.

Other parts:

- `render_cache::held` drops the compositions of the compound clips around a picture. They work later, at the draw, as their effects do.
- `Composition::moves_by_itself` is true for an effect tool that moves by itself. It is also true for a Fast Noise whose Seethe Rate is not 0 or has keyframes. Then `render_cache` keeps a frame for each frame of the clip.
- `export::prepare` stops an export with an error when a clip in it has a composition without a chain (`RenderPlan::broken_composition`).

## Proxies

- `proxy.generate` uses the same machinery (spec D41).
- `Env::generate_proxy` in `AvEnv` picks the encoders (`proxy::encoders`), from the codec preference and the detected GPU encoders. Automatic uses the codecs that the GPU plays (`export::plays`).
- `proxy::write` decodes one source on a GPU decoder of its own. `Maker` makes the pictures, and the draw of the export fits them (`Drawer`).
  - `vidcut-encode` encodes them, and the file is renamed into place.
  - NVENC and VideoToolbox take the drawn planes in GPU memory. The other encoders take them from memory ([gpu](gpu.md#each-decoders-frames)).
- The Matroska file keeps the timestamp of each source frame. Its `VIDCUT_ORIGIN` tag lets an unchanged source use the proxy again.
- The ProRes encoder of Vulkan makes only proxies.
- Automatic tries DNxHR LB, ProRes Proxy, AV1, HEVC and H.264 in four rounds. The first codec that opens wins.
  1. made and played on the GPU
  2. played on the GPU
  3. made on the GPU, Vulkan too
  4. the rest
- The name of the file has the codec that made it.
  - `proxy.generate` runs twice: in the job and in the edit after it.
  - The edit finds the file of the job in `MADE_WITH`. Thus the edit does not encode again.
- A proxy is 10-bit from a source of more than 8 bits, where its encoder takes 10 bits.
- It keeps the PQ or HLG of an HDR source, and the static metadata of a PQ source. An 8-bit proxy is SDR BT.709.
- A proxy has frequent keyframes (ProRes and DNxHR: each frame), and no reordering. Why: a seek then decodes few frames.

## Code

- `crates/vidcut/src/session.rs`, `crates/vidcut/src/export.rs`, `crates/vidcut/src/bundle.rs`, `crates/vidcut/src/env.rs`
- `crates/vidcut/src/live/`
- `crates/vidcut/src/gui/export.rs`
- `crates/vidcut-core/src/export/`, `crates/vidcut-core/src/export.rs`
- `crates/vidcut-core/src/render.rs`, `crates/vidcut-core/src/place.rs`, `crates/vidcut-core/src/duck.rs`, `crates/vidcut-core/src/subtitles.rs`
- `crates/vidcut-av/src/export/`
- `crates/vidcut-av/src/isolate.rs`, `crates/vidcut-av/src/burn.rs`, `crates/vidcut-av/src/screen/`
- `crates/vidcut-av/src/route.rs`, `crates/vidcut-av/src/light.rs`, `crates/vidcut-av/src/proxy.rs`
