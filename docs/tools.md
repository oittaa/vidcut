# Developer tools

**The build:** vidcut gives its version with its build, as `0.1.0-g7c1ba35a-20261110`.

- The build is the commit and the date of the commit. `-dirty` at the end tells that the build had changes that no commit holds.
- `vidcut --version`, the status bar, `vidcut doctor`, the report of an export and the MCP server give it.
- `crates/vidcut/build.rs` reads the commit from git (`VIDCUT_BUILD`). A build without git gives the version alone.
- `.cargo/config.toml` sets `VIDCUT_CHECKOUT` to the folder of the checkout. The build script runs again when this value changes.
  - Why: worktrees that share one `CARGO_TARGET_DIR` share one output of the build script. Without the value, a build can keep the commit of another worktree.

**Fixtures:** this command makes a fixture, caches it and prints its path:

```bash
cargo run --release -p vidcut-media --example make_fixture -- hevc10 mkv 3840x2160 60 600
```

- `g=GOP` sets the keyframe spacing. `b=BFRAMES` sets the B-frames.
- H.264 with B-frames has open GOPs.
- `busy` adds new noise around the barcode in each frame. Thus the stream is heavy to decode.
- `tff` or `bff` makes an interlaced stream, top field first or bottom field first. Each field shows the barcode block at a new place.
- `media/interlaced-tff.mov` of the measurements is `make_fixture h264 mov 1920x1080 25 50 tff`, copied there.

**GPU check:** `scripts/gpu-check.sh` (release build) shows what runs on the GPU in four common exports and in the viewer.

- It uses 5 s of the Big Buck Bunny 4K60 clip from 1:00, plain and at 150% zoom.
- For each, it exports with the hardware encoder and prints the export's report, the time and the CPU time.
- It prints the PSNR of 12 frames against the CPU encoder's frames.
- It prints where the viewer's picture was held, and its PSNR against the export pipeline's frame.
- `scripts/fetch-test-media.sh bbb-2160p60` gets the clip.

**Project speed:** `scripts/history-speed.sh [EDITS]` (release builds).

- It makes a project of 300 media and 2000 clips in a temporary folder, with `FILL` undo steps (100).
- It then times EDITS edits. A command that only reads follows each edit.
- It prints the size of the history after each edit.

**Window speed:** how fast the timeline draws with 30,000 clips, in the real window.

```
scripts/fetch-test-media.sh bbb-1080p30 tos-720p-mov nasa-roman-presser-medium nasa-speech-1979
cargo run --release -p vidcut --example gui_speed
```

- The first command gets the four videos (2.1 GB) and checks them against their checksums. It does nothing if they are there.
- The second command has no options. It makes the same project of 30,000 clips on 19 tracks each time.
- The project has dissolves, dips, wipes, fades, volume keyframes, zooms, color grades and speed changes. It also has compound clips, titles, markers and subtitles.
- Some clips have picture effects, an equalizer, a color group or a shared grade. Some sounds are on a layer above other sounds.
- The project also has a closed copy of the timeline.
- The test adds them with the commands of vidcut and prints how many there are.
- It also prints a checksum of the project. Compare two commits only if their checksums are the same.
- It opens vidcut on the full screen of the main monitor, zooms and moves the timeline with mouse wheel events, and plays it without sound.
- Then it sends vidcut an edit five times a second. After that it moves a clip and trims a clip with the mouse.
- The test prints about how long it takes. It takes longer if vidcut freezes.
- If the project is new or changed, vidcut opens two times. The first window fills the cache with the thumbnails, for about 100 seconds. Only the second window gives numbers.
- For each step, it prints the number of frames and the CPU time of a frame: usual, p99 and slowest.
- 99% of the frames are not slower than p99. With fewer than 100 frames, p99 is the slowest frame.
- It also prints the frames a second and the slowest frame on the screen. The screen limits these, not the CPU time.
- It counts only frames that a mouse event moved or zoomed, and the frames while it plays or edits, at least five for each step.
- The CPU time is the time of the window thread for one frame. It does not include the wait for the screen or the hand-over to the graphics card.
- A move also moves the playhead, as in the app with its default settings. Thus the time includes the seek.
- It also prints the time from Ctrl+A until the selection shows.
- Each step starts in the middle of the timeline. Only the clip to move is near the start. The test stops with an error if the timeline is not there or does not move. It also stops if the timeline is too small to show the tracks, or if a drag did not do what its name says.
- It saves a picture of the window before each step.
- All its files are in the folder `vidcut-gui-speed` in the temporary folder. Delete the folder to start from nothing.
- The numbers depend on the computer and the screen size. Compare only runs from the same computer.

To time the edits and the saving in the same project, add `edits`. This opens no window:

```
cargo run --release -p vidcut --example gui_speed -- edits
```

