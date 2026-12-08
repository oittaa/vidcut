# GPU

- vidcut decodes, scales, mixes, shows and encodes on the GPU where the GPU gives the same results as the CPU.
- One GPU does all of this work.
- A frame stays in GPU memory as far as the next step can take it. Then it comes down to memory.
- [playback](playback.md) and [export](export.md) tell about the pipelines around this. [gotchas](../gotchas.md) tells about the drivers.

```mermaid
flowchart LR
  dec["hw::GpuDecoder"] --> frame["frame on a route::Place"]
  frame -->|"Route::Kept"| kept["kept as decoded"]
  frame -->|"Route::Whole"| mem["memory"]
  kept --> screen["screen::Screen<br>picture.wgsl"]
  mem --> screen
  screen --> shown["viewer"]
  screen -->|"fs_encode"| planes["the encoder's planes"]
  planes -->|"CUDA, IOSurface"| genc["GPU encoder"]
  planes -->|"read back"| cpu["CPU encoders"]
  cpu -.->|"uploaded"| genc
```

## The GPU and the decoder

- `gpus::list` lists the GPUs once, by PCI ids and slot (`Gpu::id`). A Mac lists no GPUs.
- `gpus::in_use` is the GPU that `gpu.device` names. Else it is `gpus::automatic`: CUDA device 0, else the first GPU that is not NVIDIA's.
- `Gpu::memory_mb` comes from DXGI on Windows, and from the largest device-local Vulkan heap on Linux. Integrated GPUs on Linux have no value.
- `GpuDecoder::best` opens the decoder of the GPU in use:
  - NVDEC on NVIDIA, with Vulkan for ProRes.
  - Direct3D 11 on other GPUs on Windows. VA-API on other GPUs on Linux.
  - VideoToolbox on a Mac.
- `VIDCUT_HWDEC` sets the decoder for tests.
- The player uses that decoder. Exports, proxies, renders, tiles and analyses use `GpuDecoder::own`, a stream or a device of their own on the same GPU.
  - Why: on the player's decoder, their work waits behind playback.
  - A CUDA stream of `GpuDecoder::own` waits for the default stream of its device (`Waits::ForDefault`).
  - Why: on a stream that does not wait, NVDEC's JPEG pictures can be the picture before ([gotchas](../gotchas.md#gpu-drivers)).
- `gpu.acceleration` lets the GPU decode, scale and encode. `gpu.decoding` lets it decode. Both are on by default.
- `GpuDecoder::why_not` names the streams that the CPU decodes.
- The draw path decodes stills and image sequences on the CPU (`Source::open`). Other readers, such as `motion.find`, decode them on the GPU where it can.
- An OpenEXR decodes with the `exr` crate, not with FFmpeg's `exr` decoder ([gotchas](../gotchas.md#ffmpeg-reading-and-decoding)):
  - `VideoDecoder` opens FFmpeg's `rawvideo` decoder in its place. Its `send_packet` turns each file into the planes of that decoder (`openexr::Planes`).
  - The pixel format is the format that the probe gets from FFmpeg's `exr` decoder. Thus the frames and their path stay the same.
  - It takes R, G, B and A, or Y and A, by the names that FFmpeg's decoder takes. It reads the first part at its full size.
  - The data window goes into the display window, at its place from the origin of the display window. The rest of the picture is 0.
  - A file with another pixel format than the stream gives a damaged frame.
  - A frame on the pool (`Standalone`) decodes whole, on one thread (`VideoDecoder::whole_frames`). Why: the pool already decodes one frame on each thread.
  - Other frames, such as a still, a single frame, a thumbnail or an analysis, decompress their blocks as slices with `pool::run`. Why: the caller waits for that one frame.
    - A thread takes the next compressed block from the file, decompresses it and writes its lines into the planes. Thus a thread holds one block at a time, and the picture does not depend on the order of the threads.
    - An uncompressed file does not divide, because its blocks need no work.
    - A block that fails gives a damaged frame, as in one thread.
    - The parallel decompressor of the `exr` crate is not used, because it makes a new thread pool for each frame.
  - `VideoDecoder` gives no mutable access to FFmpeg's decoder. Thus each packet goes through its `send_packet`.
  - The report of the reader names the `exr` codec and FFmpeg's `rawvideo` decoder.
- A stream that the GPU's decoder refuses decodes on the CPU (`VideoReader::open_gpu_or_cpu`).

## Routes

- `route::Place` is where a picture is: `Memory`, or one of the GPU places of `hw::Kind`.
- `route::Facts` holds what the planner knows of a frame:
  - Its place.
  - The draw takes the frames of that place in that layout (`Gpu::gpu_pictures`).
    - Each import has its layout rules in one function, which the import and `gpu_pictures` both use (`nvdec_bytes`, `vulkan_layout`).
    - Why: a frame that the draw cannot import comes down whole. The keeper does not copy it first.
  - The draw reads its layout (`normalize::displayable`).
  - Keeping the frames failed before.
- `route::plan` gives the `Route`. `Route::Kept` wins.

| `Route` | The picture is |
|---|---|
| `Route::Kept` | kept as decoded, for the draw |
| `Route::Whole` | copied down whole |
| `Route::Cpu` | already in memory |

- `export::make::Maker` follows the plan. The viewer, exports, proxies, thumbnails and the AI inputs use it.
- A keep that fails becomes a fact. After that, the frames of that layer come down.

## Each decoder's frames

In the viewer, exports, proxies and thumbnails:

| Decoder | Kept | Read by the draw |
|---|---|---|
| NVDEC (CUDA) | `cuda::keep`: a copy, or as decoded for a draw at once | through a buffer shared with wgpu (`SharedBuffer`) |
| Vulkan | `vulkan::keep`: as decoded | images imported into wgpu |
| VA-API | `vaapi::Keeper`: a copy (`vaCopy`) | DMA-BUFs imported into wgpu |
| Direct3D 11 | `d3d11::Keeper`: a copy in shareable textures | a few shared textures, each imported once (`d3d11::Shared`) |
| VideoToolbox | as decoded | IOSurface planes as Metal textures; AYUV64 as one RGBA texture |

- Exports, proxies and thumbnails draw each frame at once. They take NVDEC's frames as decoded (`Maker::drawing`).
  - They first wait for the stream of the decoder, as the copy does (`wait_for`).
  - Why: the copy packs the pictures that the viewer keeps. A picture that is drawn at once is not kept.
- The viewer imports VA-API pictures only from its own GPU (`player::set_viewer_gpu`). From another GPU, the pictures come down.
  - Why: the viewer cannot import the pictures of another GPU.
- The draw takes NVDEC pictures only when its wgpu device is on CUDA's GPU, as it does for Vulkan pictures. On another GPU, the pictures come down.
  - Why: the buffer that Vulkan shares with CUDA is on one GPU.
