# Analysis

- The automatic tools (`edit.ripple_delete_silence`, `edit.detect_scene_cuts`, `motion.find`) and the measurements (`analyze.silence`, `analyze.scenes`, `analyze.black`, `analyze.loudness`, `analyze.ducking`, `timeline.boring`) split in two: vidcut-av measures media, and vidcut-core decides.
- A measurement decodes whole streams. Thus the results are cached by the `Origin` of the file. `motion.find` decodes only the range that its clip shows ([subjects](#subjects)).
- A GUI measures on a job thread before it edits.

```mermaid
flowchart TD
  req["edit.ripple_delete_silence"] --> dispatch["Live::dispatch<br>vidcut-session"]
  dispatch -- "Live::measuring: media, streams" --> measure["Step::Measure<br>vidcut-measure, Work::Job"]
  measure --> levels["AvEnv::audio_levels<br>memo, disk, or measure"]
  levels -- "miss" --> av["vidcut_av::analysis::audio_levels"]
  av -- "stamped with the Origin" --> disk["analysis folder<br>in the cache dir"]
  levels -- "Msg::Measured" --> edit["Live::edit<br>Editor::apply"]
  edit -- "Env::audio_levels: memo hit" --> decide["analysis::silent_parts"]
  decide -- "frame ranges" --> ops["ops::remove_parts"]
```

## Measure, then decide

- vidcut-core reaches media only through the `Env` trait. `AvEnv` implements it on vidcut-av. Tests use `FakeEnv`.
- A decision is a plain function of a measurement, a span and the settings.

| Request | Measurement (`Env`) | Decision (`analysis`) |
|---|---|---|
| `edit.ripple_delete_silence`, `analyze.silence` | `Env::audio_levels`: peaks of one audio stream; with `detect: speech`, `Env::voice_activity`: its speech probabilities | `analysis::silent_parts`, or `analysis::non_speech_parts`; the edit then calls `ops::remove_parts` |
| `edit.detect_scene_cuts`, `analyze.scenes` | `Env::picture_stats`: the smaller of each frame's difference from the last and the change in that difference; the first frame scores 0 | `analysis::scene_cuts`; the edit then calls `ops::split_clip` |
| `analyze.black` | `Env::picture_stats`: each frame's black share | `analysis::black_parts` |
| `analyze.loudness` | `Env::loudness` of the flattened timeline: `analysis::tracks_loudness` runs `loudness::Meter` over the mix | none |
| `analyze.ducking` | `Env::audio_levels` of the sources of the ducking; with `detect: speech`, also `Env::voice_activity`; with `detect: level`, also `Env::fine_audio_levels` | `duck::graph`: `Heard::peak` and `Dip::gain_db` at each point |
| `clip.normalize` | `Env::loudness` of each sound clip alone (`render::sound_alone`), without its volume keyframes. A picture clip gives its linked sound clips (`linked::sounds`) | `normalize::gains`; the edit then sets each `gain_db`, or moves all the keyframes of a clip (`ClipAudio::raise`) |
| `timeline.boring` | none: clip lengths | `analysis::boring` |
| `motion.find` | `Env::subjects`: the boxes of one kind of thing on each picture that the clip shows, each with a score | `motion::joined`; the edit then calls `ops::motion::found` |
| `motion.track` | `Env::tracked`: the box of one thing on each picture of the track, with a score | `motion::followed`; the edit then calls `ops::motion::tracked` |
| `picture.stabilize` | `Env::shake`: the motion of the camera from each frame of the clip to the next | `stabilize::steadied`; the edit then calls `ops::picture::stabilized` |
| `picture.analyze_lens` | `Env::lens_distortion`: radial lens distortion of one frame (`lens::measure`) | `ops::picture::lens_analyzed` |
| `picture.reframe` | `Env::subjects` of the subject, or `Env::tracked` of the box | `reframe::moved`; the edit then calls `ops::picture::reframed` |
| `multicam.smart_switch` | `Env::smart_switch_envelope` of each angle's audio (`smart_switch::angle_activity`), and `Env::subjects` for `Subject::Face` unless `audio_only` | `ops::smart_switch::solve`; `ops::smart_switch::apply` heals contiguous through-edits and splits with `ops::split_clip` |

- Given `parts`, `edit.ripple_delete_silence` measures nothing. It checks that each part is inside its clip and apart from the other parts, and cuts them.

## Speech

- Ripple Delete Silence with `detect: speech` cuts what is not speech.
- A picture clip in `edit.ripple_delete_silence` and `analyze.silence` gives its linked sound clips (`linked::sounds`). `ops::remove_parts` cuts each clip of the link group.
- `transcribe::voice_activity` mixes one audio stream into one channel at 16 kHz through `AudioMix`, as transcription listens (`listen`). It feeds the mix to Silero VAD on the CPU.
- `VoiceActivity` keeps the speech probability of each frame of the VAD.
- `analysis::non_speech` finds the speech in the frames that the clip covers, by the rule of Silero that transcribe.cpp ports:
  - Speech starts at a frame at or above the threshold.
  - Speech ends at a frame well below the threshold, when no frame reaches the threshold again within Minimum.
  - Speech no longer than Shortest Speech does not count.
- What is between the speech is cut, less Pre Head and Post Tail, as for silence (`analysis::silent_parts`).
- Ducking by speech uses the same probabilities. `analysis::speech_frames` gives the speech of a source clip in timeline frames, by the defaults of Silero (`retime::SPEECH`, `retime::SHORTEST_SPEECH`, `retime::SHORTEST_PAUSE`).
- Ducking by level uses the levels. `analysis::loud_frames` gives where the peak of a clip, with its gains, reaches the threshold ([export](export.md#sound)).
- `keyframes::Gain` gives the gain of a clip with volume keyframes at each level. Silence, ducking and the quiet edges of `edit.ripple_delete_words` use it ([spec D84](../spec/audio.md#decisions)).

**Why** probabilities, not the segments of transcribe.cpp: the segments depend on the threshold and the lengths. Thus each change in the dialog would run the VAD over the whole file again. The probabilities are measured once and cached, and each change is decided again at once.

## Loudness

- `loudness::Meter` measures loudness by ITU-R BS.1770-4. The live meter and `analyze.loudness` use it ([playback](playback.md#sound)).
  - Why one measurement: the meter, `analyze.loudness`, `clip.normalize` and the loudness of an export then agree.
- Each channel goes through the K-weighting: two biquad filters, made for the sample rate from their analog forms (`k_weighting`).
- The meter adds the squared samples of each channel in steps of 100 ms. The last steps give M and Short.
  - The weight of each channel comes from the channel layout of the mix (`loudness_weights`). LFE has none, and surround channels have more.
- Each full block of M goes into the bins of Integrated. Each full window of Short goes into the bins of Range.
  - The bins are by hundredths of an LU. A bin keeps its count and the sum of its energies. Thus a long play keeps a fixed amount of data.
  - Integrated gates the blocks by an absolute and a relative gate, and gives the loudness of the mean energy of the rest.
  - Range gates the windows in the same way, and gives the difference between two percentiles (EBU Tech 3342).
- `TruePeak` finds the true peak. It oversamples each channel by a windowed sinc filter, in phases. A phase of 0 is the sample itself.
- Only `running` adds to the bins and to the highest values. M, Short and the true peak always change.

## Subjects

- `motion.find` gives a Tracker node of a clip a pattern with a motion path for each thing of one `Subject` ([model](model.md#motion-paths)).
  - `Subject::Face` is a face. `Subject::Text` is a line or a block of text. `Subject::Person` is a person. `Subject::Vehicle` is a vehicle.
  - `Subject::ALL` lists the subjects.
  - The subjects differ in two places only: `subjects::Net` holds the model of each, and `Join::of` holds the rules of its paths.
  - A `FindModel` picks the model of the subject. `FindModel::Fast` is the small model of each subject.
    - The fast models of faces and text run on the CPU. The model of people and vehicles runs on the GPU when `gpu.acceleration` is on (`subjects::uses_gpu`).
    - `FindModel::Slow` is a second model of `Subject::Face`, on the GPU (`retinaface`). The other subjects have no second model, and `FindModel::finds` refuses them.
  - `Subject::Person` and `Subject::Vehicle` have one model and one model file. Each keeps its own classes of that model (`yolox::PEOPLE`, `yolox::VEHICLES`).
- `subjects::find` in vidcut-av measures. It reads only the range that the clip shows:
  - A `Look` has the first time, the last time and the time between two frames of the project (`every`).
  - `VideoReader` seeks to the first time. It decodes on the GPU or the CPU, as the preferences tell.
  - `subjects::find` looks only at the first decoded frame at or after each time of the `Look`.
    - Why: a file of 60 fps in a project of 24 fps shows two frames of each five.
  - It scales each picture to the longer side that the model takes (`yunet::SIDE`, `retinaface::SIDE`, `ppocr::SIDE`, `yolox::SIDE`), upright, with square pixels.
    - `motion.find` can give another longer side with `size` (`Look::side`), within `analysis::SIDES`. A larger picture shows the model smaller things, and takes more time.
    - With a given size, the picture is never larger than its source.
    - `AvEnv` puts a given size in the name of the cached find.
  - A model on the CPU runs with tract, one picture on each thread of the pool (`subjects::each`).
  - A model on the GPU takes several pictures in one pass, and one readback gives the outputs of all passes (`net::Runner::find`).
    - `subjects::net` holds what the GPU models share: the weights reader (`Onnx`), the batch size (`net::batch`), the upload of the picture planes and the readback.
    - Each model gives its layers and its work buffers (`net::Net`).
    - A pass takes up to `MOST` pictures, with up to `PIXELS` pixels in all.
  - `Detections` holds the time of each picture and its `Found` boxes: the center, the size, the rotation and the score. The center and the size are fractions of the picture.
  - `Detections` also holds the scene score of each picture against the picture before it (`scene`).
    - `Looking::picture` measures it on the small picture, with `small_luma`, `mafd` and `scene_score` of `analyze.scenes`. Thus the file is not decoded a second time.
    - `subjects::find` also measures `SEED` pictures before the first time, where the file has them. `Detections` does not hold them.
      - Why: the scene score of a picture uses the two pictures before it. Without them, a fast move at the start of a clip scores as a shot change.
  - It keeps each box with a score of `yunet::LEAST`, `retinaface::LEAST`, `ppocr::LEAST` or `yolox::LEAST` or more. Why: the core can then decide again with other scores, and nothing is measured again.
- `yunet` prepares the picture and decodes the outputs of the model:
  - The picture goes in as blue, green and red values from 0 to 255. Its right side and its bottom are padded to a multiple of 32.
  - Each of the strides 8, 16 and 32 gives a class score, an object score and a box for each cell.
  - The score of a box is the root of the product of the two scores.
  - Of the boxes that overlap more than `yunet::SAME`, the box with the highest score stays (`subjects::apart`).
- `retinaface` finds faces with RetinaFace and a ResNet-34, in the shaders of vidcut on the shared off-screen device ([GPU](gpu.md#gpu-layers)):
  - The weights come from the ONNX file of the maker. `retinaface` reads the weights of each convolution by the name of its node (`Onnx::parts`), with the proto parser of tract.
    - The file has each batch norm in the weights of its convolution.
    - The file runs the first convolution of a context module twice on the same input. `retinaface` runs it once.
  - The picture goes in as blue, green and red values from 0 to 255, each less its mean (`MEAN`). Its right side and its bottom are padded to a multiple of 32.
    - The CPU sends the planes of the picture. Three copies on the GPU take off the mean and interleave the colors.
  - Each of the strides 8, 16 and 32 has two anchor sizes (`ANCHORS`). Each anchor gives two class values and a box.
    - One convolution gives the class values and the box of a stride together (`HEAD`).
    - The score of a box is the softmax of the two class values. The box decodes from its anchor with `VARIANCE`.
  - Of the boxes that overlap more than `retinaface::SAME`, the box with the highest score stays (`subjects::apart`).
  - Layers 2 to 4, the merge layers and the context modules use `ops::layer_f16`. The first layer uses `Ops::conv`.
    - Why: with 64 channels, Winograd measured slower than the direct convolution.
  - The work buffers have one size for each find (`plan`). The picture planes, the first feature map and the middle of each residual block share one buffer (`Work::wide`).
    - Why: no two of them are in use at the same time. A buffer that a layer reads is never the buffer that it writes.
  - Two more buffers hold the transformed pictures of Winograd (`Work::scratch`).
  - Feature maps use 16-bit floats when `Gpu::f16` is true. The input and the heads keep 32-bit floats.
- `yolox` finds people and vehicles with the YOLOX-S model, by the code of its maker (the files yolox.py and demo.py of OpenCV Zoo):
  - The model takes a square picture with a side of `yolox::SIDE`. The picture is at its top left, and the rest has the value of `PAD`.
    - Thus the model also runs on the part without a picture. Why: the code of the maker gives the model this square.
  - The picture goes in as red, green and blue values from 0 to 255 (`colors`).
  - Each of the strides 8, 16 and 32 gives a box, an object score and 80 class scores for each cell.
  - The class of a box is the class with the highest score. The score of the box is the object score times that class score (`named`).
  - A find keeps the boxes of its own classes. `PEOPLE` is the class person. `VEHICLES` is bicycle, car, motorcycle, bus, train and truck.
  - Of the kept boxes that overlap more than `yolox::SAME`, the box with the highest score stays (`subjects::apart`).
    - The code of the maker does this for each class alone. `yolox` does it for the classes of the subject together.
    - Why: a `Found` holds no class. Two boxes of two classes on one vehicle must not make two paths.
  - The maker scales the picture with a bilinear filter. `subjects::small` scales with the mean of an area, as for the other subjects.
  - With `gpu.acceleration` on, the model runs in the shaders of vidcut on the shared off-screen device (`yolox::gpu`, [GPU](gpu.md#gpu-layers)). With it off, tract runs the model on the CPU.
    - Why: the GPU takes the work off the CPU ([AGENTS.md](../../AGENTS.md), rule 9).
    - With `gpu.acceleration` on and no usable GPU, the find fails, and the error names `gpu.acceleration`. Why: vidcut does not move the work to the CPU without the user.
    - The CPU makes the planes of `colors` and sends them. Three copies on the GPU interleave the colors (`net::plane`).
    - `Convs` reads the weights of the 83 convolutions in the order of the file. Each convolution must have the shape that YOLOX-S gives it, and the file must have no more convolutions.
    - The file has each batch norm in the weights of its convolution.
    - The Focus layer takes the four pixels of each 2×2 square as 12 channels. The next convolution is 3×3. Together they are one 6×6 convolution with a stride of 2 on the picture (`Convs::focus`).
      - Why: no layer moves the pixels, and the sums are the same.
    - A concatenation is two parts of the channels of one buffer. Each layer writes its part.
      - A layer never reads its own buffer. Thus the 1×1 convolution before the pools of the last stage writes a buffer of its own. A copy puts it into its part (`Ops::copy`).
    - The pools keep the largest value in windows of 5, 9 and 13 pixels (`Ops::pool`). The feature pyramid enlarges with `Ops::nearest`.
    - Each output row has `HEAD_ROW` values: the box, the padded object score and the class scores. The object and class scores take their sigmoid in the same pass.
      - Why: padding the object score aligns the class scores to 4 channels for cooperative-matrix heads.
    - The CPU and the GPU decode the rows with the same code (`yolox::boxes`).
    - The 3×3 convolutions with a stride of 1 use `ops::layer_f16`. The others use `Ops::conv`.
    - Feature maps use 16-bit floats when `Gpu::f16` is true. The input and the heads keep 32-bit floats.
- `ppocr` finds text with the PP-OCRv5 mobile detection model, by the rules of the config of that model:
  - The picture goes in as blue, green and red values, each less its mean and divided by its spread (`MEAN`, `SPREAD`).
  - The model gives one map of the picture. A value tells how sure the model is that the pixel is in the middle part of a line of text.
  - `regions` takes each group of pixels above `INK` that touch.
  - `line` makes the box of a region. Its score is the mean of the map in the box.
  - The box then grows by its area times `GROW` over the sum of its sides. Why: the map holds only the middle part of each line.
  - `lean` gives a long, narrow region the angle of its main axis, and the box then leans with the text.
    - A region that is not `LONG` times longer than wide, or that leans less than `LEVEL` degrees, gets an upright box.
  - `blocks` joins upright boxes that overlap into one box.
    - Why: the model finds the lines of a paragraph apart on one frame and together on the next. One block is the same on each frame.
- `motion::joined` in vidcut-core decides, by the `Join` of the subject:
  - It takes the picture that each source frame shows (`Detections::shown`), by the rule of `analysis::shown`.
  - A box joins the open path whose last box overlaps it most. The overlap must be `overlap` or more.
  - A box with a score of `start` or more opens a path. A box with a score of `keep` or more continues a path.
    - Why: a face that turns away scores lower, and its path must not stop there.
    - A person and a vehicle have the same rules. No test clip shows a vehicle.
    - Their `start` is the default score limit of the demo of the maker. Their `keep` is the default of the class of the maker.
      - Why: on a test clip, a man near the camera behind a railing scores from 0.48 to 0.71. The `start` of a face gives him no path.
  - A path waits `wait_secs` for its thing. Then the path ends.
  - Each open path ends at a shot change inside the clip (`Detections::cut`, with `SCENE_SCORE`). A thing of the next shot opens a new path.
    - Why: the box of the next shot at the same place is another thing. The user must be able to remove it alone.
  - A path stays only when it lasts `shortest_secs`, from its first box to its last.
    - Why: a pattern that looks like a thing shows for a short time only.
    - The time counts the frames between those boxes, also the frames with no box.
      - Why: a thing behind a tree has no box on some frames. A count of the boxes then removes a path that lasts long enough.
    - The `shortest_secs` of a person and a vehicle is longer than that of a face.
      - Why: the model can give one person a second box, for example with a thing that the person holds.
    - The end of a shot is the next shot change or the end of the clip. Less time can be left from the first box of a path to that end. Then the path stays when it lasts to that end.
      - Why: each path ends at a shot change. A thing that shows late in a shot, or in a short shot, must get its path too.
  - A path stays only with a box on a share of `steady` of its frames.
    - Why: a pattern that comes and goes from frame to frame is no thing. Two short sights that are far apart are no path.
  - Then each path that stays grows backward in time, on boxes with a score of `keep` or more (`grown_back`).
    - Why: a face that comes into the picture scores lower on its first frames. Its path must not start late.
    - The backward growth uses `overlap` and `wait_secs` as the forward one does. It stops at the start of the shot.
    - The boxes of the paths that go are free for it.
    - Only a path takes such a box. A box that no path takes opens no path.
      - Why: the model can give one face a second box with a low score. That box must not open a second path.
    - The growth does not change which paths stay.
      - Why: a short path of a thing that is not a face can have more low boxes before it. They must not make it long enough to stay.
  - `motion.find` takes each of these values: `start`, `keep`, `overlap`, `wait`, `shortest` and `steady`. `Join::of` gives the usual values of a subject, and `Join::problem` checks the given values.
    - A value that the request leaves out comes from the find values of the Tracker (`Join::with`, [model](model.md#compositions)). Else it is the usual value.
    - The boxes of a find stay in the disk cache. Thus a find with other values takes the boxes from there, and the model does not run again.
  - `motion::simplified` keeps the first sample, the last sample, and each sample that the line between its kept neighbors misses.
    - A miss is more than `SLACK` of the size of the box, in the center or in the size, or more than `TURN_SLACK` degrees.
    - Why: the project file holds each sample, and vidcut writes that file after each edit.
    - Thus a mask of 1.2 times the box of a path covers the face on each frame where the model found it.
  - Then each path holds its first box for `EDGE_SECS` before that box, and its last box for `EDGE_SECS` after that box (`widened`).
    - Why: the model finds a face only when most of it shows. A face that comes into the picture or goes out of it shows for some frames with no box.
    - A held box stops at a shot change and at the ends of the clip.
    - Why a still box: on the test clips, it covers more of the face than a box that keeps moving.
  - `FoundPath` gives the gaps of a path from its boxes before these two steps, and the mean of their scores. The held frames are no gaps.
- A still has one picture. `subject_look` asks for it once, and each frame of the clip takes its boxes.
- `AvEnv` keeps the `Detections` in the disk cache. The name of the file holds the subject, the model file, the rules of its model and the `Look` (`subjects::name`).
  - The model file is the first 8 digits of its SHA-256 in the catalog. Thus a new model file gives another file.
  - Each model names its own rules (`yunet::name`, `retinaface::name`, `ppocr::name`, `yolox::name`), with the values that prepare the picture. Thus a change of a rule gives another file.
  - `yolox::name` also holds the classes of the subject.
- With `VIDCUT_DEBUG`, a line of the area `subjects` gives the pictures, the frames and the time. It also gives the time in the model and the device of the model.
- In a GUI, `Live::measuring` measures on `vidcut-measure` first (`editor::subject_looks`). Headless, `work_first` measures on `vidcut-subjects`.
- The model files are `catalog::YUNET_ONNX`, `catalog::RETINAFACE_ONNX`, `catalog::PPOCR_DET_ONNX` and `catalog::YOLOX_ONNX`. `subjects::get_ready` fetches the file of the subject and its model when the request has `download`.
- `models.check` finds the subject and the model of a model id with `subjects::of`. For the model of two subjects, that is the first of them.
  - It loads the model as a find does, with the GPU setting of the preferences. Its `loaded` is `vidcut` for a model in the GPU layers of vidcut, and `tract` for a model in tract.

## Saliency

- `salience::find` in vidcut-av finds the part of each frame that stands out most. `picture.reframe` follows it when the request has no `subject` ([spec](../spec/framing.md#830-smart-reframe-pp-735-771772-815-920-956957-1208)).
- It reads the frames as `subjects::find` does. `subjects::looked` decodes, seeks and measures the scene scores and the `SEED` pictures for both.
  - The `Looker` trait is the part that is different. `Looking` finds boxes. `Seeing` makes saliency maps.
- The model is UNISAL (`unisal`), with its weights for DHF1K.
  - With `gpu.acceleration` on, it runs in the GPU kernels of vidcut (`compute::ops`), with 16-bit feature maps when `Gpu::f16` is true.
    - `gru_source` runs the convolutional GRU update in 16-bit or 32-bit floats.
    - `collapse_smooth` collapses the 41×41 smoothing filter after 8× nearest upsampling into a 7×7 kernel for each 8×8 output phase (`SMOOTHING`).
  - With `gpu.acceleration` off, `unisal::cpu` runs the same steps on the CPU, one row of each output on each slice of the pool (`pool::run`). Why: the GPU works only where the user lets it ([AGENTS.md](../../AGENTS.md), rule 9).
  - One reader gives the weights to both paths. A `Make` gives the layers of each path.
  - Its picture has from 100 to 120 cells of 32 pixels. Of these sizes, it has the one with the aspect nearest to the source (`unisal::sized`). Why: the code of the authors selects its size so.
  - `Seeing::picture` scales with a Lanczos filter. `unisal::input` then normalizes red, green and blue by the mean and the spread of ImageNet.
  - The model keeps a hidden state from picture to picture (a convolutional GRU). It has five states, and picture n uses state n mod 5 (`unisal::FRAMES`).
    - Why: the model learned on each fifth frame of DHF1K, and the code of the authors runs so.
  - `unisal::Model::maps` runs five pictures in one pass, and gives the five maps.
  - `unisal::centroid` gives the point: the mean of the places of the map, weighted by the softmax of `SHARP` times the map. Its `Found` has that point as its center, a size of 0 and the highest value of the map as its score.
    - The model learned the map as the log of the share of the looks at each place. Thus each weight is that share to the power `SHARP`.
    - Why a power: a map can have two peaks, for example a face and the hands. The plain mean falls between them, on neither thing.
    - Why not the highest place: when two peaks are near in height, the highest place jumps from one to the other. The power moves the point between them smoothly.
- `weights::Torch` reads the weights from the PyTorch file of the authors, also in the legacy form of that file. `unisal::Model::load` then puts each batch norm into its convolution.
- `AvEnv` keeps the `Detections` in the disk cache, as for subjects. The name of the file holds the weights, the frames of each step and `SHARP` (`salience::name`), and the `Look`.
  - Why `SHARP`: a new power gives other points, so the cache must not give the points of the old power.
- The model file is `catalog::UNISAL_WEIGHTS`, at one commit of the repository of the authors. `salience::get_ready` fetches it when the request has `download`.
- `VIDCUT_SALIENCY_DUMP` and `scripts/saliency-check.py` compare the maps with the code of the authors ([tools](../tools.md)).
- `models.check` loads UNISAL with the GPU setting of the preferences. Its `loaded` names the device.

## Tracks

- `motion.track` tracks a pattern of a Tracker node ([spec](../spec/compositions-page.md#the-tracker)).
- `ops::motion::start` gives the box to follow: the box of the pattern on the first frame of the track (`Pattern::area_at`).
  - Without a box of its path there, it is the own box of the pattern (`Pattern::own`).
  - A pattern that `Pattern::leads` gives its own box, and the frame of its Select Time (`Start::select`).
  - Then `Follow::from` is that frame of the file, unless the track starts there.
  - The frames of a track are frames of the file (`Frames::file`), from the In to the Out of the clip.
  - A `length` keeps the track within that many frames of the composition on each side (`Start::reach`).
- `render::node_input` gives the picture that the track reads: the composition up to the input of the Tracker (`Composition::cut_at`).
  - The masks on the effect mask of the Tracker are not in it. Why: they do not change the track ([spec](../spec/compositions-page.md#the-tracker)).
  - The plan has one frame for each frame of the file, at the rate of the file.
  - Why: the Tracker of the spec tracks the picture on its input, on each frame of the file.
- `tracking::track` in vidcut-av measures. A `model` pattern uses the VitTrack model on the CPU:
  - `Reader` reads the frames of the plan as one stream, at a working size.
  - `working` chooses that size: the search area of the model then has about its own size, within `SIDES`.
  - `Tracker::start` cuts the template around the box. `Tracker::step` cuts the search area around the last box, and takes the place with the best score.
    - The crops, the values of the picture and the window are those of the tracker of OpenCV for this model.
  - The track goes forward first, then backward. It ends at the In, at the Out, after its `length`, or when the user cancels its job.
    - A lost thing or a shot change does not end it, as in the spec.
  - For the way backward, `Reader::part` reads the pictures before the first frame in parts, from the last part to the first. A part holds at most `PART_BYTES` of pictures.
    - Why: a track holds only one part in memory, however long the shot is.
  - `Shown` reports the progress of both ways.
  - `Follow` holds the first frame, the frames of the track, the box and the ways.
- A `point` pattern has a `Pointed` in `Follow::point`. It holds the search size on each frame of the track and the channel. It also holds the Adaptive Mode and the Match Tolerance of the Tracker.
  - `Pointed::search_at` gives the search size of a frame. Why: Search Width and Search Height have keyframes, and each frame uses its own size ([spec](../spec/compositions-page.md#the-tracker)).
  - `tracking::track` then follows it with `point::Point` on the CPU, and needs no model. `walked` goes through the frames for both kinds.
  - `Reader` reads RGBA frames (`point::Rgba`). The long side is at most `LONGEST` pixels (`point::working`).
  - `Point::start` cuts the pattern from the first frame (`Patch`). With `auto`, `picked` takes the channel with the most variance in the box.
  - `Point::step` looks for the pattern at each place of the search area of its frame, around the last place (`search`). The score is the normalized cross-correlation.
    - Why: the score does not change with the brightness and the contrast of the pattern.
    - A pattern of `COARSE` pixels or more is looked for at half size first, then near that place at full size. Why: the search is then about 16 times as fast.
    - A parabola through the scores next to the best place gives the place between pixels.
    - A place where the picture has almost no variance scores 0 (`FLAT`). Why: the correlation divides by that variance, and rounding then gives false high scores.
    - When no place scores above 0, the pattern keeps its last place.
  - `Point::adapt` takes the pattern again for `every_frame`, and for `best_match` when it differs from the first pattern by at most the Match Tolerance (`Patch::like`).
  - With `Follow::from`, `walked` first cuts the pattern from that frame. One `Point::step` on the first frame of the track gives the start.
    - Why: the search area of that step is the area around the dragged box where the spec looks ([spec](../spec/compositions-page.md#the-tracker)).
  - The box keeps its size. The cache key has `point::NAME`, a digest of the search sizes and the other values of the `Pointed`.
- The result is a `Tracked`: its first frame and one box for each frame.
  - `ops::motion::tracked` writes it into the path, and turns off `Pattern.placed`.
  - With `PathCenter::TrackCenter`, it first moves each box (`appended`). The move is the old path on Select Time, minus the own box.
    - Without `Start::select`, the move is the old path on the first frame, minus the first box.
    - Thus the new part continues the old path. With no old path, nothing moves.
  - A cancelled track gives the boxes that it found, with `whole` off.
  - `AvEnv::track` keeps a whole track in the disk cache. The key has `tracking::name`, the digest of the plan and the `Follow`.
    - The key has the first frame, the frames, the box, the ways and `Follow::from`. Thus two Select Times give two tracks.
  - A cancelled track goes to no store. Its job hands it to the edit after the job (`Msg::Measured`, `AvEnv::with_tracks`). Thus a new track of the same frames runs again.
- `motion::followed` makes the samples: the box of the pattern, moved and scaled with the box of the track.
- `ops::motion::tracked` stores the samples, and the pattern gets the path (`Pattern.path`).
  - A path with `tracked` that only this pattern has gets the new samples. It keeps its id and its name.
  - Else the pattern gets a new path, with `tracked` and the name of the pattern. The old path stays as it is.
  - The old path keeps its samples on the frames that the track did not reach.
  - A path has samples on some frames only. A frame between two samples gets its box from the line between them.
  - Thus the old path also gives two samples: on the frame before the track and on the frame after it. The frames between the track and the next old sample keep their boxes.
- In a GUI, `Live::measuring` measures first (`editor::track_looks`). Headless, `work_first` measures on `vidcut-subjects`.
- The model file is `catalog::VITTRACK_ONNX`. `tracking::get_ready` fetches it when the request has `download`.

### Following paths

- A `PathFollow` binds a clip picture (`Picture.follow`), a clip effect mask (`EffectMask.follow`), or a grade window (`GradeWindow.follow`) to a `Tracker` pattern.
- `render::resolve_follow` projects each sample of the source `MotionPath` through the source clip's placement (`Placing`) into timeline poses (`FollowedPath`, `FollowPose`).
  - Tracked paths (`MotionPath.tracked`) hold their nearest pose outside the span. Detection paths from `motion.find` return no pose outside the span.
  - `render::attach_follows` resolves follows over the piece span into `Placed.follow`, `Placed.effect_follows`, and clip grades during plan building.
  - `render::resolve_grade_follows` resolves `GradeWindow.follow` into `WindowTrack` matrices and maps clip windows through `place::window_back`.
  - `render::follow_for` and `render::window_follow_matrix` resolve one frame at a time for viewer overlays (`placing`, `window_overlay`).
- `place::level` chains `Placed::follow_back` ahead of the clip transform. Thus titles, clips, generators, and compound clips follow paths through one path.
- `Shaping::of_effect_mask` turns `EffectMask` and its `FollowedPath` into a `Shaping` on `Working.masks`. When an active follow has no pose or cannot resolve, it emits no figures.
- `ops::motion::apply_follow` refuses self-follows and loops on `Picture.follow`. `ops::motion::tracker_renamed`, `ops::motion::tracker_removed`, and `ops::motion::pattern_removed` keep references valid, including color groups.
- `ops::motion::remap_follows`, `ops::motion::remap_follows_in_tracks`, and `ops::motion::retarget_split` update `PathFollow.clip` on OpenTimelineIO imports, splits, duplicates, and compound break-aparts.

## Stabilization

- `picture.stabilize` measures the motion of the camera, and the core decides the correction ([spec](../spec/framing.md#827-stabilization-pp-295-737738-769-923924-12091210-35023503)).
- `editor::stabilize_looks` gives the plan to measure: the own picture of the clip (`render::own_picture`).
  - That is the composition of the clip. It has one frame for each frame of its source from the In to the Out, at the rate of the source.
  - The source is the file of a clip, or the content of a compound clip.
  - Why: the correction refers back to the source (spec, p. 295). Thus the crop, the transform and the speed of the clip do not change the measurement.
- `stabilize::measure` in vidcut-av measures. With GPU acceleration on, the GPU measures (`gpu::Measuring`). With it off, the CPU measures.
  - The `Reader` of the tracker reads the frames of the plan at a working size. It decodes on the GPU when GPU decoding is on.
  - Each frame becomes gray, with a pyramid of `LEVELS` levels.
  - A frame that differs from the frame before by less than `REPEAT` on average repeats that frame. A repeat has no step.
    - Why: a repeat shows no new moment. A step of zero would show a stop of the camera, and the correction would move the repeat.
  - `corners` takes the best corner of each cell of a `GRID`. `follow` follows each corner to the next frame with the Lucas–Kanade method, on the pyramid.
    - On the CPU, each cell (`best`) and each corner (`followed`) is one slice of the pool (`pool::run`).
    - The results keep the order of the cells. Thus the number of threads does not change the result.
    - On the CPU, a `vidcut-pyramid` thread makes the gray picture and the pyramid of each new frame. Meanwhile, the measure thread measures and fits the pair before it.
    - Thus the step of a pair comes one frame later. After the last frame, the last pair is measured (`Measuring::last`).
  - Each corner is also followed back. A corner that does not come back within `RETURN` is dropped.
  - `fitted` fits the motion of the mode to the corners with RANSAC (`TRIES`, `INLIER`). Then it fits that motion again to the corners that agree with it, by least squares.
    - Translation fits a move. Similarity fits a move, a turn and a zoom. Perspective fits a homography.
  - A pair of frames with fewer than `LEAST` corners that agree gets no motion.
  - The result is a `Shake`: one step for each pair of frames, or none for a repeat. A step is in units of the picture height, from the center of the picture.
  - Why a method of our own: the deshake filter of FFmpeg finds only moves and turns. vid.stab has no perspective, and many FFmpeg builds do not have it.
- On the GPU, `gpu::Measuring` does the same steps in kernels on the shared off-screen device ([GPU](gpu.md#each-decoders-frames)):
  - The CPU sends each frame of the working size. The kernels make the gray picture and the pyramid.
  - The pyramids of the frame before and of the current frame stay on the GPU.
  - One workgroup takes each cell of the `GRID`. It finds the best corner of the cell, follows it to the next frame, and follows it back.
    - The threads of the workgroup share the window of the Lucas–Kanade method. Each sum of the window is one reduction in workgroup memory.
  - One readback gives the corners, their moves and the sums of the repeat test.
  - `fitted` then runs on the CPU, with the corners in the order of the cells.
    - Why on the CPU: it is a small part of the work. The same code fits the corners of both paths.
  - The GPU and the CPU sum in different orders. Thus a corner can move by a small fraction of a pixel. On the seven test clips, the zoom and the shake are the same to three decimals.
  - No test checks the GPU before it measures. Why: AGENTS.md rule 9 trusts a GPU until it is found to give wrong results.
- `stabilize::steadied` in the core decides:
  - It uses the new pictures only. A repeat gets the correction of the frame that it repeats.
  - Each step becomes parts (`parts`): a move, a turn, the log of the scale, a stretch, a shear and the two perspective terms. The path of the camera is the sum of these parts.
    - Why: a sum keeps a steady change on a straight line. A product of the matrices compounds a change of the scale or of the perspective. Then a camera that moves forward gets a path that is not real.
  - The goal is the path smoothed with Gaussian weights (`smoothed`). At each frame, a straight line goes through the near frames by weighted least squares (`fitted`). Its sigma is Smooth times `SMOOTH_SECS` seconds.
    - Why a line: near an end of the clip, the near frames are on one side only. Their mean lags behind a pan, and the fix becomes large. In the middle of the clip, the line gives the same value as the mean.
  - A second fit follows fast motion that the camera operator makes, for example a fast pan or the turn of a forward motion.
    - The first fit gives the speed of the path at each frame.
    - The second fit weighs each near frame again by its distance from the line through the frame at that speed.
    - The distance is the mean squared move of the four corners of the picture (`spread`), in units of the picture height.
    - The weight falls as a Gaussian. Its sigma is Smooth times `SHAKE_RANGE`.
    - Why: a near frame far from the line is part of a different motion. The first fit takes a fast pan as shake, and its fix then needs a large zoom.
    - Why the corners: they give one unit for all the parts. A change of the perspective moves the corners as a move does.
    - `SMOOTH_SECS` and `SHAKE_RANGE` come from 12 measurements of Resolve on seven test clips, at three values of Smooth and two of Cropping Ratio.
    - With them, the mean zoom of vidcut is within about 10% of the zoom of Resolve in each measurement.
  - The fix of a frame takes the path to the goal (`from_parts`). With Camera Lock, the fix is the inverse of the product of the steps (`locked`). Thus the picture holds the view of the first frame.
  - Strength multiplies each part of each fix (`blend`). Camera Lock uses the whole fix, with no limit.
    - Why the parts: a product of the matrix values by Strength is not a motion. At Strength −1, a large zoom becomes a flip, and a turn gets a zoom.
    - With the parts, Strength −1 gives the inverse motion: the opposite move, turn and zoom.
  - Cropping Ratio then limits the fixes (`limited`). A fix shrinks until the picture keeps that share of its width and height in the frame.
    - The limit is the smallest limit within `NEAR_SECS`, then smoothed. Thus the limit does not jump from frame to frame.
    - Why after Strength: the limit applies to the fix that the picture gets, also at a negative Strength.
  - With Zoom on, one zoom for the whole clip keeps the edges out of each frame (`zoom_for`). The zoom is at most one over Cropping Ratio. With Camera Lock, it is at most one over the smallest Cropping Ratio.
  - The correction of each frame is the inverse of its fix, in the coordinates of the picture (`Stabilized`).
  - `before` and `after` give the mean motion and the mean shake of five points of the picture, in pixels of the picture height.
- Where the data is:
  - `AvEnv` keeps the `Shake` in the disk cache (`analysis`). The key has `stabilize::name`, the digest of the plan, the mode and the frames.
  - The cache file of a clip of a file follows that file. The cache file of a compound clip follows all the files in it, at each depth (`ops::picture::steadies`).
  - Why: the mode changes the measurement. The other values decide again from the same `Shake`, with no new measurement.
  - The correction goes into the project, on the picture of the clip (`Stabilization`), with the values that made it. It holds one map for each frame of the source, from `first`.
  - Why in the project: the render reads it on each frame, with no analysis and no cache. An undo brings it back with the values.
  - Why frames of the source: a trim, a split, a slip or a speed change keeps the correction of each frame. A frame outside the analysis takes the correction of the nearest end.
- The render:
  - `Placed::steadied` gives the map of the frame that the clock shows (`FileClock`).
  - `place::Placing` chains it after the map of the transform (`chain`). Thus the picture is sampled once.
  - The edges of the picture and of its crop use the map before the correction (`Level::area`). Thus the correction moves the source inside the area of the picture, and the picture never shows past that area.
    - Why: the correction refers back to the source (spec, p. 295). The transform then places the steadied picture as it places any other picture.
  - `Placed::hold` keeps only the map of the held frame. Thus the key of one frame of the render cache stays small.
  - A made frame of a Retime Process keeps its placement. Thus its `Id` holds the keyframe position when the clip is stabilized (`placed_now`, [playback](playback.md)).
- In a GUI, `Live::measuring` measures first (`editor::stabilize_looks`), as a job of kind `stabilize`. Headless, `work_first` measures on `vidcut-stabilize`.

## Window tracks

- `grade.window.track.run` tracks one window of a corrector ([spec](../spec/color-windows.md#823-windows-pp-32653279)). It goes through `editor::window_tracked`.
- `editor::window_run` checks the request and gives the plan to measure (`WindowLook`).
  - `ungraded_plan` gives the picture of the clip before its grade (`solo_render`). Frame k of the plan is frame k after the first frame of the run.
  - With no `finds`, the run takes all five moves.
  - `window_key::region` gives the outline of the window on the start frame, in pixels. It has the track and the Frame mode keyframes of that frame.
- `stabilize::window::measure` in vidcut-av measures. It uses the parts of the stabilizer: the `Reader`, the pyramid, the corners and `fitted`.
  - With GPU acceleration on, the GPU finds and follows the corners (`gpu::Measuring::seen_in`). With it off, the CPU does.
  - It has no repeat test. It follows the corners of each pair of frames, also of two frames with a very small change.
  - `Region` holds the outline at the working size. The corners come only from the cells of its box, and only from inside the outline (`corners_in`).
  - On the GPU, a kernel sets the scores outside the outline to zero before the cells choose their corners.
  - `Walk` moves the outline by the track so far before each frame. Each frame takes its corners inside the outline at its tracked place.
  - The finds choose the fit (`Fit`):
    - Perspective 3D fits a homography.
    - Zoom and Rotate fit a similarity. Zoom alone fits a scale, and Rotate alone fits a turn.
    - Pan or Tilt alone fits a move.
  - With Pan or Tilt off, the step moves the middle of the window only on the axes that are on (`window_key::middle`).
  - The matrix of each frame is the product of the steps from the start frame.
  - A run in reverse reads parts of `PART_BYTES` forward. It follows the frames of each part in reverse order.
  - A cancel ends the run. The result keeps the frames that the run reached, and `WindowFlow::whole` is false.
- `AvEnv::window_flow` keeps a whole `WindowFlow` in the disk cache and in a memory `Lru`.
  - The key has `window::name`, the digest of the plan, the start, the frames, the way, the finds and a digest of the outline.
  - A flow that is not whole goes only to its edit, through `Handed`.
- `editor::window_tracked` turns the result into matrices of the track. The matrix of a frame is its step from the start frame, times the matrix of the start frame.
  - A clip that shows one source frame more than once keeps the matrix of the frame nearest to the start.
- `grade_windows::track_run` writes the track:
  - It replaces the matrices of the source frames that the run reaches.
  - It adds Frame mode keyframes on the start frame and on the first and the last frame that the run reached.
  - The request is one edit and one undo step.
- In a GUI, `Live::measuring` measures first, as a job of kind `window_track` with progress and a cancel. Headless, the edit measures.
  - Before the job, `Live::tracker_bound` sets the clip and the start frame from the playhead. A move of the playhead during the job does not change the run.
  - The edit takes the flow from `Handed`. `AvEnv::window_flow` refuses the edit when the key of the run is not the key of the job, as after a drag of the window.

**The palette.** `Workspace::tracker_body` draws the Tracker palette of the Color page (`GradePalette::Tracker`):

- `TrackerPalette` keeps the five boxes and the Clip and Frame switch. One palette serves all clips, nodes and windows.
  - `GuiState` shows them, and `gui.page` sets them (`GuiChange::TrackerFinds`, `GuiChange::TrackerFrame`).
  - A run with no `finds` from a script takes the boxes: `Live::tracker_bound` fills them in from `GuiState` before the job measures.
- `Workspace::tracker_graph` draws the Tracker graph under the buttons:
  - The numbers of the playhead frame come from `readings` of its matrix.
  - The ruler is `magic_mask::ruler`, with the Frame mode keyframes on it.
    - The playhead, the keyframes and the points of the curves are on the tick of their frame, as in the Keyframes panel.
    - The Magic Mask palette puts its playhead in the middle of the cell of the frame.
  - A drag in the graph makes a `Boxed`. `Workspace::tracker_option_act` clears the frames of the points in it.
  - A command of the Options menu drops the grade that the palette holds. The viewer then draws the stored grade.
  - `tracker_options` is the Options menu in the header of the palette.
- `Workspace::window_track_go` sends the run for the current window. Then it sends a `player.seek` to the last frame that the run can reach.
  - Track Stop and Pause cancel the jobs of kind `window_track`.
- In Frame mode, `frame_split` sends the numbers of a change with `frame_mode`. The other fields go as in Clip mode.
  - `WindowMove::between` gives the change of the numbers from the held window to the edited one. `GradeWindow::moved` adds it to the window on the frame.
  - A group grade has no frame. Its changes go as in Clip mode.
- `Workspace::window_controls` draws each window at its place on the frame, with the Window palette and with the Tracker palette.
  - `placed_windows` adds the Frame mode keyframes. `Framing::tracked` adds the matrix of the track.
  - A drag edits through the inverse of that matrix. `unplaced` then takes off the Frame mode change.

## Smart Reframe

- `picture.reframe` finds the point or the thing to follow on each frame, and the core decides the move ([spec](../spec/framing.md#830-smart-reframe-pp-735-771772-815-920-956957-1208)).
- `editor::reframe_plans` gives the plan of each clip. `editor::reframe_looks` gives the measurements that a GUI runs first.
  - `reframe_frames` gives each frame of the clip: its keyframe position (`Clip::key_at`), a frame of the file and a time of the source (`Pace::exact`).
    - The frames of the file and the times of the source go evenly from the first frame of the clip to its last frame.
    - Why evenly: Resolve analyzes a retimed clip as at 100 %, and spreads that move over the clip. A Freeze Frame or a speed ramp does not change it.
    - It also gives the zoom, the anchor point, the rotation, the box of the Dynamic Zoom (`DynamicZoom::at`) and the position of each frame.
  - `reframe_shape` gives the size of the picture in the frame, by the scaling of the clip (`place::mapped`), and the flips.
- Without `reference` and `subject`, `Env::salience` finds the point that stands out most on each frame ([saliency](#saliency)). `reframe::salient` takes the point of each frame.
  - The shot changes come from the scene scores of the `Detections` (`Detections::cut`).
- With `subject`, `Env::subjects` finds the things on each frame of the file, as for `motion.find`. `motion::joined` makes their paths, by the `Join` of the subject.
  - `reframe::found` takes the main path of each shot: the largest sum of the box areas over the frames of the shot. A frame where that path has no box takes the next path in that order.
  - The shot changes come from the scene scores of the `Detections` (`Detections::cut`).
  - Why the sum of the areas: the main thing shows large and long. A person far behind it shows small.
- With `reference`, `reframe_reference` turns the box on the frame into a box on the picture (`Shape::picked`). `Env::tracked` follows it, forward and backward, on the own picture of the clip (`render::own_picture`), as for `motion.track`.
  - `reframe::tracked` takes the box of each frame.
- `reframe::moved` decides:
  - On each axis, the goal is the point of the picture to show at the middle of the frame (`Shape::goal`).
  - A frame with no box takes the goal of the nearest frame with one in the shot. A shot with no box takes the point that the frame shows now (`Shape::view`).
  - `reframe::evened` smooths the goals of each shot: a straight line through the near frames, with Gaussian weights on the times of their source. Its sigma is `smooth` seconds of the source.
    - Why a line: at the ends of a shot, the near frames are on one side only. Their mean lags behind a move.
    - Why the source: Resolve gives about twice the keyframes at 200 % speed, and about half at 50 %. Thus its move follows the source, not the timeline.
  - `Shape::held` then keeps the picture over the frame on each axis. On an axis with no room, it gives the point that a position of 0 shows (`Shape::middle`).
    - The room is on the axes of the picture. On each axis, the frame takes its extent along that axis after the rotation (`Shape::half`).
    - Why: with a rotation of 90°, Resolve moves a 16:9 picture across a 9:16 frame too. With 10° and −30°, the turned frame is taller than the picture. There, Resolve gives only the turned move.
  - `Shape::place` turns the point into the position of the picture, as `place::level` draws it. It uses the zoom, the anchor point, the rotation and the box of the Dynamic Zoom of the frame.
    - It first finds the offset of the picture with no rotation. Then `place::turned` turns that offset by the rotation.
    - A box of the Dynamic Zoom acts as a zoom of one over its size, about its middle.
  - `reframe::axes` gives the axes that move, by the `ReframeMode`. Auto places both axes. Pan and Tilt place both axes too. Then they keep the other axis of the position at its value on that frame.
    - Why the axes of the position: with a rotation of 10° or 90°, Pan Only of Resolve changes only Position X (4 files). Tilt Only changes only Position Y (4 files).
  - `moved` splits the frames into runs at each shot change where the move jumps by more than `tolerance` pixels. `kept` keeps the first and the last frame of each run. It also keeps each frame where the line between the kept frames misses the move by more than `tolerance` pixels.
    - Why runs, not shots: on a picture with no room, each shot change gave two keyframes at the same place.
    - The pixels are those of a frame whose long side is `LONG` pixels. Why: Resolve gives the same keyframes at two sizes of each shape of the frame.
    - Why the long side: in 9:16 and 16:9 timelines, the two sides give the same keyframes. In a 1:1 timeline, only the long side gives as many keyframes as Resolve.
- `ops::picture::reframed` puts the keyframes in `Picture.position_keys` and `Picture.position_y_keys`, on the same frames.
- In a GUI, `Live::measuring` measures first, as a job of kind `reframe`. Headless, `work_first` measures on `vidcut-subjects`.

## Subject masks

The Magic Mask of a corrector ([spec](../spec/magic-mask.md#829-magic-mask-pp-32813289-3292-32963297)) has three parts:

- The project keeps the clicks, Invert Mask, Quality, the Matte Finesse and the names of the maps (`MagicMask`, `MaskClick`, `MaskFinesse`, `MaskMap`).
  - It also keeps the reference frame, the frames that the tracks reached and the current part of them.
- `vidcut_core::masks` keeps the maps. Each map holds the logits of one subject on one frame.
- The key stage scales each map to the frame on the GPU, and cuts it at 0. Then it applies the Matte Finesse.

**A request.** `grade.mask.click`, `grade.mask.set` and `grade.mask.clear` go through `editor::mask_edit`:

- `ops::grade_masks` changes the clicks. `clicked` chooses the subject of a new click with `subject_at`, which reads the maps of its frame.
  - The first click on a mask with no click sets the reference frame.
- `editor::mask_maps` makes the needs of the subjects that the request changed (`MaskNeed`).
  - Each changed frame outdates itself and the tracked frames past it, away from the reference frame (`grade_masks::outdated`). Their tracked maps go.
  - A change of Quality changes all the subjects of all the frames with clicks, and outdates all the tracked frames.
  - A reset of the Mask Settings (`reset`) sets Quality and the Matte Finesse to the defaults. It also clears `current` and all the maps. Thus all of `tracked` is red, and the frames of the clicks have no map.
  - `grade.mask.clear` with `at` deletes the clicks of one frame in one step.
  - A mask with no click left keeps only Invert Mask, Quality and the Matte Finesse (`grade_masks::settings_of`).
    - `grade_masks::put` stores no mask when these are the defaults.
  - `masks::Size::of` gives the model from Quality: SAM 2.1 tiny for Faster, SAM 2.1 large for Better. Each need holds it.
    - Why no SAM 2.1 base+: it is slower than tiny, and its masks are not better.
    - On DAVIS 2017 val, with one click on each object, vidcut's J&F is 70.1 (tiny), 68.0 (base+) and 75.5 (large).
    - On an RTX 4080 SUPER, one frame takes 0.15 to 0.23 s (tiny), 0.41 to 0.79 s (base+) and 1.19 to 1.84 s (large).
    - Each time is the median of 3 runs on one clip. The clips are blackswan, dance-twirl and bike-packing.
  - `mask_plan` gives the picture that comes into the corrector: the plan of `solo_plan`, with the input of the node as the output of the grade.
  - The plan leaves out the Magic Mask of the node itself. Thus a click does not change the picture that the next click reads.
  - The name of a map is a digest of the model, the input of the node, the frame and the clicks of its subject (`masks::name`).
  - `mask_input` digests what comes into the node. These are the media and the settings of the timeline that change a picture. Then:
    - The clip and its picture before the grade. The place of the clip in the timeline, its opacity and its composite mode stay out.
    - The Pre-Clip grade of its color group, and the node stack layers below.
    - The nodes before the node: those that its RGB input reaches, numbered in that order, with no place or label.
    - For a compound clip, each compound clip inside it, at each depth: its frame rate and its tracks (`compounds_seen`).
    - Also the media of their clips, and the Pre-Clip and Post-Clip grades of their color groups.
    - The name, the bin, the marks, the markers, the words, the proxy, the remote versions and the metadata of a media file stay out (`media_seen`).
    - The grade versions that a clip keeps stay out, also in a compound clip.
    - The project setting `use_proxies` stays out.
  - Why: a move of the clip or a change after the node keeps the names. Any change before the node gives new names.
  - Why: the model reads the original media, not a proxy. Thus a new proxy and a change of `use_proxies` keep the names.
  - A need lists only the names that the store does not have.
- `editor::mask_made` runs `Env::subject_masks` for each need and puts the maps into the store.
- In a GUI, `Live::measuring` makes the maps first (`editor::mask_looks`). The edit then finds them in the store.

**A track.** `grade.mask.track` goes through `editor::mask_track`:

- The subjects are those with clicks that are on, on the reference frame (`grade_masks::clicked_subjects`).
- `mask_track_plan` gives the picture that comes into the corrector on all the frames of the track.
  - It is the plan of `solo_plan` over a range of frames. The grade keeps its keyframes, and the renderer resolves them on each frame.
- Each frame of the clip that the track reaches gets a `MaskMap` with `from`, the frame of the clicks that its track started from.
  - `grade_masks::track_start` gives that frame: the nearest frame with clicks of the subject between the reference frame and the map, else the reference frame.
  - `TrackNeed::later` lists the frames with clicks of each subject that the track reaches, with their clicks.
  - The track replaces the maps of the frames that it reaches. It joins its frames to `tracked` and to `current`.
  - A retimed clip can show one frame of the clip on more than one frame of the timeline. The first of them that the track reaches gives the map.
- A frame with clicks and no map of their subject gets the map of the clicks again (`editor::click_maps`, `TrackEdit::needs`).
- The name of a tracked map is a digest of the model, the input of the node and the clicks of its subject. It also holds its own frame and the frame of the clicks.
- `TrackNeed` lists the names with their frames in the plan. `editor::mask_tracked` runs `Env::subject_tracks` when the store lacks a name.
  - `Env::subject_tracks` gives the maps of each frame as it makes them. `mask_tracked` puts them into the store at once.
- In a GUI, `Live::measuring` tracks first, as a job with progress and a cancel (`editor::mask_track_looks`). The edit then finds the maps in the store.
- `masks::RULES` holds the rules that the runs measure later. Until then they are vidcut's choice:
  - `joins`: a positive click on the mask of a subject goes to that subject.
  - `clicked_stays`: a frame with clicks of a subject keeps the map of its clicks.
- The edge of the mask is `MASK_CUT` in the key shader.

**The track before an export.** `grade.mask.retrack` goes through `editor::mask_retrack`:

- It finds the masks with red frames (`MagicMask::stale`) on the clips of the open timeline that are on.
- For each mask, it makes `grade.mask.track` edits from the reference frame. They reach the last red frame after it and the first red frame before it.
- The result counts the frames that are no longer red.
- `session::masks_first` tells if an export or a render makes a picture and finds red frames.
  - Headless, `export.start` and `render.start` then apply the retrack as its own step (`session::tracked_first`).
  - In a GUI, `Live::track_first` runs the retrack as a job. When its edit is done, `Live::start_after` starts the export or the render.
- The report gets the note of `session::masks_note`. In a GUI, the `notes` of the `Job` carry it to the reply.

**The Matte Finesse.** `grade_masks::finessed` checks the values of `grade.mask.set` and rounds them. A change makes no need and outdates no frame.

- `grade_masks::checked` checks the same ranges for a whole mask, from `grade.set` or a project file.

- `finesse_into` in vidcut-av changes the key on the GPU after `fs_mask_key`:
  - `fs_key_morph` takes the lowest or the highest value under the shape. Mode gives the passes, and Iterations repeats them.
    - `MATTE_RADIUS_STEP` gives the size of the shape from Radius and the frame width.
  - `spread_into` blurs the key with the passes of the Key Input blur. `MATTE_BLUR_STEP` gives the sigma.
  - `fs_key_levels` applies In/Out Ratio, then Black Clip and White Clip.
- A node whose only key is its Magic Mask takes the key with no join (`KeyFold::alone`).

**The palette.** `Workspace::magic_mask_body` draws the Magic Mask palette of the Color page (`GradePalette::MagicMask`):

- Each control sends one of the requests above. `MaskPalette` keeps the click tool, the selected click and a dragged click.
- Before a request that makes a map, `Workspace::mask_ask` finds the model of the maps (`mask_looks`, `mask_track_looks`).
  - When this computer does not have that model, the palette asks to download it (`Wanted::Mask`, `Workspace::ask`).
  - The request goes with `download` only after a yes. After Not Now, the request does not go.
- `Workspace::mask_controls` draws the clicks of the frame in the viewer. It maps them with the `Framing` of the Window palette.
  - A click adds a click of the tool, and selects it. A drag away from a dot adds a click at the press (`Workspace::mask_click`).
  - A drag of a dot moves its click, and `grade.mask.set` goes when the mouse button comes up.
- The Overall Track bar draws `tracked` in red and `current` in blue over it (`magic_mask::overall`).
- `magic_mask::ruler` draws the time ruler above the rows. A click or a drag on it sends a `player.seek`.
  - `magic_mask::label_step` gives the frames from one label to the next. The labels use `source_timecode`, as the Thumbnail timeline does.
  - The ruler and the bars are in the last column of the grid, which takes the rest of the width of the list.
- A track button sends the track, then a `player.seek` to its end frame (`magic_mask::track_end`).
  - Track Forward does nothing while `current` reaches from the reference frame to the end of the clip (`magic_mask::tracked_on`).
  - Track One Frame finds its `length` and its frame from `current` and the reference frame (`magic_mask::one_frame`).
  - The jumps to the first and the last frame stop at click frames and at the ends of `current` (`magic_mask::stop`).
  - Stop Tracking cancels the jobs of kind `mask_track`.
- While other rows stay, the delete button of a row also sends a `player.seek` to the frame of the click. A right-click opens Delete Stroke.
- A change of Quality also sends a `player.seek` to the reference frame.
- Mask Settings hides the right half (`MaskPalette::hide_settings`).
- The right half draws Quality and the Matte Finesse (`magic_mask::mask_settings`).
  - The round arrow next to Quality sends the reset.
  - `MaskPalette` holds a changed value while the mouse button is down. Then `grade.mask.set` goes with the changed fields.
- Mask Overlay is a switch of `MaskPalette`. `Workspace::mask_overlay` gives the clip and the node.
  - The node counts the nodes of all the node stack layers (`Grade::stacked_node`).
  - `Viewer::sync_overlay` hands them to the viewer thread. That thread sets `overlay` on the `Placed` of the clip.
  - Such a clip takes `Graded::overlaid`: the passes up to the tap of the node, then `Pass::Tint` with its key (`fs_mask_tint`).
- The Delete key deletes the selected click (`Workspace::delete_mask_click`).
- With a paint tool, `Workspace::paint_controls` draws the brush ring and keeps the points of the drag (`Drawing`).
  - When the button comes up, `Workspace::mask_paint` sends the stroke. `brush_width` gives the width from the knob.
  - `MaskPalette::page_changed` puts back Add Click after a change of page.
- The menu of the palette title has the clear items and Show Strokes (`magic_mask::mask_menu`, `Workspace::mask_menu_act`).
  - Clear Selected Stroke from In to Out reads the selected click (`Workspace::mask_choice`).
  - Clear All Strokes from In to Out sends the In and the Out of the timeline as `from` and `to`.
  - Show Strokes is `MaskPalette::hide_strokes`. While it hides the clicks, `Workspace::mask_controls` draws no click and adds none.

**The model.** `AvEnv::subject_masks` renders the frame of the plan in float with `floats_sized`. Then `mask::find` in vidcut-av runs SAM 2.1:

- `net::Net` runs the image encoder, the prompt encoder and the mask decoder in vidcut's own GPU kernels (`compute`).
  - `weights::Torch` reads Meta's checkpoint. `mask::kernels` adds windowed attention, the window partition and the scale to the input square.
- The input is the picture clamped to 0..1, scaled to the square with the bicubic filter of `bicubic::taps`, and normalized.
  - Meta's video code rounds the scaled picture to 8 bits. vidcut keeps it in float ([AGENTS.md](../../AGENTS.md), rule 1).
- One encode serves all the subjects of the frame. Each subject gets one decode with its clicks.
- The choice of the output is the choice of SAM 2.1 (`pick`):
  - With one click, or none on a tracked frame, the output with the best predicted overlap.
  - With more clicks, the first output when it is stable, else the best one.
  - With a negative object score, no mask.
- `mask::NET` keeps the loaded model for the next frame. A need of another `mask::Size` loads that model in its place.
- The model runs only on a GPU. `mask::gpu_checked` refuses a map or a track before the model loads:
  - with `gpu.acceleration` off,
  - with no GPU, or with an adapter that runs on the CPU (`wgpu::DeviceType::Cpu`).
  - Why: on the CPU, the model is too slow to use.
  - The error says that the Magic Mask needs a GPU. The GUI, the CLI, IPC and MCP give the same error.
  - Without a GPU, the GUI asks for no model download. It sends the request, and the request gives the error.

**The track engine.** `AvEnv::subject_tracks` gives a `mask::Run` to `mask::track`:

- `mask::Pictures` renders the frames of the plan in float (`VideoFrames`). `mask::track` keeps them in GPU memory (`Handoff::Held`) on the shared offscreen GPU.
- Each way starts a new `mask::Track` from the frame of the clicks. The way forward comes first.
  - Forward tracking decodes the next frame on a helper thread while the GPU runs the current frame.
  - The way back reads parts of at most `PART_BYTES` forward. Then it gives the frames of each part to the model in reverse.
- `Track::start` encodes the frame of the clicks. `Net::first` decodes each subject with its clicks and remembers the result.
- `Track::next` encodes the next frame. For each subject, `Net::next` recalls the memory, decodes with no clicks, and remembers the result.
  - On a frame of `mask::Later`, the subject gets a new `Bank`. `Net::first` decodes its clicks there, as on the frame of the clicks.
  - Thus a map from a later frame is the same as the map of a track that starts there. `editor::track_remake` can make it again from that frame.
- `Run::clip` is the frame count of the clip. The model normalizes the positions of the object pointers with it, also for a track with a `length`.
  - Why: a track from the reference frame and a remake from a later frame then give the same maps.
- Each subject has its own memory, a `Bank`. One encode of a frame serves all the subjects.
  - The memory holds the frame of the clicks and the last six frames, each as features of 64 × 64 × 64.
  - Those features stay in 16-bit floats when `SHADER_F16` is on, and in 32-bit floats otherwise.
  - It also holds the object pointers of the last 16 frames: one token of the decoder of each frame.
- `Net::recall` is the memory attention of SAM 2.1: four layers, with rotary positions (`kernels::rope`) on the features.
  - The features of the frame attend to themselves, then to all the memories and the object pointers.
- `Net::remember` encodes the mask of the frame with the features of the frame into a memory (`kernels::memory_mask`).
  - The mask of the frame of the clicks is cut at 0. A tracked mask goes through a sigmoid.
  - With a negative object score, the memory gets an empty mask and the no-object pointer.
- The global blocks of the image encoder and the memory attention use fused attention (`kernels::attend`).
  - They run `flash_coop_source` with cooperative matrices or `flash_source` with 16-bit float shaders (`flash_fits`).
  - Without 16-bit float shaders, they fall back to `kernels::attend_gemm`, because 256 channels fill `ops::SHARED` in 32-bit float.
- `tracking::Shown` reports the frames done. A cancel stops the track between two frames.

**The store.** `masks::put` writes a map to the memory cache and to the `masks` folder of the disk cache (`disk_cache::Kind::Masks`).

- `masks::get` reads the memory cache first, then the disk. The memory cache is a `lru::ByBytes` with the limit `MAPS_BYTES`.

**Current names.** `editor::masks_refreshed` gives each map the name that `mask_names` gives now. The model, the frames and the tracks stay.

- `Editor::apply` runs it after each edit. Thus the project holds current names, also after a change before the node.
- An export, a frame render and a scope run it on a copy first (`session::masks_made`). Then `masks_remade` makes the missing maps.
  - Why: the export does not take the names in the project as current. A project changed outside the editor can hold old names.
- It renames the masks one at a time until none is stale. A rename can make the masks after it stale.
- It also reads each compound clip that plays, opened alone in a copy. It puts the renamed pictures back into the compound.
- The viewer runs it on its copy of the project before each plan (`Live::make_masks`).
  - It makes the missing maps on the thread `vidcut-masks`. Then `Msg::MasksMade` loads the plan again.
  - The plan names only the maps that the store has (`editor::masks_made_only`). Thus a new map changes the plan, and the player draws the frame again.
  - A map that the store does not have yet keeps its place with the name `masks::UNMADE`. The `Mask` pass leaves it out.
  - Why: the frame still has a map, so it is not `unmapped`. Until its maps are made, its mask is 0, and not the whole frame.
  - A map that failed is not made again until a preference changes (`MASK_FAILS_KEPT`). The viewer shows a notice.
  - Why: a change of `gpu.acceleration` can remove the cause of the fault.

**Lost maps.** The disk cache limit can remove a map. `editor::mask_remakes` lists the maps that the store does not have. The export makes them again.

- It makes one plan for each frame, with all the missing subjects of that frame.
- It skips a clip that is off, a frame outside the clip and a node with no input. Such a map does not show.
- For tracked maps, `track_remake` makes one `TrackNeed` for each frame of clicks that has a missing map in the clip.
  - Its frames go from the first to the last map of that track, with the frame of the clicks. These are the frames of the first track.
  - Why: the model takes fewer object pointers on a track of fewer than 16 frames. A shorter track gives other maps.
  - A trim can take some of these frames out of the clip. Thus the plan reads a copy of the clip that covers them (`widened`, `Clip::walk`).
  - The track runs again from the frame of the clicks, because each tracked map needs the memory of the frames before it.
- It also reads each compound clip that the export plays, opened alone in a copy of the project (`ops::compound::open_alone`).
- It lists only maps whose names are current (`mask_names`). Thus it never makes a map from a new picture under an old name.
- A split gives each part all the clicks and maps. A frame outside a part gets no new map (`mask_maps`).
  - A split, a trim or a slip changes the clip, so its masks get new names. A move does not.
- `grade_masks::checked` lets a map name be only a digest. Thus a name from a project file stays in the `masks` folder.

**The key.** `Grade::at` keeps only the maps of its frame. `key_steps` adds `KeySource::Mask` after the windows and the qualifier.

- `Pass::Mask` names the maps of the frame (`Masking`). `mask_into` in the screen puts them into one storage buffer.
- `grade_masks::stroked` checks each stroke of `grade.mask.paint`, and `grade_masks::checked` checks all the strokes of a mask.
  - `MOST_STROKES` and `MOST_POINTS` hold the work of the shader, as `MOST_CLICKS` holds the clicks.
- `Grade::at` also keeps only the strokes of its frame. `Masking` carries them, and `stroke_cells` puts them after the maps.
  - Each stroke has its points in frame pixels, its half width, its value and a box around it.
- A frame with no map and no stroke gets no `Pass::Mask`. Its mask is the flat key 1 (`whole_mask`), as measured.
  - With a stroke, the pass starts from 1 (`Masking::whole`).
- `fs_mask_key` maps each pixel to the frame, samples each map bilinear and gives 1 where a map is above `MASK_CUT`.
  - Then it walks the strokes. `stroke_distance` gives the distance to the middle line, and a one-pixel edge gives the cover.
- A `Pass::KeyFold` then applies Invert Mask and folds the mask into the key of the corrector.

**Checks.** The scripts and results are in the sam2 folder of the test data.

- On the same input, the masks of vidcut and Meta's network overlap 0.9997 (tiny) and 0.9999 (large) on average.
  - The worst overlaps are 0.9966 (tiny) and 0.9979 (large).
- The cases are 61 objects of the 30 videos of DAVIS 2017 val, on frame 0. Each object has one positive click.
- A track on the same input gives the masks of Meta's video predictor: average overlap 0.9994 (tiny) and 0.9997 (large).
  - The cases are 12 frames of blackswan, and two objects on 12 frames of bike-packing. The worst overlaps are 0.9988 (tiny) and 0.9982 (large).
  - Meta's predictor keeps its memories in bfloat16. vidcut keeps them in 16-bit float when `SHADER_F16` is on, and in 32-bit float otherwise.
- Two positive clicks, a negative click and an edge click overlap 0.9980 or more on average (tiny) and 0.9998 or more (large).
- One frame each of five clips from 720 × 480 to 3840 × 2160 overlaps 0.9999 on average, with worst overlap 0.9994.
- On the 30 videos, vidcut's tracks score a J&F of 70.1 (tiny) and 75.5 (large), against 68.0 and 76.7 for Meta's run.

## In a GUI

- `Live::measuring` lists the media (and audio streams) of the clips that the two edits name.
- `Live::duck_measure` does the same for `track.set` with `duck`: the files of the sources of the ducking (`duck::patched`, `duck::sounds`).
- `Live::loudness_measure` measures each clip of `clip.normalize` alone. `AvEnv` keeps each loudness by its plan (`LOUD`), and the edit reads it there.
- A `vidcut-measure` thread at job priority measures into the memo and disk cache of `AvEnv`, and yields to playback. Then it sends `Msg::Measured`.
- The session thread then runs the edit on the project as it is at that time. The measurements of the edit return at once.
- The `analyze` methods run whole on a job thread, through `Live::project_task`.
- Headless, the edit measures inside its transaction.

**Why** measure first: the session thread answers each request and runs the players. A decode of a whole file there would hold up both ([live](live.md)).

## Transcription

Create Subtitles from Audio (`subtitles.transcribe`) splits in the same way.

How it hears:

- `hear: mix`: the editor flattens the range of the tracks heard into one channel at 16 kHz (`RATE`), as an export mixes it, without ducking.
  - `heard_tracks` gives the tracks heard: the `tracks` of the request, or the tracks that playback hears.
  - The editor asks `Env::transcribe` for what was said. `transcribe::transcribe` hears the mix with the prebuilt library of transcribe.cpp, through the `transcribe_cpp` crate.
- `hear: media`: the default over the whole timeline, for a model that times words (`hearing`).
  - `clip_speech` reads the transcript of the file of each heard clip, as `media.transcribe` keeps it.
  - It transcribes a transcript that is missing, or that another model or language made (`Asked::made`).
- `hear: transcript`: it takes the transcript that each file has, whatever made it. It transcribes only a file with no transcript.
- For `media` and `transcript`, it places the words through each sound clip (`analysis::words_between`).
  - Where two tracks have the same word at the same time, the word of the first track stays (`first_heard`).
  - The cues get one `Speech`, in the times of the range. The words of Re-time come in the same way.

```mermaid
flowchart TD
  req["subtitles.transcribe"] --> plan["the range's mix<br>16 kHz, one channel"]
  plan --> env["Env::transcribe<br>AvEnv, memo HEARD"]
  env -- "miss" --> files["transcribe::missing, download<br>models folder in the cache dir"]
  files --> mix["AudioMix: the samples"]
  mix --> vad["Silero VAD on the CPU<br>speech stretches"]
  vad --> pieces["transcript::pieces<br>up to transcribe::longest_piece"]
  pieces --> asr["the model on the GPU<br>Vulkan or Metal; the CPU when off"]
  asr --> said["Speech: what was said, with its times"]
  said --> cues["transcript::cues<br>sentences, lines, spread"]
  cues --> track["ops::subtitles::add_cue<br>the highest subtitle track"]
```

**The catalog** (`catalog`, in `crates/vidcut-core/src/catalog.rs`):

- It holds each model and speech service of vidcut.
- A `catalog::Model` has its id, its files, the languages of its metadata, its kind of times and its limits. A paid service also has its price. `SpeechModel::times_words` reads the kind of times there.
- A `catalog::File` is pinned by its URL with the revision, its size and its SHA-256. The library of transcribe.cpp is pinned there too (`catalog::RUNTIMES`).
- `models.list` gives the catalog, and whether this computer has each file (`catalog::Model::json`).
- `models.check` checks one model ([tools](../tools.md)):
  - It gets the files ready, and checks the SHA-256 of each (`models::verify`).
  - It loads the model (`models::inspect`). FlashVSR+ loads onto the GPU, as AI Slow does, and goes when nothing else uses it (`flashvsr::inspect`).
  - `catalog::differences` compares what transcribe.cpp reports with the catalog. A difference is an error.
- [model-catalog.md](../todo/model-catalog.md) has the open work.

**Model files:**

- They are in the `models` folder of the cache dir (`paths::models_dir`).
- `transcribe::needed` tells which are not there: the library of transcribe.cpp, Silero VAD (`transcribe::SILERO_VAD`) and the speech model.
- Without `download`, the request fails with DEPENDENCY, and tells what it would fetch.
- `models::fetch` reads each file through the HTTPS of FFmpeg (`avio_open2`).
  - It continues from the `.part` file of an earlier fetch. It holds `temp::lock` on the target. Why: two processes do not write one file.
  - It keeps the file only when its size and SHA-256 match.
- `model_file` and `vad_file` name files instead.
- Voice Isolation's model (`isolate::DPDFNET`) is pinned and fetched in the same way (`isolate::get_ready`). The live session fetches it in a `Step::Measure` before the edit. The GUI asks first (`Workspace::isolation_prompt`).
- Ducking by speech needs the library of transcribe.cpp and Silero VAD. The GUI asks before a `track.set` that needs them (`Workspace::duck`).
- The GUI's dialog (`Workspace::speech_window`) asks `transcribe::needed` and `transcribe::short_of_memory` before it sends the request. Thus it can ask before a download, and warn before the run.
- `transcribe::get_ready` gets the files before anything is heard. These requests take `download` for it:
  - `subtitles.transcribe` and `subtitles.retime`
  - `edit.ripple_delete_silence` and `analyze.silence` with `detect: speech`
  - `track.set` with a `duck` by speech, and `export.start` of a timeline with one

**transcribe.cpp's library is downloaded, not built** (`catalog::RUNTIME`):

- It is the prebuilt bundle that transcribe.cpp publishes for this system: Windows and Linux on Vulkan, macOS on Metal. `transcribe::unpack` unpacks it into the `models` folder.
- Each version has its own folder. After `transcribe::unpack` unpacks a version, it removes the folders of the older versions (`Runtime::older`).
  - Why: vidcut loads only the version in its catalog. An older folder only takes space.
  - A folder of a newer version stays, for a newer vidcut on the same computer.
- `crates/transcribe-cpp-sys` stands in for the crate of that name, and the workspace patches it in. It holds the bindings of the crate, rewritten by `scripts/transcribe-sys.py`.
- Thus each function calls the library that `transcribe::start` loads (`transcribe_cpp_sys::load`). The library then starts the backends beside it.

**Finding the speech:**

- `find: sound` (the default): the stretches louder than `sound_db` that `transcript::sounding` finds in the levels, parted by quiet.
- `find: voice`: the stretches of Silero VAD. `missed_singing` warns when this keeps little of a range that is mostly loud.
- `find: none`: all of the audio as one stretch. The pieces then part it where it is quietest. A paid service gets it with its silences.
- A kept transcript records how it was found, and at what level (`Speech::found`, `Asked::level`). `Asked::made` uses it again only for the same `find` and level. The memo of the mix heard (`heard_key`) also keys on them.

**Pieces:**

- A model hears one piece at a time. `transcript::pieces` puts the speech stretches together, with padding, up to the longest piece.
- It ends a piece at the longest pause in its second half. A stretch longer than a piece is cut where the sound is quietest.
- The times of each piece shift back by its start.
- The longest piece goes first. The language that it finds goes to the other pieces.

**Why** this piece length (`transcribe::longest_piece`):

- The memory of Qwen3-ASR grows with the length that it hears. Thus its pieces are sized from the memory of the GPU (`Gpu::memory_mb`).
- A model without times needs short pieces to place its words.
- Whisper large-v3 loops in long pieces ([gotchas](../gotchas.md#transcribecpp-and-its-models)).

**The GPU:**

- It is the GPU that `gpus::in_use` names, found among the devices of transcribe.cpp by its PCI slot or name.
- A failure to load there falls back to the CPU, with a warning. `gpu.acceleration` off puts the model on the CPU.
- No CUDA. Why: its backend and the NVIDIA runtime add hundreds of MB.

**Cues:**

- `transcript::cues` breaks the words into sentences and at pauses. It splits a sentence that is too long for one cue into even parts, and wraps the lines.
- Words carry the times of the model. For a model without times, `transcript::spread` spreads its text over the speech of its piece ([spec D62](../spec/subtitles.md#decisions)).
- `transcript::cues` keeps the start of each word in its cue (`Made`).
- `subtitles.time_words` (Synchronize Word Timings and Update Word Timings) hears the span of the cues ([spec D70](../spec/subtitles.md#decisions)).
  - `retime::word_starts` matches the words of the cues to the words heard, in order, by their longest common runs.
  - `subtitles::fill_times` spreads the words left between their matched neighbors, by characters.
- `subtitles.set` can give new text with another number of words. Then its words come again from the transcripts of the files of the clips (`clip_speech`, without a new transcription). Else they spread ([spec D70](../spec/subtitles.md#decisions)).
- Parakeet Ultra is the default (`SpeechModel`). It gives real word times. The word times of Qwen3-ASR are estimates.

**Transcripts of media:**

- `media.transcribe` hears one sound stream of one pool item alone: the Source Tape's plan of the item (`render::tape`), at 16 kHz, mono.
- `Env::transcribe_media` keeps the `Speech` as JSON with the other measurements of the file.
- A file can have one transcript for each sound stream, model and group of settings. `transcripts::key` is a hash of the model, the language, how speech was found, the sound level and the speaker model.
- The name of the file ends with "words", the stream and the key. A new transcript with the same key replaces it.
- The transcript is stamped with its origin. Thus a changed file has no transcript.
- `Env::transcripts` lists the transcripts of a stream, newest first (`transcripts::Kept`). `Env::remove_transcript` removes one file. The kept replies of the paid services stay.
- `transcripts::made` finds a transcript that the model and language asked made (`Asked::made`). `SpeechModel::title` names the model in both.
- Only a transcript with word times is kept (`transcript::spoken`). A model known not to time words (`SpeechModel::times_words`) is refused before anything is heard.
- The `transcribed` set of the core, the mark in the pool, comes from one read of the folder (`env::transcribed`).

**The words that a project takes:**

- `Media::words` keeps a `ChosenWords` for each stream: the main transcript, and the changes (`WordsChange`). Without a main transcript, the newest is the main (`transcripts::main`).
- `transcripts::chosen` puts the changes over the words of the main transcript. A change replaces each word whose middle is in its time.
- `transcripts::read` gives these words. Subtitles, cutting by words and `analyze.words` read them.
- `media.words.set` puts a change (`transcripts::put`).
  - A new change cuts the older changes that it covers in part. A cut part with no words joins the new change.
  - Going back to the main transcript removes each change that the time touches.
- Words taken from a transcript (`transcripts::taken`) keep their times when these are between the words around the change. Else they fit into the time of the change. Thus the words stay in order.
- Typed words keep the times of the old words when the count is the same. Else they share the time by their length (`transcripts::typed`).
- `transcripts::differences` compares these words with each transcript, word by word (`align`):
  - Two words match when their text is the same, without capitals and the punctuation around them.
  - The times only keep the match near (`NEAR`). Why: transcripts can time the same words differently.
  - After words that do not match, the next match must be two words in a row, within `LOOK` words.
  - Words that do not match make a difference. Each choice gives its text and the transcripts that heard it.
- `analyze.words` gives the transcripts and the differences of each media (`transcripts`, `differences`).

**Speakers:**

- `speakers` gives each word a speaker (`Word::speaker`).
- With a local model, `transcribe::speakers_of` takes the speaker turns of the file from a speaker model.
  - `transcribe::speaker_file` picks it by `SpeakerModel` and the language: the language asked, else the language that the speech model reports.
  - Automatic picks MOSS (`transcribe::MOSS`) for the languages of `catalog::MOSS`, else Sortformer (`transcribe::SORTFORMER`).
  - MOSS is a transcription model run with diarization on. `moss_turns` keeps only its turns.
  - The picked model needs `download`. A MOSS that fails stops the run, and the error points to Sortformer.
- `transcript::give_speakers` gives each word the turn heard over most of it. A word outside each turn gets none.
- `Speech::speakers` names the run that numbered the speakers (`transcribe::run_id`).
- The project's `Speakers` makes the speaker of a file a person (`Speakers::person`). In order:
  1. a word assigned to someone
  2. else the link of the voice (`speakers::voice`)
  3. else the own person of the run (`speakers::heard_person`)
  - Thus the speakers of one paid run over several files are one person each.
- `clip_speech` numbers the people of the range in order. `transcript::cues` ends a cue where the number changes (`Made::speaker`).
- `analyze.words` gives each word its speaker, person, name and `file_time`. `speakers.assign` takes these.

**Voice signatures:**

- `crates/vidcut-av/src/voices.rs` computes L2-normalized speaker embeddings (`voices::Signature`) with WeSpeaker CAM++ (`catalog::WESPEAKER`, run through `tract_onnx`).
- `voices::speaker_spans` extracts clean non-overlapping speech spans for each speaker, trimming edges where two speakers overlap.
- `voices::extract_from_pcm` computes 80-bin Kaldi Mel filterbank features with per-chunk mean normalization and averages duration-weighted chunk embeddings.
- Local transcription computes `Speech::signatures` from the decoded 16 kHz PCM in memory. For kept transcripts without signatures, `Env::voice_signatures` decodes through `AudioMix` (`voices::extract_from_plan`) and caches results in `VOICE_SIGS` (`Lru`) and `disk_cache`.
- `voices::Library` stores cross-project Known Voices (`voices::KnownVoice`) in `voices.json` beside `preferences.toml`.
- `voices::match_speakers` runs per-clip optimal one-to-one assignment (`voices::best_assignment`): first against `Library`, then against running centroids of speakers in other clips.
- `media.transcribe`, `subtitles.transcribe` (with `speakers` on) and `speakers.match` apply those links, names, colors and unlocked subtitle cue updates through the history.

**Paid services:**

- `speech_api::transcribe` finds the speech of each file as a local model does (`transcribe::find_speech`).
- It joins the padded stretches of the files end to end, with quiet between them. A `Piece` maps a time back to its file. A word timed in the quiet is dropped (`where_in`).
- It writes FLAC with the encoder of FFmpeg (`write_flac`), and uploads it with `ureq` on a `vidcut-upload` thread. Meanwhile the job reports `Stage::Uploading` and `Stage::Waiting`, and a cancel stops the upload.
- xAI takes all of the audio in one multipart request (`xai_fields`).
- Gemini takes only the language codes that Google lists for its API (`catalog::GOOGLE_LANGUAGES`). It goes through its Files API and Interactions in one request.
  - The upload is used when Google reports it `ACTIVE`.
- Files of different channel counts are refused. Why: one request carries one count.
- `Env::transcribe_files` lets `clip_speech` and `media.transcribe` send each missing file in one run. With `speakers`, they send each heard file again. Why: the files then share speaker numbers.
- The editor refuses without `send` (`upload_check`). It gives the duration, the size (`transcript::upload_mb`, each channel counted) and the cost (`transcript::cost`).

**Limits and where they come from:**

- The limits of a model are in its `catalog::Model`, each with its source (`catalog::Source`). A source is the documentation of the maker, the model file, vidcut itself, or not recorded.
- `catalog::check` compares the values of a job with the limits of its model. A hard limit gives a refusal. A cap or a soft limit gives a warning.
- `Measure::direction` gives the direction of a limit:
  - `Direction::Most`: the value must not be above the limit.
  - `Direction::Least`: the value must not be below the limit, for example the GPU memory of a speech model.
  - `Direction::Reached`: a count of the result, for example the speakers. At the limit, more people can share one number.
- `speech_api::transcribe`, `upscale::unfit`, `transcribe::short_of_memory` and `transcript::channels_of` call it.
- `SpeechModel::longest_secs` and `SpeechModel::max_speakers` read the limits of Gemini from `catalog::GOOGLE`. `SpeakerModel::max_speakers` reads Sortformer's from `catalog::SORTFORMER`. `models.check` compares that with what transcribe.cpp reports.
- The editor and the GUI refuse an xAI file with more channels than `catalog::XAI` allows, before they ask for `send`.

**Kept replies:**

- The text of a reply is kept in `speech-replies` in the cache dir (`speech_api::replies_folder`).
- `reply_key` is a SHA-256 of the company, the settings of the request with their keys sorted, and the 16-bit samples of the audio.
- A request with the same settings and audio reads the kept reply and sends nothing. It needs no key, and its `notes` say so (`Speech::notes`).

**Keys:**

- `services::key` takes the key from `XAI_API_KEY` or `GEMINI_API_KEY`, else from the system keychain through `keyring` (service `vidcut`).
- `services.set_key` writes the keychain. The command log keeps only its `service`. The CLI reads the key from standard input.

**Words:**

- `analyze.words` with `media` or `clips` reads those transcripts, and hears nothing.
  - `media`: the first stream transcribed, unless `stream` is given. `clips`: the own stream of each clip.
  - A word lands on a clip through its source range and speed when its middle is inside the clip (`analysis::words_in`).
- Without `media` or `clips`, it hears the mix of the timeline, as `subtitles.transcribe` does. It returns each word that `transcript::spoken` kept, at its frames (`transcript::word_frames`).
- It refuses a model whose times are phrases or none. Why: spread estimates are not word times.
- `edit.ripple_delete_words` takes the spans of the words out through `ops::cut_ranges`. This closes the gap, with ripple on or off ([spec D63](../spec/text-editing.md#decisions)).
  - With `quiet`, each edge first moves to the quietest frame boundary nearby (`analysis::quietest`), from the levels of the clips heard there.
  - The words around bound this move: no further than a third into a word inside the cut, and outward only to the next word.
  - The core first measures the levels that it does not keep yet, on a job (`Live::measuring`).
- `transcript::is_filler` marks fillers in the language of the transcript, or of `language`. The list comes from the project (`Settings::fillers`), else the preferences (`Env::fillers`), else the built-in list (`transcript::built_in_fillers`).

## Re-timing subtitles

- Re-time to Speech (`subtitles.retime`) moves the cues of a subtitle track to the speech of the timeline.
- It measures with the two measurements above, and decides in `retime` in vidcut-core.

```mermaid
flowchart TD
  req["subtitles.retime"] --> heard["heard_speech: each clip heard<br>Env::voice_activity, analysis::non_speech_parts"]
  heard --> line["retime::line_up<br>the speech against where the cues show"]
  line -- "words" --> asr["Env::transcribe<br>Parakeet Ultra, the whole timeline"]
  asr --> anchors["retime::anchors<br>runs of RUN words or more"]
  anchors --> levels["retime::levels<br>offset, speed, sections, words"]
  line -- "no words, clear" --> plan["retime::Plan"]
  levels -- "the first that fits" --> plan
  plan --> set["ops::subtitles::set_cue"]
```

- **Speech:** the cached voice activity of each clip on the tracks heard (`heard_tracks`), by the rule of Silero with its defaults (`SPEECH`, `SHORTEST_SPEECH`, `SHORTEST_PAUSE`). It is placed on the timeline through the clip (`Span`).
- **Lining up** (`retime::line_up`):
  - It scores each offset up to `max_offset`. The score is the cross-correlation of the speech, less its mean, with where the cues show.
  - The sum is exact, not sampled. It uses the trapezoid that each speech stretch and cue make against the offset (`Ramps`).
  - It tries speeds near 1, then a finer step around the best one. A speed snaps to 1, or to a frame-rate ratio, when they differ little over the track (`retime::snap`). A snapped speed stays only when it scores above speed 1.
  - The best offset is clear when it scores `CLEAR` times the highest other peak far from it.
- **Words** (`retime::anchors`):
  - The text of the cues and the words heard compare as lower-case letters and digits.
  - They match in order by their longest common runs, as Python's difflib does without its junk heuristic.
  - A cue whose first word is in a run of `RUN` words or more anchors at the start of that word. It also anchors at the end of its last word, when that word matched in the same run. Else the cue keeps its length.
- **Levels** (`retime::levels`) fit the offsets of the anchors: the start of the word less the start of the cue. In order:
  1. their median
  2. a Theil–Sen line, with its speed snapped as above
  3. sections, where a run of anchors in a row moves away from the offset of the last section
  4. each anchored cue at its words, and the other cues as in their section
  - The first level that puts most anchors within `FIT` wins. Under `MIN_ANCHORS`, the words decide nothing, and a clear offset from the speech stands.
- **In a GUI:** Re-time runs as a job (`Step::Encode`) on a copy. Thus the VAD and the transcription run off the core's thread. The edit then finds both cached.

**Why** the speech first, not the words: where speech is does not depend on its language. Thus a translated file lines up as well as the original.

**Why** `CLEAR`: it was set on the NASA press conference and its captions (nasa-roman-presser in the media manifest), in 5-minute windows.

- The one window with a wrong offset scored 1.09 times its next peak. The last, short window scored 1.07 with a right offset.
- The other windows scored 1.38 or more. The whole file scored 2.03 at +2.94 s, and the words of Parakeet Ultra put it at +3.02 s.

## Caches

- An `Origin` is the path, size and modification time of a file (`fingerprint::origin`). Its name names the cache file.
- Its text is stamped into the file (`Origin::stamp`) and checked on read (`Origin::check`). Thus a changed file misses.
- The cache dir is `dirs::cache`.

| What | Where | Key |
|---|---|---|
| tiles of the timeline and the pool, 24 pool pictures of each video media | `thumbs` (`thumbcache`) | origin, size, frames or picture count, input color space, Alpha Mode of a file with alpha, input LUT |
| waveforms | `waveforms` | origin, channels |
| audio levels, voice activity, picture stats | `analysis` (`AvEnv`) | origin, stream or picture count |
| the boxes of the faces of a range | `analysis` (`AvEnv`) | origin, the model and its sizes, the `Look` |
| the motion of the camera in a clip (`Shake`) | `analysis` (`AvEnv`) | origin, the digest of the plan, the mode, the frames |
| the maps of the Magic Mask | `masks` (`masks::put`) | the digest of the model, the plan and the clicks |
| sound matches of two files | `analysis` (`AvEnv`) | both origins |
| transcripts (`media.transcribe`) | `analysis` (`AvEnv`) | origin, stream |
| light, for HDR metadata | `analysis` (`light::cache_in`) | origin, input color space |
| proxies | `proxies` in `playback_files.folder` (`PlaybackFiles::proxies_in`): in the project's folder unless set (in the cache dir without a project); an absolute folder is shared by each project | content (`paths::proxy_origin`), size, codec, input color space |
| render cache | `render-cache` beside the proxies, unless `playback_files.render_cache` is set (`PlaybackFiles::render_cache_in`), with a `.keys` file for each video | the piece of each frame, the size, the codec and the colors ([playback](playback.md#the-render-cache)) |
| GPU encoders that work | `encoders.json` (`export::detected`) | FFmpeg, system and GPUs |
| proxy codecs the GPU decoder plays | `plays.json` (`export::plays`) | the same, per GPU |
| clips for decoder tests | `decoder-tests` | none |
| downloaded models | `models` (`paths::models_dir`) | file name, checked by size; SHA-256 when downloaded |
| paid speech replies | `speech-replies` (`speech_api::replies_folder`) | the company, the request's settings, the audio |

- `reset` with `keep_downloads` keeps `models` and `speech-replies`.
- `Tiles::evict` drops kept pictures past the memory budget of the tile cache.
- The disk cache holds the levels, voice activity, picture stats, sound matches, boxes of faces and the motion of the camera. The `cache` setting limits the disk cache.
- Each `AvEnv` keeps a few results and transcripts in memory (`Memos`). One request can ask for the same file many times.
  - An `AvEnv` lives for one request or one job. Its results leave the memory when it ends.
  - The disk cache can refuse a result. The next request then measures that file again.
- The core holds the measurements of ducking for the open project ([playback](playback.md#sound)).
- An export keeps the light of its files in memory only while it chooses its metadata (`Lights`). Each piece of the plan asks for the light of its file.
- A job gives some results to the edit after it. These maps hold those results, and each is an `Lru` of a fixed size:
  - `HEARD` and `PAID`: the last transcriptions. A new transcription costs minutes or money.
  - `LOUD`: the loudness of a plan.
  - `MADE_WITH`: which proxy a job wrote, and how. When this map is full, the report of the oldest proxy does not have this line. If a later codec of Automatic made that proxy, its edit encodes it again.

### The disk cache limit

`disk_cache` keeps what vidcut can make again under one limit:

- the folders of `disk_cache::Kind`: `thumbs`, `waveforms`, `analysis`, `decoder-tests`, `render-cache`, `masks`
- the proxies (`.mkv` files) and the render cache in the folder of playback files, when it is in the cache dir (`Policy`)

These stay, and do not count: transcripts (`words` files in `analysis`, `Kind::keeps`), the `.keys` files of the render cache, `models`, `speech-replies`, `uploads`, `encoders.json` and `plays.json`.

A file with a `part` piece in its name is still being written, and does not count. Such a file that a killed job left goes at a later listing (`UNFINISHED_FOR`).

**The limit** is the `cache` of the preferences (`Policy::limit`):

- `cache.percent` of the disk of the cache dir, or `cache.gb`. `system::disk` reads the size and free space of the disk.
- The limit always keeps a share of that disk free (`KEEP_FREE_PERCENT`).
- Without the size of the disk, a share sets no limit, and Preferences says so.

**The index** (`Index`):

- It is an `Lru` of the counted files, with the size of each file and their total. Only the GUI keeps an index.
- Its `vidcut-cache` thread builds it at startup from one listing of the folders (`disk_cache::start`). The modification times give the order. Then it pops what is past the limit.
- At each `REBUILD_EVERY`, it lists the folders again (`disk_cache::rebuild`). Why: other processes write and remove files. It does this without the lock, and keeps what the index gained meanwhile.
- A CLI process has no index. Its reads and writes go straight to the files, with no listing and no eviction.

**Reads and writes:**

- Reads go through `disk_cache::read`. `disk_cache::used` marks a file that something else reads: the proxies of a project, a proxy that `proxy.generate` finds made, a decoder test clip.
- A read moves the entry to the head. It writes the modification time once in a run. Thus the order at the next start follows use.
- A file that is not there is a miss, and leaves the index. A file that the index does not have yet joins it.
- Writes go through `disk_cache::write`. A file larger than the limit is refused with `StorageFull`, and the caller goes on with what it has in memory.
- Else the oldest entries pop until the file fits, and the file goes in at the head. Then the popped files are removed, and the file is written (`temp::write`).
- `disk_cache::added` decides the same for a file that FFmpeg wrote, and removes a file that cannot stay.
  - Then `proxy.generate` into the cache dir fails with the reason. It fails before it encodes while `disk_cache::room` is 0.
  - A decoder test clip goes through `disk_cache::added` only after its test. Thus a full disk costs the clip, not the result.
- The lock covers only the map and list of the index. Listings, reads, writes, removals and time writes occur outside it.
- A preference change (`disk_cache::set_policy`) pops what the new limit leaves out. Thumbnails turned off clear `thumbs`.
- The preferences requests give `disk_cache::usage` in `cache`: from the index in the GUI, from one listing in a CLI process. The Cache page of Preferences shows it.

**Why** an index built from the files:

- An LRU makes each operation constant time.
- An index built from the folders is right after anything else touched them: a CLI run, or a person who clears the cache.
- Until the next rebuild, a file that another process removed is a miss.

**Why** named folders, not the whole cache dir: vidcut never removes a folder that it does not know, for example a download.

**A new kind** of entry:

1. Add a variant to `disk_cache::Kind`.
2. Name its folder in `Kind::folder`, and list it in `Kind::ALL`. A variant left out of `ALL` is never counted or evicted.
3. Name its files with `Kind::file`, and read and write them with `disk_cache::read` and `disk_cache::write`.
4. A file that FFmpeg writes goes to a name with a `part` piece, and through `disk_cache::added` when it is renamed into place. Mark a file that FFmpeg reads with `disk_cache::used`.
5. Put files that must stay in `Kind::keeps`.

## Storyboards

- `storyboard::render` flattens the timeline or a range. It takes one picture per shot from the middle of each source piece, or one picture every `every` frames.
- It decodes the pictures with `FrameReader`, and writes one PNG.
- Each picture has a label with its timecode and clip, and with the track when the clip is not on V1.

## Code

- `crates/vidcut-core/src/analysis.rs`, `crates/vidcut-core/src/editor.rs`, `crates/vidcut-core/src/catalog.rs`, `crates/vidcut-core/src/loudness.rs`
- `crates/vidcut-core/src/fingerprint.rs`, `crates/vidcut-core/src/dirs.rs`, `crates/vidcut-core/src/disk_cache.rs`
- `crates/vidcut-core/src/transcript.rs`, `crates/vidcut-core/src/transcripts.rs`, `crates/vidcut-core/src/speakers.rs`, `crates/vidcut-core/src/voices.rs`, `crates/vidcut-core/src/retime.rs`
- `crates/vidcut-av/src/analysis.rs`, `crates/vidcut-av/src/transcribe.rs`, `crates/vidcut-av/src/voices.rs`, `crates/vidcut-av/src/speech_api.rs`, `crates/vidcut-av/src/models.rs`
- `crates/vidcut-av/src/stabilize.rs`, `crates/vidcut-core/src/stabilize.rs`, `crates/vidcut-av/src/lens.rs`, `crates/vidcut-core/src/lens.rs`
- `crates/vidcut-av/src/mask.rs`, `crates/vidcut-av/src/mask/net.rs`, `crates/vidcut-av/src/mask/kernels.rs`, `crates/vidcut-core/src/masks.rs`, `crates/vidcut-core/src/ops/grade_masks.rs`
- `crates/vidcut-av/src/subjects.rs`, `crates/vidcut-av/src/subjects/yunet.rs`, `crates/vidcut-av/src/subjects/retinaface.rs`, `crates/vidcut-av/src/subjects/yolox.rs`, `crates/vidcut-core/src/motion.rs`
- `crates/vidcut-av/src/smart_switch.rs`, `crates/vidcut-core/src/ops/smart_switch.rs`
- `crates/vidcut-av/src/light.rs`, `crates/vidcut-av/src/waveform.rs`, `crates/vidcut-av/src/thumbs.rs`
- `crates/vidcut/src/env.rs`, `crates/vidcut/src/paths.rs`, `crates/vidcut/src/preferences.rs`, `crates/vidcut/src/services.rs`
- `crates/vidcut/src/thumbcache.rs`, `crates/vidcut/src/live/mod.rs`, `crates/vidcut/src/storyboard.rs`