- It starts the part of the app that does the edits, and sends it each edit and then its undo.
- It times 39 kinds of edits, from switching one clip off to coloring all clips.
- It prints the time of each, in milliseconds.
- "Shown" is the time until the window gets the new project. "Undo" is the same for the undo.
- "Answers" is the time until the app answers the next question.
- "Saved" is the time until the app says that the project file has the edit.

To see what a long undo history changes, add `history`. This opens no window either:

```
cargo run --release -p vidcut --example gui_speed -- history
```

- It fills the history with edits that switch one clip on or off, to 1,000 and then 10,000 steps.
- At each size it opens the project again. It prints the size of the project file, the time to open it, and one zoom change and its undo.
- "Open" is the time to open the project, without making the graphics device.
- "List" is the time to ask for the history with no limit. That gives the newest 100 steps, not all of them.
- "To start" and "to end" are the times until the window gets the new project, not until the file is saved.
- Between the sizes it prints how long the edits that fill the history took.

To see which part of a frame is slow, add `--features profile`:

```
cargo run --release -p vidcut --features profile --example gui_speed
```

- This does the same test. At the end, it prints where the CPU time of a frame goes, for each step and for Ctrl+A.
- The time of a part does not include the parts inside it.
- It also writes `flame.html`, with flame graphs of the same parts.
- The graphs show the mean, the p99 frame and the slowest frame. For Ctrl+A, the sum of its frames replaces the mean.
- The names are the names in the code.
- `profiling::function_scope!()` at the start of a function adds it to the graphs.
- The recording takes some time itself. Use the numbers of the command without `profile` as the result.

**Step-back speed:** `scripts/step-back-speed.py [STEPS] [MB…]` (release builds).

- It opens a window on a 4K 10-bit HEVC clip with keyframes 2 s apart.
- It times STEPS steps back (100), one request for each step.
- It does this with `player.video_memory_mb` at each MB given (1024 8192).
- `CLIP=FILE` times another clip.

**Face speed:** `python3 scripts/face-speed.py [SIZE…]` (release build).

- It runs `motion.find` with the slow face model on 8 s of the clip `tos-720p-mov`, at each SIZE given (640 1280).
- It prints the time in the model for each picture.
- From the `model call` lines in the log, it prints the faces found for each picture. A wrong model output can give many faces in each picture.
- From the same lines, it prints the time of each step for each picture. It gives the first call apart, because only the first call has the clock step.
- It compares the wait in the early calls with the wait in the last calls. A longer wait at the end can show a GPU that slows when it gets hot.
- From the `gpu` lines in the log, it prints the GPU time for each picture, each stage and the slowest layers.
- The finds, their cache and the log go to a temporary folder. Thus each run measures again.

**Stabilize speed:** `python3 scripts/stabilize-speed.py [--modes M,M] [--runs N] [--seconds S] [--json FILE] CLIP…` (release build).

- For each clip and each mode, it runs `picture.stabilize` on the whole clip.
- It prints the frames a second of the analysis, the zoom, and the `motion` and the `shake` before and after.
- It also prints the cost of the analysis, from `scripts/usage.py`.
- Before each timed run, it removes the analysis from its cache. Thus each run reads and measures every frame again.
- An untimed run of each clip comes first. Thus the decoder and the disk are ready.
- The time includes the start of vidcut and the decode, with the GPU settings of this computer.
- `--runs N` prints the median of N runs. `--seconds S` uses only the first S seconds of each clip. `--json FILE` writes each result.
- The projects and their cache go to a temporary folder.

**Smart Reframe fit:** `python3 scripts/reframe-fit.py [--size WxH] [--fps F] [--scaling S] [--subject S] [--smooth S,S] [--tolerance T,T] [--json FILE] TIMELINE.otio` (release build).

- TIMELINE.otio holds clips with Position keyframes. They are the reference move of each clip.
- The script makes a project with the frame size, the frame rate and the scaling given. The defaults are 1080x1920, 24 fps and `fill`.
- Then it imports the file. Thus the import changes the Pan and Tilt of the file into the pixel moves of that scaling.
- `--subject` follows that subject. Without it, the move follows what stands out.
- For each smooth value and each tolerance, it runs `picture.reframe` on all the clips.
- At each frame from the first to the last reference keyframe, it measures the distance between the two positions, in pixels of the frame.
- Between two keyframes, each position is a straight line. The handles of the keyframes are not used.
- It prints the median, the mean and the largest distance, and the keyframe counts of the two moves. `--json FILE` also writes the result of each clip.
- The project goes to a temporary folder. The analysis stays in the cache of vidcut. Thus a second run measures no frame again.

**Dolby Vision 8.4 curves:** `python3 scripts/dolby-vision-hlg-fit.py [--samples N] [--seed N]`.