- vidcut keeps facts of each VA-API device. `NO_COPY` and `WAYS` are kept by the address of the display. `SIZES` is kept by the device, the layout and the size.
  - Each job opens a new display (`own_decoder`). Thus each list is an `Lru` with a limit.
  - vidcut finds a fact again after it leaves its list.

- A ProRes 4444 or 4444 XQ export on VideoToolbox takes P416. With Export Alpha on, it takes AYUV64, which has the alpha (`gpu_pixel`, [export](export.md#encoding-one-output)).
- A Vulkan picture with an alpha channel has a fourth image. The draw takes it as the alpha plane (`Import::alpha`).
  - The image holds 12-bit values in 16-bit samples. Thus the shader scales them (`ALPHA_OF_16`).
  - A picture with alpha that comes without its fourth image comes down from the GPU.
- A VideoToolbox frame that comes down is mapped, not copied (`hw::to_read`).
- A layer keeps the picture that its planes hold: from memory, from NVDEC, or brought down. A redraw of the same picture copies nothing.
- A Direct3D 11 texture of the viewer keeps the picture that it holds (`D3d11Shared`). A redraw of the same picture does not fill it again.
- A layer that brings its picture down brings down only its own frame (`alone_copied_down`).

The draw:

- The viewer, exports, proxies and thumbnails draw each frame with one shader (`screen::Screen`, `picture.wgsl`).
  - The AI upscalers and the frame interpolation take their RGB input from the same draw (`export::video::Single`).
  - That input stays on the GPU (`Sink::Held`).
- The draw writes an RGB plane as RGBA, or packs float RGB straight from the mix (`direct_held`). `held::Pipes` packs 8-bit, 16-bit and float pixels (`rgb.wgsl`). An RGB frame in memory is packed the same way.
  - Why: a plane of one byte a texel is three times as wide as the picture. A wide picture then goes past the texture size limit of the GPU.
- `held::Pipes` unpacks 16-bit RGB into `Rgba16Unorm` to keep each value exact, and float RGB into `Rgba32Float` (`Depth`). A device without `TEXTURE_FORMAT_16BIT_NORM` takes `Rgba32Float`.
- It mixes the dissolves, the wipes, the composite modes, the placed pictures, the titles and the subtitles.
- `Gpu` packs per-draw uniform data into a circular dynamic-offset ring (`UniformRing`, `RingCursor`, `UNIFORM_RING_BYTES`), and `blur::Pipes` keeps its own ring (`BLUR_RING_BYTES`).
  - A ring wraps to offset 0 once active draws finish (`UniformBatch`) without allocating a new buffer. It grows only when one batch fills it.
  - Bounded `Lru` caches reuse bind groups across draws (`PICTURE_BINDS_KEPT`, `LETTERING_BINDS_KEPT`, `MOVING_BINDS_KEPT`, `STEP_BINDS_KEPT`, `COMPUTE_BINDS_KEPT`, `SHARPEN_BINDS_KEPT`, `VIGNETTE_BINDS_KEPT`, `HELD_BINDS_KEPT`, `LIGHT_BINDS_KEPT`).
- `export::video::Drawer` draws for the export, proxies, thumbnails and the AI inputs.
  - All of them share one wgpu device (`screen::offscreen`). It is on the GPU in use (`gpus::in_use`).
    - Why: the frames of the decoder stay on the GPU only when the draw is on the same GPU.
    - vidcut makes the device at the first draw on that GPU.
    - When wgpu has no adapter on that GPU, the device opens on the adapter that wgpu picks. vidcut prints which.
    - The device needs the features of wgpu that filter and blend 32-bit floats (`MIXING_NEEDS`). Without them, `screen::offscreen` gives an error that names the missing features.
      - Why: the mix is 32-bit floats (`MIXING`). The scaling passes filter it, and the titles and the layers blend into it.
      - wgpu always gives both on Direct3D 12 and Metal. On Vulkan, the driver tells whether it has them.
      - The device of the GUI asks for the same features (`screen::features`).
    - After a change of `gpu.device`, the AI upscalers and the frame interpolation start again on the new device (`start_on_offscreen`).
    - The draw that makes their input starts again on the new device too, with an empty cache of its pictures (`Single::on_offscreen`).
    - A GPU can stop, for example after a reset by Windows. Then wgpu marks the device lost (`Offscreen::watch`).
      - After the loss, `screen::offscreen` gives an error for that device. Thus no new work goes to it.
      - The AI frames fail with that error, and the viewer shows it. The frames without AI play on.
      - Play, seek, step, an export and a frame render make a new device (`screen::retry_lost`).
      - The lost device goes from memory when its last user stops (`Offscreen`, in an `Arc`).
      - After a loss, the next play, seek or step of a player clears its error. It also drops the pictures that a GPU held (`Store::forget_held`). The lost device cannot give them back.
      - Why: the cause can be gone, for example another program that used much of the GPU.
      - After `RETRIES` losses in one minute, vidcut makes no new device until that minute ends. Why: Windows stops the computer after more than five resets in one minute ([gotchas](../gotchas.md#wgpu-and-egui)).
  - The viewer's frame render, the AI upscalers, the frame interpolation and the stabilization analysis use that device too (`compute::Gpu`).
    - A frame render waits with no time limit until the device has drawn its frame (`read_target`).
    - Why: the AI work of the frames that the player makes ahead is on the same queue, before the draw.
  - It opens with all the limits of the GPU. Why: the AI kernels need large buffers and much workgroup memory.
  - It is not the device of the viewer: a submit from another thread can make the viewer's surface fail ([gotchas](../gotchas.md#wgpu-and-egui)).
    - The viewer's device opens with the largest texture, buffer and storage binding of the GPU. Its other limits are the defaults of wgpu.
    - Why: a Sharpen of the colors keeps 12 bytes for each pixel of the frame in one storage buffer ([export](export.md#effects)).
- There, `fs_encode` writes the planes of the encoder ([export](export.md#timeline-colors)).
  - NVENC takes them through memory that Vulkan shares with CUDA (`Shared::out`).
  - VideoToolbox takes them in the IOSurfaces of its own frames (`Sink::Surface`).
  - The other encoders take them from memory (`Sink::Memory`). Exports and proxies queue readback on `vidcut-readback` (`Sink::QueuedMemory`, `screen::filled`).
- The pictures of the AI upscalers and the frame interpolation can stay on the GPU for the viewer (`held::shared`). The viewer must be on the same GPU.
  - The player copies each picture into a pooled buffer that the viewer's device can use too (`SHARED_POOL`, `shared::held_buffer`).
  - The viewer waits for that copy before it draws or reads back (`Held::wait_ready`).
  - The viewer's device draws from that memory and caches imported buffers (`shared::held_on`, `held_imports`). Nothing comes down.
  - On Linux and Windows, the viewer's device imports Vulkan memory. Vulkan on both devices must have the extension for external memory.
  - On macOS, the memory is a Metal buffer. The two wgpu devices are on one Metal device, thus the viewer's device uses the same buffer.
  - A held picture keeps the id of its `Gpu`. Only that `Gpu` draws from its buffer directly (`Held::on`, [gotchas](../gotchas.md#wgpu-and-egui)).
  - The stats panel shows a held picture in GPU memory (`Picture::held`). It tells whether the viewer drew it from GPU memory (`Screen::held_shared`).
  - The player's cache counts these pictures in video memory. When the cache brings one down, it becomes RGB24, RGB48 or RGBAF32LE in memory.
  - Why: each picture went down to memory and up again before the viewer could show it.

Frames that come down:

- CPU encoders take frames in memory.
- The player brings a frame down when the viewer cannot show its kind, when an import fails, or when its pool leaves the budget.
  - After an import or a copy into the shared buffer fails, that layer's frames come down. When a new decoder opens for the layer, the draw tries again (`Decoding`).
  - Why: a failure can be for a short time only, for example when an AI model holds the video memory.
- A picture in memory goes up into the frames of a GPU encoder (`Upload`, `CudaFrames::upload`).
- In the other cases, the player brings the pictures of the AI upscalers and the frame interpolation down (`held::in_memory`).
  - After a share fails, these pictures come down (`held::stop_sharing`). When a clip starts to use an AI model again, the player tries to share again (`held::share_again`).
  - Why: a failure can be for a short time only, for example when an AI model holds the video memory.
  - They go to the viewer as RGB24, RGB48 or RGBAF32LE, with no conversion on the CPU (`Screen::write_rgb`). An RGB24 still goes to the draw as it is too.
- The cut test of a retime brings down a 96×54 luma picture of each frame, not the frame (`held::small_luma`, [export](export.md)).
- The light meter brings SDR pictures down ([the light meter](#the-light-meter)).

## Encoders

| Encoder | GPUs | Codecs |
|---|---|---|
| NVENC | NVIDIA | H.264, HEVC, AV1 |
| VAAPI | Linux, not NVIDIA | H.264, HEVC, AV1, VP9 |
| AMF | Windows, AMD | H.264, HEVC, AV1 |
| QSV | Intel, from memory | H.264, HEVC, AV1; VP9 at a bitrate |
| VideoToolbox | macOS | H.264, HEVC, ProRes |
| Vulkan | any listed GPU | ProRes, for proxies only |

- `encode::detect` test-encodes each encoder, layout and GPU that `encode::probes` lists.
- `export::detected` keeps the results in `encoders.json`, for the FFmpeg versions, the system and the GPUs.
- It tests again when the file lacks a test of `encode::probes`, and on `encoders.list` with `refresh`.
- `encoders.testing` names the process that tests. When that process dies, the next test skips Vulkan.
- Jobs use the encoders of the GPU in use (`Availability::in_use`).

## Upscale

Upscale (`Upscale`) sets the upscaler of a picture that is enlarged.

- `render::upscale_of` gives each piece its upscaler: its own, or the project's (`MediaUpscaler`, `ProjectUpscaler`). Auto is the scaler of macOS on macOS, and AI Fast elsewhere.
- Classic enlarges in the shader of the viewer and the export, with the kernel of the picture's `Sharpness` (`screen::kernel`).
- `layer_size` lets the picture of an AI upscaler grow past its source size.
- The result of an AI upscaler is its own. It is not meant to match the CPU.
- The export's report names each file that Upscale enlarged (`UpscaleNote`, `upscale::named`).
  - An AI upscaler tells this when `ai_picture` gives a picture.
  - Classic has no such step, because the shader enlarges later. Thus `note_classic` applies the rule of `enlarged` to each frame.
  - A file on two tracks has two readers, and each reader tells. The report keeps one entry for the file.

The AI upscalers share one path in the reader:

- `Source::ai_picture` finds the size to make (`upscale::made_size`).
- A picture has a key (`PictureId`). It comes from a run of the upscaler (`Session`, `upscale::Run`), which starts at `upscale::first_frame`.
- A run takes frames in order. It reads them from the reader's queue, or with a second `VideoReader` (`Source::seek_ahead`).
- The run gives each picture once, and keeps the last one for a change of size.
- A picture of AI Fast, AI Slow or the scaler of macOS stays on the GPU as RGB (`held::Held`). The export draws it there (`Layout::Rgb`, `Layout::Rgb48`, `Layout::Rgbaf32`).
- AI Fast, AI Slow and the scaler of macOS take and give 32-bit float RGB in the timeline color space (`upscale_form`).
  - The AI upscalers refuse 8-bit pictures.
  - Why: 32-bit float keeps values outside 0..1 and HDR pictures. In the test of `hdr_check`, AI Fast and AI Slow came nearer to the real frames with 16 bits than with 8 bits.
- The reader drops a run for a frame that the run does not give (`RUN_JUMP`).
- `upscale::report` tells what the upscaler makes now and its last work. The stats panel shows it (`UpscaleStats`).
- Each kept picture tells its own upscaler and sizes (`Origin`, [playback](playback.md#the-engine)).

Refusals:

- The viewer and the export use one rule (`upscale::why_not`) and one message (`upscale::refusal`).
  - Why: a picture that plays in the viewer also exports, and a picture that an export refuses shows the same error in the viewer.
- The rule applies only to a picture that needs enlarging (`ai_sizes`).
  - Why: a picture that needs no enlarging does not go to the upscaler.
- `upscale::check` applies the rule to each layer of the plans before an export starts (`enlarging`). `ai_picture` applies it to each frame.
- The check asks for a model only when a layer needs that model.
- `upscale::unfit` applies the rule to a media at any size. The Inspector and the pool show its result.
- The viewer plays the original of a clip that is unfit, not its proxy (`apply_proxies`).
  - Why: the original gives the size and the colors that the export reads. Thus the viewer takes the same decision as the export.

GPU memory:

- Each AI model has one engine for the whole process. Each upscaler has a static `upscale::Slot`, and the Retime Processes have the `ENGINE` of `interpolate`.
  - The viewer, the exports of the GUI and the background render of the render cache share these engines.
  - Thus the render cache uses the model that the viewer has loaded. It does not load a second copy.
- Each `Source` that uses an AI upscaler holds a `upscale::User`.
- When the last user goes, `upscale::Slot::release` frees the GPU memory of that upscaler.
  - Why: two AI upscalers do not hold memory at the same time.
- An AI upscaler borrows the GPU memory of the viewer's kept pictures (`player::lend_on`, `player::room_on`, `store::Lent`).
  - Why: if they do not fit together, the driver moves GPU memory to main memory, and a picture can take minutes.
- AI Slow also borrows main memory for its caches (`player::lend_memory`, `store::LentMemory`). The kept pictures and the drawings of titles and subtitles give it room.

AI Fast (`nanovsr`):

- NanoVSR 5.4M in WGSL shaders on the shared off-screen device.
- It reads and writes 32-bit float RGB (`Depth::Float`). `PACK` clamps the model input to 0..1, and `last_shader` applies the residual to the 0..1 part of the bilinear base.
- It works in chunks on a fixed grid of the file's frames (`nanovsr::FRAMES`).
- A run continues across chunks and carries the last forward state of each chunk into the next chunk (`Carry`).
  - A seek, a cut or a new run starts from zero.
- `nanovsr::check` refuses sizes that exceed the GPU buffer limit or free GPU memory (`check_fit_for`).
- Its memory plan counts weights, frame buffers, the carry state, tile buffers and all held pictures (`weights_bytes`, `work_bytes`).
- It gives the asked frame first. A thread (`vidcut-upscale-rest`) makes the rest of the chunk.
  - Why: the viewer shows the frame after about half the work.
- Its 3×3 convolutions do most of the work.
  - When the off-screen device has cooperative matrices, `conv3x3_coop_shader` runs them directly on a shared halo tile, and `fusion_coop_shader` runs the 1×1 fusion layer.
  - Those shaders use 16×16 or 8×8 16-bit float tiles with 32-bit float sums.
  - Else it runs Winograd (`wino_shader`) and `conv_shader`. With `SHADER_F16`, `last_shader` reads 16-bit float features directly.
  - `compute::ref_math` (`VIDCUT_GPU_MATH`) turns off 16-bit float shaders and cooperative matrices, and `compute::coop_disabled` (`VIDCUT_GPU_COOP`) turns off cooperative matrices only.
- While the GPU makes a frame, the CPU reads the frame before it. Why: other GPU work fills the waits.

AI Slow (`flashvsr`):

- FlashVSR+ Turbo on the shared off-screen device. A run is a `flashvsr::Stream` with no last frame.
- `flashvsr::check` refuses sizes that do not fit (`run::plan`).
- Its memory plan counts the model, the parameter ring (`Gpu::ring_bytes`), the persistent buffers and the resize tables (`run::persistent`).
- It also counts transient work, the Winograd scratch, the host transfer buffers and all held output pictures (`run::chunk_work`, `run::host_path_bytes`).
- It looks at the stop flag (`cancel::stop`) before each block. Why: a picture that the viewer no longer needs stops soon.
- Its KV caches stay on the GPU while they fit in the room (`run::plan`). Else some stay in main memory between chunks (`Keys::Host`).
  - `Stream::fit` measures the room before each chunk. Why: the encoder takes GPU memory after the plan.
  - Host transfers reuse pre-allocated staging buffers, overlap readback mapping (`Gpu::map_pair`, `Gpu::finish_pair`) with GPU work, and copy in parallel (`compute::copy_bytes`, `Gpu::write_parallel`).
  - The decoder reuses three persistent scratch buffers across each chunk (`Stream::decode`).
- One matrix multiply path runs its linear layers and most convolutions (`gemm::run`).
  - When the off-screen device has cooperative matrices, it runs `coop_source` on 16×16 or 8×8 16-bit float tiles with 32-bit float sums.
  - Else it falls back to `source`. Both paths accept the same packed 16-bit float weights and feature layouts.
- Its block-sparse and cross attention (`kernels::attend`) uses `attend_coop_source` (`AttendCoop`) when cooperative matrices and subgroups fit workgroup memory.
  - Else it runs `attend_half_source` with `SHADER_F16`, or `attend.wgsl` without it. `last_source` generates the final convolution for 16-bit and 32-bit float features.
- After the decoder, a color fix gives each picture the low frequencies of its enlarged input picture (`fix::run`).
  - It is the wavelet color correction of FlashVSR+. That code has it as an option, which is off by default.
  - The blur is linear. Thus the shader blurs only the difference between the two pictures, and adds it to the result.
  - Why: the network shifts the colors and the light of large areas.
- Its ring buffer holds 32-bit float RGB (`TEXEL`) clamped to each bicubic neighborhood (`resize.wgsl`).
  - `space.wgsl` maps `Pq`, `Hlg` and `DaVinciWideGamut` inputs into an SDR-like 0..1 range before `unshuffle` and `decinput`.
  - `fix_packed.wgsl` runs the wavelet fix in that model space and adds out-of-range float values back.
  - For HDR and wide-gamut spaces, it also matches the low-frequency linear light to the source.

The scaler of macOS (`macos`):

- It is a `VTFrameProcessor` session with a `VTSuperResolutionScalerConfiguration`, on macOS 26 and later.
- Its own buffers are RGhA (`HALF`, [gotchas](../gotchas.md#operating-systems-and-libraries)). Their IOSurfaces are also textures of the off-screen device (`surface::imported`).
- It runs on the shared off-screen device (`compute::Gpu`). The GPU starts before the session. Thus a GPU that fails leaves no session open.
- It takes the 32-bit float RGB picture on the GPU (`Run::push`). A shader writes it into an RGhA buffer, clamped to 0..1 (`surface::fill`).
- After the scaler, the color fix of AI Slow runs on these buffers on the GPU, with no copy (`fix::on_buffers`).
  - The two upscalers use one shader for the fix. It reads packed buffers for AI Slow and textures for the scaler (`fix::Pictures`).
- A Lanczos filter then makes the picture at the size that it shows at, as 32-bit float RGB (`fix_rest.wgsl`).
  - Why Lanczos: it keeps more detail than a bilinear filter when it makes a picture smaller.
  - It adds the part outside 0..1 of the bilinear-scaled source, as AI Fast does.
  - The color fix and the Lanczos filter run in one submission.
- It takes pictures up to `macos::MOST`.
- `macos::needed` and `macos::get_ready` let macOS download its models.
- It enlarges only by the factors of macOS (`upscale::made_size`).
  - Why: a picture of 4 times the source fills the cache of the viewer.
- vidcut puts no color labels on its buffers. Why: with labels, it makes less detail.
- AI Fast and AI Slow are off on macOS (`upscale::off_here`).
  - Why: macOS has its own AI scaler. Auto takes it there, so a project moves between systems ([X13](../deviations.md#x13-upscale-is-on-or-off-with-ai-by-default)).

## Frame interpolation

`interpolate` makes the frames of Retime Process and of Smooth Cut ([export](export.md#which-source-frame), [deviation X15](../deviations.md#x15-slow-motion-uses-ai-by-default)).

- `interpolate::between` takes two RGB pictures on the GPU and a weight. It gives an RGB picture on the GPU.
- The pictures are 32-bit float RGB in the timeline color space (`Form`, `Depth`). The kernels read and write 32-bit float pixels (`Ops`).
  - Flow and mask layers clamp their input to 0..1, then warp and blend the full-range float pixels (`Ops::predict`). EMA-VFI refines the 0..1 part and adds the out-of-range part on top (`PREDICT`).
- It runs on the shared off-screen device (`compute::Gpu`), with the GPU layers of vidcut ([GPU layers](#gpu-layers)).
  - Its kernels and memory go when the last `interpolate::User` goes.
- The last pair stays on the GPU with its features. Why: the frames between one pair share them.
- AI Fast is RIFE 4.25 (`rife`). AI Slow is EMA-VFI (`ema`). Frame Blend mixes on the same device (`Ops::combine`).
- RIFE 4.25 and EMA-VFI plan their work buffers in a pool (`ops::arena`). EMA-VFI also refines in bands of rows (`ema::Pair`).
- On a device with `SHADER_F16`, RIFE 4.25 and EMA-VFI keep their features and internal layers as 16-bit floats (`tensor_half`, `Carve::half_view`).
  - Their weights are 16-bit floats too (`ops::conv_f16`, `ops::deconv_f16`). A layer keeps no second copy in 32-bit floats.
  - The pictures, the warped pictures, the `Flow`, the mask and the made frame stay 32-bit floats. Thus values outside 0..1 keep their full range.
  - Why: 16-bit features need half the GPU memory, and the cooperative matrices take 16-bit inputs.
  - When `VIDCUT_GPU_MATH` is `ref`, or without `SHADER_F16`, all their buffers and weights are 32-bit floats.
- RIFE 4.25 pads narrow block inputs (`remap_weights`), fuses its feature upsample (`deconv_as_conv3x3`), and combines pack, warp and blend passes (`pack_source`, `step_source`, `FINAL`).
- EMA-VFI pads layers with too few channels with zero weights (`pad_weights`). Thus nearly all of its multiplies run on the cooperative matrices.
- `interpolate` keeps its bind groups between frames (`Gpu::flush_keep`). `Ops::load_turned` uses `Gpu::dispatch_once` so external pictures do not stay cached.
- One copy of the two pictures stays on the GPU, as they come (`Pair`). The flipped turn reads it through `Ops::copy_turned` and `Ops::warp_at_turned`.
- The weights come from the authors' PyTorch files (`weights::Torch`).

On macOS (`interpolate::macos`):

- The frame rate conversion of macOS makes the frame, in a `VTFrameProcessor` session.
- A second session makes the optical flow of each pair (`VTOpticalFlowConfiguration`). The conversion and a shader use that flow.
  - Every pair goes through both sessions, also a pair with no values outside 0..1. The conversion uses that flow and makes no flow of its own. Thus the flow session adds only a small part of the time.
  - `Session` owns both sessions. `Flow` holds the flow session and its buffers.
- It runs on the shared off-screen device (`compute::Gpu`). The GPU starts before the sessions.
  - A session ends when a later step fails (`Started`). Thus an error leaves no session open.
- It takes the two 32-bit float RGB pictures on the GPU, as the other processes do. A shader writes each one into an RGhA buffer, clamped to 0..1 (`surface::fill`).
- Its buffers are RGhA when both sessions list RGhA (`HALF_FIRST`). Thus 16-bit and HDR pictures keep their depth ([gotchas](../gotchas.md#operating-systems-and-libraries)).
  - When they list only BGRA or NV12, a pixel transfer converts each RGhA buffer to that format, and the made frame back (`Halves`).
- The flow buffers have the format and the size that the flow session asks for (`flow_buffers`).
- A shader makes the result 32-bit float RGB (`rest.wgsl`). It adds the parts outside 0..1 of the two pictures to the made picture.
  - It moves each part along the flow to the position of the frame. The flow at each pixel of the frame gives the way back to each picture.
  - The documents of macOS do not give the unit of a flow value. vidcut reads it as a count of pixels of the flow buffer.
  - Thus the shader scales each vector by the size of the frame over the size of the flow buffer. A diagnostic line of a check gives the flow ([tools](../tools.md)).
  - It mixes the two parts. Each part has the weight of its distance in time.
  - A part gets a lower weight where its picture, clamped to 0..1, differs from the made picture. Thus where one picture hides a place, the other picture gives the value.
  - A value outside 0..1 that moves more than its own width can stay clamped to 0..1 in the made frame. Why: the flow at its new place does not point to it.
- The next frame between the same pair uses the pair and the flow that the session has (`SequentialReferencesUnchanged`).

`interpolate::report` tells the last frame that a process made. The stats panel shows it (`RetimeStats`).

Each kept picture tells its own process, source frames and position (`Origin`, [playback](playback.md#the-engine)).

## GPU layers

`compute::ops` holds the layers of the neural networks that run in the shaders of vidcut. Its modules split `Profile` detection, `conv` kernels and `elem` ops.

They run the frame interpolation, the slow face model, the model of people and vehicles ([analysis](analysis.md#subjects)), Auto Color (`auto_color::balance`, [export](export.md)) and the Magic Mask ([analysis](analysis.md#subject-masks)).

- A `View` is a part of a buffer of 32-bit floats, or of 16-bit floats when its `half` is set. The channels of a pixel are next to each other.
- `Ops::conv` is a convolution as a matrix multiply. The bias, a residual and the activation are in the same pass.
  - A `Res` adds the residual before the activation or after it. A ResNet block adds it before. A YOLOX bottleneck adds it after.
  - With `Kernels::with_half` on a `Profile` with `EXPERIMENTAL_COOPERATIVE_MATRIX`, convolutions with 16-bit weights run on cooperative matrices (`conv_coop_source`).
    - The tiles are `CoopTile` 16×16 or 8×8, as the device gives.
    - A 1×1 convolution needs a multiple of 4 channels.
    - Other convolutions, pixel-shuffled layers and `Ops::deconv` need a multiple of one 16×16 tile or two tiles of input channels. They read the input as an implicit matrix, one tap at a time.
    - Layers with fewer output channels use narrower tiles. Why: wide tiles leave most of their columns empty.
    - They read and write 16-bit or 32-bit floats, and keep 32-bit float sums.
  - The Magic Mask, RIFE 4.25, EMA-VFI, YOLOX-S, RetinaFace and UNISAL use `ops::conv_f16` with 16-bit feature maps when `Gpu::f16` is true.
  - Other models keep 32-bit floats (`ops::conv`).
  - When `VIDCUT_GPU_COOP` is `0`, the cooperative matrices are off. Then the 16-bit layers run in `CONV4` and `CONV`, with 16-bit loads.
  - `CONV4` loads four channels at a time. `Ops::conv` uses it when the input has a multiple of 16 channels and the output a multiple of 4.
  - Each `View` of a `CONV4` pass starts on a multiple of 4 floats, with a multiple of 4 floats for each pixel. Other convolutions use `CONV`.
- `ops::layer_f16` makes a `Layer` from the weights of a convolution.
  - A 3×3 convolution with a stride of 1 and a padding of 1 is a `Layer::Wino`, Winograd F(4×4, 3×3). Other convolutions are a `Layer::Plain`.
  - `Ops::wino` has three passes: the input transform (`wino_in_source`), 36 matrix multiplies in one dispatch, and the output transform (`wino_out_source`).
  - With 16-bit weights and cooperative matrices, the 36 multiplies run in `wino_gemm_coop_source` (`CoopTile::for_wino`), with 32-bit float sums.
  - Without cooperative matrices, 16-bit Winograd multiplies run in `wino_gemm_f16_source`. 32-bit layers use `WINO_GEMM`.
  - The transforms use 4-value vectors (`wino_in4_source`, `wino_out4_source`) when channels and views align to 4.
  - The output transform also adds the bias and a residual, and applies the activation.
  - Why: Winograd F(4×4, 3×3) does a quarter of the multiplies of a direct convolution. The transforms read and write more memory.
  - The caller gives the two work buffers between the passes. The first holds 16-bit transformed inputs when `Gpu::f16` is true, and the second keeps 32-bit products.
- `Ops::pool` keeps the largest value of each window. `Ops::nearest` enlarges with the nearest pixel. `Ops::resize` uses a bilinear filter. `Ops::add` sums two tensors.
- An `Act` is the activation of a layer: none, leaky ReLU, PReLU, SiLU, GELU or sigmoid.
- `ops::arena` plans the work buffers of a network. It refuses a buffer that is larger than the GPU takes.
- `Ops::norm` normalizes across channels. It uses `NORM_SUBGROUP` when the device has `SUBGROUP`.
- `Ops::copy`, `Ops::add`, `Ops::combine`, `Ops::pool`, `Ops::nearest`, `Ops::resize`, `Ops::norm`, `Ops::windows`, `Ops::warp` and `Ops::dwconv` read 4-value vectors when aligned to 4.
  - `Ops::warp` also runs one thread a pixel for 3-channel float RGB pictures (`WARP3`).
- `Ops::attend` of EMA-VFI gives each query four threads and an online softmax (`attend_fast_source`).
  - Each thread reads a quarter of the channels as 4-value vectors.
  - The four threads add their parts with subgroup shuffles when the device has `SUBGROUP`. Else they add them in workgroup memory.
- `Kernels` compiles core shaders at start and specialized variants in fixed slots on first use. Each device must have the workgroup memory of `ops::SHARED`.
  - Cooperative-matrix convolutions require `conv_coop_shared` bytes of workgroup memory, and turn off below it.
- `compute::Gpu` caches bind groups in an `Lru` of `GROUPS_KEPT` entries. `Gpu::flush` clears it, while `Gpu::flush_keep` keeps it until `Gpu::clear_groups`.
- A layer never reads and writes one buffer in one pass. Why: wgpu refuses a buffer that is bound as read-only and as writable in one dispatch.
- `Ops::conv_shuffled` runs a convolution and a pixel shuffle in one pass. RIFE 4.25 uses it.
- `Ops::deconv_res` runs a transposed convolution with a stride of 2 and a residual. The Magic Mask uses it.
- On a device with `SHADER_F16`, the Magic Mask keeps its activations, work buffers and `Bank` in 16-bit floats (`tensor_half`).
  - Its input picture, mask logits, scores and object pointers stay 32-bit floats.
  - When `VIDCUT_GPU_MATH` is `ref`, or without `SHADER_F16`, all of its buffers and weights are 32-bit floats.
- `kernels::attend` gives attention in one pass. All attention blocks of the Magic Mask use it.
  - Both 16-bit kernels read and write 4-value vectors (`vec4<f32>` or `vec4<f16>`), so each `Rows` view starts and steps in multiples of 4.
  - When the device has cooperative matrices (`flash_coop_fits`), it runs `flash_coop_source`. An 8×8 tile also requires `COOP8_MIN_KEYS` or more keys and a supported head width (`flash_coop8_layout`).
  - For wide heads on 16×16 tiles, `flash_coop16_layout` uses 32-row query tiles (`flash_coop_bq`) so all query channels stay in workgroup memory.
  - Else, when the device has 16-bit float shaders (`flash_fits`), it runs `flash_source` in 16-bit float workgroup memory.
  - Else it runs `attend_source` for the windowed and pooled blocks and the mask decoder.
  - In `attend_source`, a workgroup takes 64 queries of one window and head, or 16 queries when there are fewer than 64.
  - Four threads share each query. Each thread scores 4 keys of a block of 16 and adds up a quarter of the channels of the values.
  - The keys and the values of each block go through workgroup memory.
  - The softmax is online: the four threads of a query keep its running maximum and its running sum.
  - Each thread writes only whole `vec4<f32>` elements of workgroup memory. The four threads of a query exchange numbers through an array of `f32`.
  - Why: WGSL lets a write of one component of a vector change the whole vector. Then two threads that write one vector can lose a write.
  - `Net::load` checks that the heads of the image encoder fit the kernel (`kernels::attend_fits`): a multiple of 4 channels, within `ops::SHARED`.
  - Memory attention rotates queries and keys in place with `kernels::rope`, then runs `kernels::attend` or `kernels::attend_split`.
  - On 16×16 tiles with `SPLIT_MIN_KEYS` or more keys, `kernels::attend_split` splits keys into `FlashSplit` scratch buffers across workgroups and reduces them in `FLASH_SPLIT_COMBINE`.
  - `mask::kernels::Kernels` caches its compiled pipelines in `OnceLock` slots by head width and data type.
- Without 16-bit float shaders (`SHADER_F16`), the global blocks and the memory attention fall back to `kernels::attend_gemm`.
  - It gives attention as two `CONV4` passes with a `SOFTMAX` pass between them.
  - The keys, turned by `TRANSPOSE`, are the weights of the first pass. The values are the weights of the second pass.
- The kernels run only on a GPU (`mask::gpu_checked`, [analysis](analysis.md#subject-masks)).

## Deinterlacing and HDR

The viewer, the exports and the AI stages deinterlace in the draw, after the conversion ([spec §13](../spec/order-of-operations.md#13-order-of-operations-pp-287296-3407)):

- Their readers keep the fields (`VideoReader::keep_fields`). An interlaced frame goes to the draw with the frames before and after it (`Woven`).
- `fs_convert` converts each of the three frames. It reads the chroma of 4:2:0 in the rows of the same field.
- `fs_bwdif` makes the rows of the second field by the method of `bwdif`, from the three converted frames. It keeps the first field.
  - A frame with no frame before it, as after a seek to a keyframe, takes only the rows of its own field.
  - A frame with no frame after it takes itself in the place of that frame. FFmpeg's `bwdif` does the same.
  - With `Woven.second`, `fs_bwdif` keeps the second field. It then uses the frames at it and after it, as `bwdif` does for a second field.
  - For the second field, the two ends change places, as in the field mode of `bwdif`:
    - With no frame after it, it takes only the rows of its own field.
    - With no frame before it, it takes itself in the place of that frame.
  - An export with `RenderPlan.fields` sets it in the later half of each source frame (`VideoPiece::late_half`).
  - Each row that `fs_bwdif` makes stays in the code range of the source, as `bwdif` clips its samples.
    - `uncoded` takes the value back through the matrix of the conversion. `in_codes` clamps it to the codes of the source, and `coded` converts it again.
    - The top code is in `gamut0.w` of the parameters.
    - A conversion after the matrix, as for HDR or a LUT, is not undone. There the clamp only limits the overshoot.
- After a seek, the reader keeps the last frame that it drops before the target (`VideoReader::take_skipped`). That frame is the frame before.
- The AI upscalers get each interlaced frame one frame late, with the frame after it (`Source::feed`).
- Thus the frames of every decoder stay on the GPU. Why: FFmpeg's GPU deinterlacers fail the check below ([gotchas](../gotchas.md)).

The other readers (thumbnails, measurements and proxies) deinterlace before the conversion, with the filters of FFmpeg:

- CUDA frames use `bwdif_cuda`, and Vulkan frames use `bwdif_vulkan`.
  - `hw::deinterlace` first checks that the filter gives the frames of `bwdif`. Else the frames come down for `bwdif`.
- `route::Facts::deinterlacing` gives the facts of a frame for the deinterlacer, and `route::plan` gives its route:
  - `Route::Kept`: the GPU filter deinterlaces the frame.
  - `Route::Whole`: the frame comes down for `bwdif`.
  - `Route::Cpu`: `bwdif` deinterlaces the frame in memory.
  - A GPU filter that does not build becomes a fact. After that, the frames come down.
- The shader of the draw converts each picture into the timeline color space (`color::shader_colors`).
- `fs_encode` converts the timeline color space into the color space of the output.

## The light meter

- An HDR export measures the light of its pictures for HDR10+ and MaxCLL ([export](export.md)).
- The GPU measures HDR pictures that stay on the GPU (`screen::light::Meter`). It uses the shared off-screen device (`screen::offscreen`).
  - It takes NV12 and P010 pictures of the kinds that the draw imports (`Gpu::gpu_pictures`).
  - The measurement before an export uses it (`Lights::analysis`).
  - The meter in the export uses it too, for a file with no measured light (`light::Meter`).
- The GPU gives the values of the CPU, bit for bit. Thus the GPU does no color math.
  - Why: f32 on the GPU does not round as f64 on the CPU. Some codes then give a different light.
- The shader (`light.wgsl`) gives only codes:
  - `peak`: for each Cr code, the highest luma code with it. The same for each Cb code.
  - `peak`: for each luma code, the Cb and Cr pair that gives the most green.
  - The CPU ranks all the Cb and Cr pairs by their green once (`light::ranks`).
  - The ranks stay in a `ByBytes` with a fixed limit (`RANKS_BYTES`). Why: each new color reading makes one more table.
  - The luma of each 2×2 block is its highest luma, as on the CPU.
  - `sample`: the luma and chroma codes of each point of the sample grid.
- Then the CPU computes the light of these codes, with the code that measures frames in memory (`Spread`).
- The CPU measures SDR pictures, other layouts and pictures in memory.
  - Why: the matrix of an SDR picture to BT.2020 mixes the three channels. Thus the highest code of each channel does not give the peak.
  - The output frames of an export with a grade or a LUT come back to memory. Thus the CPU measures them (`light::made_level`).
  - It measures RGB and gray of more than 8 bits as RGB (`measure_rgb`). Why: the conversion to YUV makes these pictures too bright ([gotchas](../gotchas.md#ffmpeg-filters-and-colors)).
  - It measures a float picture with its values above 1 and below 0 (`Planar`, `float_light`).
  - Why: the draw converts an SDR picture into an HDR timeline with no limit at 1 (`rgb` in `picture.wgsl`). Thus a value above 1 gives more light than SDR white.
- After an error on the GPU, the CPU measures the rest of the file. vidcut prints the error.
  - A picture that the meter's import or copy brings down is such an error. Why: the GPU meter then copies it down, up and back. The CPU meter only copies it down.
- `VIDCUT_DEBUG` tells whether the GPU or the CPU measures.

## The scopes

The Waveform, the Parade, the Vectorscope, the Histogram and the CIE Chromaticity scope show the picture that the viewer draws ([spec §4.5](../spec/viewer.md#45-other-viewer-features)).

What they read:

- `Screen::scopes` reads the canvas of the last `Screen::draw`. That is the mix after the timeline grade, the subtitles and the output LUT, in the timeline color space, before `fs_screen`.
- While a scope is on, `Screen::scoping` makes the canvas `Wide`, also for one SDR layer.
  - Why: an 8-bit canvas loses the values above 1 and below 0, and the steps between the 10-bit levels.
  - `fs_screen` only clips an SDR canvas. Thus the picture on the screen stays the same, but for rounding.
- The scopes show the grade of each clip and the timeline grade, because both run before the scopes read the canvas ([export](export.md#the-grade)).
- The source viewer has no timeline color space. There, the scopes read SDR values.

How the GPU makes one scope (`scope.wgsl`, `Plots::paint`):

- A compute pass adds one to a counter for each pixel of the canvas (`hits`). There is one entry point for each `Scope`: `waveform`, `parade`, `vectorscope`, `histogram` and `chromaticity`.
  - `color_at` reads the canvas, with a five-tap horizontal low-pass filter when `low_pass` is on. `raw_color_at` reads the unfiltered pixel for `Extents`.
  - `waveform` reads its mode from `WaveformMode`. RGB mode uses three planes, colorized Y and CbCr use four planes (`add_color`), and monochrome Y and CbCr use one plane (`planes`).
  - `parade` puts three or four sections side by side (`sections`). `ParadeMode` gives the value of each section (`parade_value`).
  - `record_extent` records unfiltered per-column min and max rows for Waveform and Parade (`extent_hit`). Vectorscope records unfiltered radial peaks in 360 sectors (`on_vectorscope_extent`).
  - A color difference of zero is at the middle of the scale (`shown_difference`).
  - A change of `hits_words` (planes or extents storage) makes the `Plot` again.
  - `vectorscope` filters pixels by `in_tone` (`VectorscopeTone`, `vectorscope_low`, `vectorscope_high`) and colors points by hue in `vectorscope_tint`.
  - `histogram` adds one to the bin of each band (`band_value`). A bin is one column of the scope. Its scale lines are columns.
  - `chromaticity` makes each pixel linear (`linear`) and converts it to XYZ with the primaries of the timeline (`timeline_to_xyz`). It adds one at the place of its chromaticity (`chart_place`, scaled by `chart_window`).
  - `linear` uses `decode` of `transfer.wgsl`. The picture shader and the scope shader both start with that file. Thus there is one copy of the curves.
  - The render pass paints each place of the chart in the color of its chromaticity (`chart_color`).
  - `curve_points` gives the horseshoe (`LOCUS`), the black body locus (`PLANCK`), the primary gamut and `wave_ticks`. It also appends any comparison gamut from `gamut_primaries`.
  - The two tables come from the CIE 1931 2-degree observer. `wave_ticks` adds a tick outside the horseshoe each 10 nm.
  - `chart_line` paints these lines, with the comparison gamut and its white point in `ADD_GAMUT_COLOR`. `on_chart_grid` paints the grid and the ticks of the axes when `chromaticity_show_graticule` is on.
  - `chart_marks` gives the labels of the axes, the primary gamut block (`TEXT_COLOR`) and any comparison gamut label and block (`ADD_GAMUT_COLOR`).
- A render pass then paints the counters into a `Target` of the scope's own size (`fs`).
  - `trace_gain` scales trace intensity and Histogram bar height from each scope's slider (centered at 0.5). The brightness is the square root of the scaled count.
  - The lines of the graticule scale `GRID_COLOR` by each scope's graticule slider (`scaled_color`). The parameters carry `grid`, so that labels and lines use one value.
  - The labels of the scales use `SCALE_COLOR`, scaled by the scope's graticule slider.
  - One column of a scope can take more columns of the canvas than the next one. `evened` scales each count for that. Thus the trace has no stripes.
  - The pass adds the lines of the scale.
- Each size is clamped from `SMALLEST` to `LARGEST`.
- One draw of the canvas gives one run of each scope. A scope that has the current draw does no work (`Plot`).

The scales (`marks`):

- `luma_of` takes the weights of the luma from `timeline_shader`. They are BT.2020 in Rec.2020 SDR, HDR PQ and HDR HLG, and BT.709 in SDR, P3 and DaVinci Wide Gamut.
- The Waveform and the Parade have the same room above and below the full range (`LOW`, `HIGH`). Thus a value out of range still shows.
- The marks come from `ScopeScale` (`levels`): 10-bit codes, 12-bit codes, percent, millivolts or nits. Each scale spans the full range.
- The nits go through `pq_code` on every timeline (`HDR_NITS`).
- The HDR scale also has dashed lines with no label (`dashed`). The shader draws a row from index `how.z` on as a dashed line.
- With `video_levels`, the Waveform and the Parade move each value to the 10-bit codes from 64 to 940 (`shown` in `scope.wgsl`).
  - The marks of 10-bit and 12-bit stay. The marks of the other scales move the same way (`on_scale`).
  - A scope shows only the marks inside its range (`in_range`). The Histogram spans 0 to 1, the Waveform and the Parade `LOW` to `HIGH`.
- A change of the scale or of `video_levels` draws each `Plot` again. `Plots::paint` takes the whole `Scopes`.
- The Vectorscope has Cb across and Cr up, with a circle, crossing lines and a box at each 75 percent color bar.
- With `skin_tone`, the Vectorscope also has a line from the center to the circle at `SKIN_DEGREES` (`on_skin`).

A scope that is off:

- `Screen::scopes` with an empty list drops each `Plot` and returns at once. There is no pass and no readback.
- The pipelines (`Pipes`) are made at the first use. A viewer with no scope never makes them.
- `Screen::scoping` turned off lets the next draw drop `Wide`, as before the scope was on.

## The node thumbnails

Each corrector in the Node Editor shows the picture at its output ([spec §8.21](../spec/color-nodes.md#821-color-page-nodes-pp-33853399-34093415)). The viewer thread draws these thumbnails with the frame in the viewer.

What they read:

- `Screen::set_shots` takes the wish of the page (`ShotsWanted`): the clip or the timeline, the height and `refresh`.
- For a clip, `clip_shot` takes the converted texture of its slot. That is the whole picture before the place in the frame, in its stored orientation.
- For the timeline grade, the source is the canvas before the timeline grade and the output LUT.
- The thumbnails thus get no Sizing and no output LUT, as the spec says.

How the GPU makes them (`shots::Shots::draw`):

- `fs_shot` shrinks the source into a box of `SHOT_ASPECT`. Each pixel is a mean of a grid of reads, up to `SHOT_TAPS` across.
  - The picture fits inside the box, at the middle. The bars at its sides, or above and below it, are black.
  - The height comes from the page, from `SMALLEST` to `LARGEST`.
- `Graded::tapped` makes the passes of the grade with a `Tap` for each corrector. `Graded::tapped_with_hist` also records a `hist_tap` for `CurveHistWanted`. `tapped_into` runs them on the small picture.
- `Screen::set_curve_hist` asks `Shots` to copy the node input or output register and bin it into `CurveHistogramBins` (`bin_curve_histogram`).
- At each tap, `tap_into` fills a scratch texture with `THUMBNAIL_GRAY`. A `Layer` pass in Normal with the key of the node puts the output of the node over it.
  - The mix uses the float values. `fs_screen` clips them to 0..1 when it makes the shown texture.
- Each tap copies its result to its cell of one atlas, with eight cells in a row. The atlas is `Wide` with no HDR, so that `fs_screen` adds no curve.
- `ShotsShown` gives the atlas and the cell of each node to the GUI. A new atlas gets a new generation.

When they draw:

- A draw makes them again when the frame, the grade or the wish changes (`Shots::stale`).
- With `refresh` false, the last thumbnails stay while the source and the height stay (`Shots::takes`).
- With no wish, the draw drops the textures (`Shots::settle`).
- The cost is about one small pass for each grade pass and three for each corrector, at the size of a thumbnail.

## The pipelines

- `Gpu::new` makes the pipelines of the draw.
- The other pipelines are made at their first use:
  - The writes for the encoders (`Gpu::encoders`).
  - The effects, the windows and the grades (`Gpu::blur`).
  - The LUTs, the light meter, the scopes, the vignette and the sharpening.
- Why: a window that does not export and shows no effect does not make them. Thus it shows sooner.
- The GUI has one `Gpu` for the viewer and the cells. The viewer thread makes it ([playback](playback.md#the-viewer-thread)).

## Why

- The GPU goes first wherever it gives correct results (AGENTS.md rule 9).
- `GpuDecoder::why_not` names the GPUs that give wrong results:
  - AMD's Direct3D 11 and VideoToolbox go wrong after a seek into H.264 with open GOPs.
  - vidcut trusts Vulkan on NVIDIA only.
- vidcut checks GPU deinterlacers against test pictures first.
- A GPU step that fails leaves its file to the CPU.

## Code

- `crates/vidcut-av/src/gpus.rs`
- `crates/vidcut-av/src/hw/`
- `crates/vidcut-av/src/cuda/`
- `crates/vidcut-av/src/screen/`
- `crates/vidcut-av/src/metal.rs`
- `crates/vidcut-av/src/surface.rs`
- `crates/vidcut-av/src/upscale/`
- `crates/vidcut-av/src/interpolate/`
- `crates/vidcut-av/src/route.rs`
- `crates/vidcut-av/src/decode.rs`
- `crates/vidcut-av/src/color.rs`
- `crates/vidcut-av/src/light.rs`
- `crates/vidcut-av/src/export/make.rs`
- `crates/vidcut-av/src/export/encode.rs`