- It makes the curves that turn the HLG picture of an export into PQ, and prints the tables for `crates/vidcut-media/src/dovi.rs`.
- The goal is BT.2100: a peak of 1000 cd/m² and a system gamma of 1.2.
- The same samples and seed give the same tables.
- Then it prints the largest error on grays, and the ΔE ITP (BT.2124) of colors that are not used in the fit.

**Cost of a program:** `python3 scripts/usage.py -- COMMAND…`

- It runs the command and prints the wall time, the CPU time, the CPU use, the peak memory and the use of each GPU engine.
- CPU use is the CPU time over the wall time, in cores and in percent of all threads.
- GPU use is the mean busy time of each engine type (3D, Compute, VideoDecode), as Task Manager shows it.
- `--name NAME --log FILE` samples the processes with that name four times a second, until it stops. Use it for a program that runs already, for example an other editor. `--pid PID` samples one process.
- `--log FILE --from T0 --to T1` prints the cost between two times of that log, in seconds since 1970.
- Memory, GPU use and `--name` need Windows.

**Stabilize scores:** `uv run --with opencv-python-headless --with numpy scripts/stabilize-score.py --original VIDEO [--clips N] [--names A,B] NAME=VIDEO…`

- It gives the three usual scores of video stabilization (Liu et al. 2013) for each stabilized video against the original.
- Cropping: the mean share of the picture that the output keeps. Distortion: the worst stretch of a frame. Stability: the share of the slow motion in the camera path.
- Each score goes from 0 to 1. Higher is better.
- `--clips N` scores each N frames as one clip.
- The docstring of the script gives each formula.

**Face check:** `uv run scripts/face-check.py [SIZE]` (release build).

- It finds the first step of the slow face model where the GPU result is wrong.
- It runs `motion.find` with `VIDCUT_SUBJECTS_DUMP` on 1 s of the clip `tos-720p-mov`, at SIZE (640 when not given).
- It gives the same pictures to onnxruntime on the CPU, and reads the output of each step from the ONNX graph.
- For each step, it prints the largest difference as a share of the largest value. A share of more than 0.01 is far off.
- It needs what the face speed script needs, and numpy, onnx and onnxruntime. `uv run` gets these packages, and a Python version that onnxruntime supports.
- `RANGE=A..B` checks another part of the clip. `VIDCUT_GPU_CONV` selects the convolution kernels.

**Saliency check:** `uv run scripts/saliency-check.py` (release build).

- It compares the saliency maps of vidcut with the official UNISAL code.
- It runs `picture.reframe` with `VIDCUT_SALIENCY_DUMP` on 2 s of the clip `tos-720p-mov`, in a frame of 1080x1920.
- It gets the UNISAL code at the commit of the weights in the catalog. It gives the same pictures to that code, with PyTorch on the CPU, in the same order of the five hidden states.
- For each picture, it prints the largest difference of the map as a share of its range.
- It also prints the distance between the point of vidcut and the point of the official map, in pixels of the map.
- A share of more than 0.01 is far off.
- It needs the model on this computer: `vidcut models check unisal --download`. `uv run` gets numpy and torch.
- `RANGE=A..B` checks another part of the clip.

**Slow and dropped frames:** `scripts/playback-check.py [--log DIR] [CODEC…]` (`make playback`, release builds).

- It opens a window on 4K60 `busy` AV1, 10-bit HEVC and VP9 clips with keyframes 2 s apart.
- It does each of these moves once: play forward, play backward, jump and play, step both ways, and run and step Dynamic Trim.
- For each move, it prints:
  - the frames that the viewer showed late or skipped,
  - the frames of the two-up that it passed over,
  - the time of each step.
- It fails when a frame was late, skipped or passed over.
- `--log` keeps the log of each window, with its debug lines, as `DIR/CODEC.log`.

**transcribe.cpp's bindings:** `python3 scripts/transcribe-sys.py BINDINGS`.

- It writes crates/transcribe-cpp-sys/src/transcribe_sys.rs from the bindings that the transcribe-cpp-sys crate ships (its bindings/rust/sys/src/transcribe_sys.rs).
- In the file that it writes, each function calls the library that vidcut loads at run time.
- For a new transcribe.cpp, run it on the bindings of that version. Then put its version and the sizes and SHA-256 of its prebuilt libraries in the catalog (`catalog::TRANSCRIBE_CPP`, `catalog::RUNTIMES`).

**Speech recognition speed:** `python3 scripts/stt-speed.py [--audio FILE] [--seconds S] [--devices KINDS] [--json FILE] [MODEL[@PIECE]...]`.

- It times speech recognition models through transcribe.cpp, on each device of the computer.
- It times the load and two runs over the first S seconds (600) of FILE. It also gives the device memory that the model holds.
- The default FILE is `nasa-speech-1979`, which it gets from the media manifest.
- MODEL is a GGUF file, or REPO/FILE of a handy-computer repository on Hugging Face (Parakeet Ultra, Whisper large-v3 and Qwen3-ASR 1.7B at Q8_0).
  - It downloads the models into `$VIDCUT_TEST_DATA/models`.
  - MODEL@30 gives the model 30 s pieces.
- The first run puts two things into `$VIDCUT_TEST_DATA/stt-speed`: the prebuilt transcribe.cpp library for the system, and the Python packages that it needs.
- It checks the clip, the library and the models against their SHA-256.
- `--json FILE` also writes the results to FILE.

**Threads:** `scripts/threads.sh [PID] [SECONDS]` (Linux).

- Once a second, it prints the threads of the process by name, with their total and the resident memory.
- Example: `vidcut-play-vid=32` is the decode thread of the player and the 31 threads that FFmpeg started from it.
  - The FFmpeg threads carry the name of the thread that started them.
  - Linux keeps 15 characters of a thread name.
- By default, PID is the newest `vidcut`.
- The debug lines of `vidcut_media::decode` give the thread count of each reader when it opens. They also give how many readers are open when one opens or closes.
- The debug line of `vidcut_ai::subjects` is for `motion.find`. It gives the pictures that the model saw, the frames decoded, the time, and the time in the model.
  - With the slow face model, one `model call` line of `vidcut_ai::subjects::net` comes for each call of the model. It gives the faces found and the time of each step of the call:
    - upload: the pictures go to the GPU.
    - send: vidcut records the passes and sends them to the GPU.
    - clock: the GPU timing of one pass.
    - wait: vidcut waits for the GPU and reads the results back.
    - boxes: vidcut makes the boxes from the results.
  - The GPU works while vidcut uploads the pictures of the next pass. Thus the wait can be shorter than the GPU time.
  - The `gpu` lines of `vidcut_ai::subjects::net` give the GPU name and the GPU time of one pass, and of each layer in that pass. Each find measures one pass.
  - On a GPU that writes timestamps inside a compute pass, the times come from these timestamps. When the log has the debug lines of `vidcut_media`, vidcut asks the device for this feature.
  - On another GPU, vidcut runs each dispatch of that pass again on its own and waits for it. The time is the wait on the CPU, with the time to send the dispatch.
  - The time in the model then also holds this second run. The line of the pass names the method.

**GPU encoders:** `cargo run -p vidcut-export --example encoders` makes a test encode with each GPU encoder (NVENC, VAAPI, AMF, QSV) on each GPU. It does not use the cache.

**Other FFmpeg versions:** `scripts/ffmpeg-check.sh [TARGET…]` (Docker) runs `scripts/check.sh full` against the checkout, in a container for each target. Then it prints a summary.

- Targets:
  - `lts`: Ubuntu 26.04's FFmpeg 8.0.
  - `release`: the newest release.
  - `master`: FFmpeg's git master. It is allowed to fail.
  - The default is `lts release`.
- `--fast` runs `scripts/check.sh`. `-- CMD` runs any command, and `-- bash` runs a shell.
- The containers have no GPU, display or audio device.
- `scripts/ffmpeg-host.sh [release|master] [-- CMD]` runs a command on this computer, with its GPU, against the FFmpeg of the target.
  - It copies FFmpeg out of the image to `target/ffmpeg/TARGET/prefix`, once for each image.
  - It sets `FFMPEG_DIR`, `LD_LIBRARY_PATH` and a cargo target directory of its own (`target/ffmpeg/TARGET/cargo`).
  - It sets a linker wrapper that searches the FFmpeg directory first. This is necessary because alsa-sys puts the directory of the system ahead of it.
  - Its FFmpeg runs with the libraries of this computer: Ubuntu 26.04's, as in the image.
- The FFmpeg build (`scripts/ffmpeg/build-ffmpeg.sh`) is a cached image layer. `VIDCUT_FFMPEG_MASTER=COMMIT` pins master.
- The builds and the images take GBs of disk. To free the space: `docker volume rm $(docker volume ls -q -f name=vidcut-ffmpeg)` and `docker image rm vidcut-ffmpeg:lts vidcut-ffmpeg:release vidcut-ffmpeg:master`.
- For a newer release, put its version and tarball sha256 in `scripts/ffmpeg/release.env`. The steps are in that file.
- Where those builds are already installed, `scripts/with-ffmpeg.sh 8.1 -- cargo test -p vidcut-media --lib` selects one. The other names are `9.0.2` and `lts`.
  - `lts` is Ubuntu 26.04's FFmpeg 8.0, the default that `pkg-config` finds.
  - `8.1` is FFmpeg 8.1.3 at `/opt/ffmpeg/8.1`.
  - `9.0.2` and `release` select the release in `scripts/ffmpeg/release.env`, at `/opt/ffmpeg/9.0.2`.
  - `8.1` and that release get the linker wrapper and a cargo target directory of their own, as with `ffmpeg-host.sh`.

**The macOS build, checked from Windows:** `cargo clippy --target aarch64-apple-darwin --workspace --all-targets -- -D warnings`, after `rustup target add aarch64-apple-darwin`.

- It does not link or run anything.
- With `FFMPEG_DIR` set as usual, it needs the C headers of macOS from Zig (`winget install zig.zig`).
- Set `BINDGEN_EXTRA_CLANG_ARGS_aarch64_apple_darwin="-isystem ZIG/lib/include -isystem ZIG/lib/libc/include/any-macos-any"`. ZIG is the folder with `zig.exe`.

**A smaller FFmpeg:** `VIDCUT_FFMPEG_WITHOUT=libx264,libopus` makes vidcut operate as if those parts are missing.

**The player under load:** `cargo run --release -p vidcut --example player_load -- PROJECT [SECONDS] [gpu]`:

- It plays the timeline with the real player and a paced device, which presents 60 times a second.
- It measures three runs: the player alone, the player beside four filmstrip workers and a job, and that load alone.
- The workers and the job yield to players, at the lowest priority.
- One worker at a time decodes beside the player, as timeline tiles do.
- It prints the presents that showed the previous picture, the tiles and job frames each second, the maximum thread count and the peak memory.

**Media inspection** (`crates/vidcut-media/examples/`, `tiles` in `crates/vidcut-play/examples/`, and `passes` in `crates/vidcut-export/examples/`):

- `read_barcode FILE...`: the barcode index in images or video.
- `packets FILE [FROM TO]`: video packets in decode order, with pts, dts and keyframe flags.
- `tiles FILE [HEIGHT] [gpu]`: timeline tiles, timed at spacings from 0.25 to 30 s. `gpu` decodes on the GPU in use.
- `seek_check FILE...`: seeks to each frame of barcode fixtures, on the CPU and on each GPU decoder. It lists the seeks that show other frames.
- `field_check SOURCE|REFERENCE FOLDER`: compares the frames in `FOLDER` with a reference, frame by frame in name order.
  - With `SOURCE`, the reference is FFmpeg's `bwdif` in field mode on that interlaced file. With a folder, it is the frames in that folder.
  - It prints the largest and the mean difference in each frame, with the place of the largest.
  - It compares float values with no clip, and prints the range of the values on each side. FFmpeg's conversion to RGB clips the `SOURCE` reference to 0 to 1.
  - It gives them in three parts: the top and bottom 4 rows, moving areas and still areas.
  - A pixel moves when its luma in `FOLDER` differs by more than 2 levels from the frame before or after.
- `decode_speed FILE [FRAMES] [START_S]`: the decoding speed, the cores and the seek times, on the CPU and on each GPU decoder.
  - It starts at `START_S` seconds into the file. On Windows, it also prints the GPU memory that the decoding takes.
- `passes FILE START_S SECONDS CODEC ENCODER MBPS [key=value…]` (release build):
  - It exports a stretch at a bitrate (`qN`: constant quality), with `video.*` settings (`passes=2`).
  - It prints the bitrate that it reached, the time and the luma PSNR.

**The AI models and HDR:** `cargo run --release -p vidcut-engine --features dev-tools --example hdr_models` (`hdr_check`).

- It runs each AI model through two pipes: PQ or HLG, and SDR. Each model uses 32-bit float RGB.
- Upscale makes 1920×1080 from 480×270. It compares the result with the real frame, and with Classic.
- Retime Process makes the frame half way between two frames. It compares it with the real frame between them, and with Frame Blend.
  - It leaves out pairs with a shot change.
- It prints these measures of each result against the real frame:
  - `dE`: the mean ΔE ITP (BT.2124) of the pixels.
  - `low`: the mean ΔE ITP of the means of 40×40 blocks, in linear light. It shows the errors of large areas, without the detail.
  - `mean`: the ΔE ITP of the means of the whole frames, in linear light. It shows a shift of all of the picture.
  - `Y`: the mean luminance over the mean luminance of the real frame.
  - `PSNR`: the PSNR of the code values.
- It scores the frames on all cores.
- `hdr_models scale` runs only Upscale (`fast` or `slow` picks one model), and `hdr_models retime` only Retime Process.
- `hdr_models float` checks that AI Fast, AI Slow and Retime Process keep float values outside 0..1, with synthetic bands, OpenEXR round-trips and linear HDR manifest clips.
- `hdr_models share` checks that the viewer's device reads an AI picture from GPU memory, with one 3840×2160 float picture (`check_sharing`).
  - It compares the values on the viewer's device with the values drawn.
  - It compares the time with the copy through memory.
- `hdr_models macos` checks that the scaler and the frame rate conversion of macOS keep float values outside 0..1 (`check_macos`).
  - It scales synthetic bands from 480×270 and from 640×360 to 1920×1080. From 640×360, the Lanczos filter makes the picture smaller.
  - It checks that an edge in the picture stays in its place.
  - The frame rate conversion makes a frame between two still pictures. The bands must keep their values.
  - It makes frames of a real clip, hdr10plus-croatia-av1, with its code values times 2.0. Thus its highlights are above 1.0.
    - It makes every other frame from the two frames next to it, and compares it with the real frame.
    - It gives the error of the samples outside 0..1, and the share of the pixels with such samples.
    - It compares the frame rate conversion with the plain mix of the parts outside 0..1.
    - The plain mix adds the parts outside 0..1 of the two frames at the same pixel, by their distance in time. It adds them to the made frame of the frames clamped to 0..1.
    - With the optical flow, the error outside 0..1 must not be more than with the plain mix.
  - A diagnostic line gives the optical flow over two bars that move 120 pixels, and the made frame there. It does not fail.
    - The red of each bar is above 1.0. Green and blue have a texture of blocks in 0..1, on the bars and on the background.
- `hdr_models speeds` measures each model in a process of its own: the time per frame and the GPU memory, on Vulkan and DX12 only.
  - For the frame rate conversion of macOS, a second line gives the part of the time in the session of the optical flow.
  - Other work on the GPU makes the times longer. `nvidia-smi` shows it on NVIDIA.
- `hdr_models pictures DIR` writes one frame of each upscaler as 1920×1080 RGB48 files.
- On macOS, it tests the AI of macOS only.
- The clips are in `tests/media-manifest.toml`. `scripts/fetch-test-media.sh NAME` gets each one.

**GPU compute and Magic Mask** (`kernel_check` in `crates/vidcut-media/examples/`, `mask_bench` in `crates/vidcut-analysis/examples/`):

- `kernel_check` runs GPU compute and attention kernels against a 64-bit float CPU reference with NaN guard bands (`--features dev-tools`).
- `mask_bench [tiny|large|all] [--download] [--frames N] [--subjects 1|2] [--models DIR] [--compare]` times Magic Mask tracking on a synthetic 1280×720 scene.
  - It prints the adapter and active compute features, with no clip files needed.
  - `--compare` checks mask IoU against `VIDCUT_GPU_MATH=ref` and prints the steady-state frame time, FPS and IoU.

**The viewer's picture:** `vidcut frame render --at TIME --out F.png --viewer` draws a frame of the timeline as the viewer draws it, with no window.

- It uses the player, its GPU decoding, and the viewer's shader on a GPU device of its own (`live::draw::render`).
- It shows the cues of the shown subtitle track, as the viewer does.
- Without `--viewer`, `frame render` draws the frame with the export's pipeline.
- The answer names the renderer. It gives the layout and the place of each layer of the picture, from the bottom up.
- If the player cannot make the frame, the error is the error of the player.

**The scopes:** `vidcut frame scope waveform --at TIME --out F.png` renders one scope of that same picture, with no window. The others are `parade`, `vectorscope`, `histogram` and `chromaticity`.

- It draws the frame at the size of the timeline.
- It reads the picture through the Scopes LUT of the project, as the scopes of the GUI do. A file that cannot be read is an error.
- The PNG has the lines of the scale, with no text.
- The answer names `colors`, which is the timeline color space. It gives `marks`, with the label and the place of each line of the scale.
- The answer also gives `scale` and `video_levels`, from the preferences.

**The refusals of Upscale:** `scripts/upscale-check.sh` asks an export and the viewer about three clips, with the upscaler of macOS. In each case, the two answers must agree.

- It builds vidcut and makes its clips with `make_fixture`. It needs no clicks.
- On macOS, the clip that the scaler enlarges works in both. Elsewhere, both refuse it.
- `VIDCUT` gives another build of vidcut. Without it, the script runs vidcut through `cargo run`, so it follows `CARGO_TARGET_DIR`.

**The macOS retime in an export:** `scripts/mac-retime-check.sh` exports 15 frames at half speed, with the frame rate conversion of macOS.

- It builds vidcut and makes its clip with `make_fixture`. It needs no clicks.
- It passes when the export ends and the conversion made frames between the source frames.
- It prints the formats of the pictures and of the optical flow in the export.

**Debugging:**

- Each running vidcut writes a log file of its own into the `logs` folder of its state folder.
  - A line has the time, the level, the part of vidcut that wrote it and the text.
  - All the log files together keep at most 64 MB (`LOG_BYTES`) and 100 files (`LOG_FILES`). The oldest files go first.
  - The log has errors, warnings and info lines. The warnings and errors of vidcut also show in a terminal.
  - `VIDCUT_LOG` sets the level for all parts, or for one. It takes the levels `error`, `warn`, `info`, `debug` and `trace`. The parts it does not name stay at `info`.
  - `VIDCUT_LOG=debug,ffmpeg=info` writes what vidcut decodes and draws, and why.
  - The messages of FFmpeg come from the part `ffmpeg`. Those of transcribe.cpp and ggml come from `transcribe_cpp`.
  - A crash is written to the log from the part `panic`.
  - The debug line of `vidcut_export::export` comes at the end of each export. It tells where the time of the frames went, in seconds.
    - On the export thread: decoding, mixing the sound, and waiting for the draw thread.
    - On the draw thread: waiting for frames, drawing, GPU uploads, and waiting for the encoder's thread.
    - The drawing has four parts: the decoded picture in, the draw, waiting for a free output buffer, and the encoder's planes.
    - On the encoder's thread: waiting for frames, waiting for the draw, encoding the video and the sound, and the end (flush and trailer).
    - The wait for the draw has two parts: the wait for the GPU, and the copy into the encoder's frame.
    - The draw is the CPU's time to record and submit the GPU's work. It does not wait for the GPU.
    - When NVENC takes the planes in GPU memory, the encoder's thread waits for the GPU. Otherwise, the draw thread waits for it in the encoder's planes.
    - The line times only the last pass over the frames. It leaves out the first pass of a two-pass export and the light measurements.
  - The debug lines of `vidcut_ai::upscale::nanovsr` give the time of each step of each AI Fast chunk.
  - The debug lines of `vidcut_ai::upscale::flashvsr` give the time of each step of each AI Slow chunk: the input projection, the blocks and the decoder. They also give how many caches are in main memory, how many GB go there and back, and how long AI Slow waits for them.
  - On macOS, a debug line of `vidcut_media::frame_processor` names the pixel formats that each processor of macOS takes, as four-character codes (`format_in`). A 10-bit or half-float format can carry HDR.
- On macOS, `vidcut doctor` also lists these formats for a 1920×1080 frame rate conversion and a 960×540 super-resolution scale (`macos_frame_processors`).
- A GUI that has not ended 10 s after its window closed (`EXIT_PATIENCE`) tells the stage and the wait state of each thread.
  - Then it aborts when the log has the debug lines of `vidcut_system`. Otherwise, it exits with 1.
  - First build with `CARGO_PROFILE_DEV_DEBUG=2 cargo build`. Other debug builds have no debug info.
  - `VIDCUT_LOG=debug,ffmpeg=info gdb -q -batch -ex run -ex "thread apply all bt 15" --args target/debug/vidcut -p PROJECT` shows the stack of each thread at the hang.
- `VIDCUT_LOG=info,ffmpeg=debug` also writes the detailed messages of FFmpeg.
- `VIDCUT_HWDEC` selects the GPU decoder of the player: `nvdec[:CUDA index]`, `vaapi[:render node]`, `d3d11va[:adapter index]`, `videotoolbox` or `none`.
- `WGPU_BACKEND` (`vulkan`, `metal`, `dx12`) and `WGPU_POWER_PREF` (`low`, `high`) select the backend and the adapter of wgpu.
- `WGPU_VALIDATION=0` turns off the validation layers in debug builds.
- `VIDCUT_FLASHVSR_DUMP=DIR` makes the AI Slow upscaler write its stages as `.npy` files into `DIR`. A check against the official PyTorch code reads them.
  - `inputNNN.npy`: each enlarged input frame, at the model size, 8-bit RGB.
  - `chunkK_noise.npy` and `chunkK_latents.npy`, for each chunk: the noise and the latents after the one step, `[16, 4, H/8, W/8]`.
  - `chunkK_x_in.npy` and `chunkK_x_blockN.npy` (N is 0, 6 and 29), for the first two chunks: the hidden state before block 0 and after block N, `[tokens, 1536]`. The tokens are in the order of the official code.
  - `frameNNN.npy`: each output frame after the color fix, 8-bit RGB. The official code makes these frames with `--cf`.
- `VIDCUT_INTERPOLATE_DUMP=DIR` makes Retime Process write each frame that it makes as `.npy` files into `DIR`, all 8-bit RGB `[H, W, 3]`.
  - `NNNN-a.npy` and `NNNN-b.npy`: the two source frames, at the size of the made frame.
  - `NNNN-out-T-PROCESS.npy`: the made frame, with the weight `T` of the later frame and the process, such as `AIFast`.
  - A check against a PyTorch version of a model reads them.
- `VIDCUT_MASK_DUMP=DIR` makes the Magic Mask model write its stages as `.npy` files into `DIR`, all float, `[H, W, C]`.
  - `image.npy`: the input at the model size, normalized. `feat-s0.npy` and `feat-s1.npy`: the high-resolution features. `vision.npy`: the image features.
  - In a track, each frame writes these four files with its step number, for example `image-3.npy`. Step 0 is the frame of the clicks.
  - `masks-N.npy` and `scores-N.npy`, for each subject: the 256 × 256 logits of the four outputs, then their predicted overlaps and the object score.
  - `N` counts the decodes of the run, from 0.
  - The scripts in the sam2 folder of the test data compare them with the official SAM 2.1 code.
- `VIDCUT_MASK_PROFILE=1` writes GPU stage times for step 9 of a Magic Mask run to the log. `all` writes each step, and a number writes that step.
- `VIDCUT_SUBJECTS_DUMP=DIR` makes `motion.find` write what the model gets and what it finds as `.npy` files into `DIR`.
  - `NNNNN.npy`: each picture at the size of the model, as blue, green and red planes of 8 bits, `[3, H, W]`.
  - `boxes.npy`: one row for each found box, `[K, 6]`: the picture, the center, the size and the score. The center and the size are fractions of the picture content.
  - `content.npy`: the width and the height of the picture content, in pixels of the model input.
  - With a model on the GPU, `stage-NN-STEP.npy`: the output of each step of the network for the first two pictures, `[N, H, W, C]`.
    - The models on the GPU are the slow face model, and YOLOX-S with `gpu.acceleration` on.
  - vidcut runs the pass again for each step and stops it after that step (`Gpu::stop_after`). Thus later steps cannot write over the output.
  - A check against an ONNX runtime reads them.
- `VIDCUT_SALIENCY_DUMP=DIR` makes `picture.reframe` write what the saliency model gets and makes as `.npy` files into `DIR`.
  - `NNNNN.npy`: each picture as the model gets it, `[H, W, 3]`: red, green and blue after the normalization.
  - `map-NNNNN.npy`: the map of each picture before the softmax, `[H, W]`.
  - `points.npy`: the point of each picture, `[N, 2]`, as fractions of the picture.
  - `scripts/saliency-check.py` reads them.
- `VIDCUT_GPU_CONV` turns off the fast convolution kernels of the GPU layers (`compute::ops`). A different result then shows a fault in a kernel that is off.
  - `direct`: no Winograd convolutions (`WINO_GEMM`).
  - `plain`: no Winograd convolutions, no `CONV4`, no 4-wide element kernels and no `attend_fast_source`. Each convolution uses `CONV` or scalar kernels.
- `VIDCUT_GPU_MATH=ref` turns off 16-bit float, subgroup and cooperative-matrix compute kernels.
- `VIDCUT_GPU_COOP=0` turns off cooperative-matrix compute kernels.
- `vidcut models list` prints the catalog of models and speech services. `--json` gives all of it.
- `vidcut models check MODEL` checks the SHA-256 of each file of a model, then loads it.
  - For a transcribe.cpp model, it compares what the model reports with the catalog.
  - It compares the languages, the kind of times, the longest audio and the most speakers.
  - A difference is an error that names the field.
  - `--download` gets the files that this computer doesn't have first.
- To change a model or a service in the catalog (`crates/vidcut-project/src/catalog.rs`):
  1. Change only the entry of the model.
  2. Take the sizes and the SHA-256 from the release data of GitHub or Hugging Face.
  3. Take each limit from the documentation of its maker, and set the date of the check.
     - A limit that transcribe.cpp reads from the model file has `Source::ModelFile`.
     - Without a source, the limit is not recorded (`Source::Unrecorded`).
  4. Run `vidcut models check MODEL --download`, then the commit gate.
  5. The pull request lists each changed field: the old value, the new value and the source.

- **Auto Color training:** `scripts/auto-color-train.py` trains `crates/vidcut-draw/src/auto_color.safetensors` deterministically.
  - Run `python scripts/auto-color-train.py`.
  - When absent, the script downloads and verifies about 11.6 GB of data into `$VIDCUT_TEST_DATA/auto-color/`:
    - SimpleCube++ `train` (`CC BY 4.0`, Zenodo record 4153431).
    - `marcosv/rgb2raw` (`MIT`).
    - Four `CommonCatalog CC-BY` shards (`CC BY 4.0`).
  - Exact weights match only on the same GPU and library versions (recorded with the SHA-256 in `tests/auto-color/summary.json`).
  - Benchmark tables and DaVinci Resolve 21.2 baselines live in `tests/auto-color/summary.json`, `tests/auto-color/simplecube-test.tsv`, `tests/auto-color/intel-tau-225.tsv`, and `tests/auto-color/resolve-compare-100.tsv`.
