# Order of operations and LUTs

## 13. Order of operations (pp. 287–296, 3407)

The manual gives the order in which each picture is processed, on each page, as a chart (Ch. 144, p. 3407). vidcut keeps this order for the stages that it has.

- [design](../design/README.md#picture-order) gives the order of the code. [Deviation X16](../deviations.md#x16-in-an-hdr-timeline-ai-slow-works-before-the-conversion) tells where it is different.

Resolve converts each clip into full-range, uncompressed 32-bit float data when it reads it (p. 222). All stages then work on that data.

- With no color management:
  - A value above 1 or below 0 stays.
  - A clip in RGB half and a clip in RGB float give the same values.
  - A value keeps its precision. It has no steps of 16-bit numbers.
  - Resolve does not convert the linear values of the file. They are the code values of the timeline.
- vidcut: a float picture reaches the mix with its values ([design](../design/playback.md#gpu-pictures)).

**Source processing**, for each clip:

1. Camera Raw settings.
2. Lens Correction.
3. The input goes into the timeline color space: Resolve Color Management, or the ACES IDT.
4. The input LUT.
5. Deinterlace.
6. Upscale.

Then the compositing of the Fusion page.

**Timeline processing:**

1. Edit Sizing: the Transform and Cropping values of the Inspector, and Dynamic Zoom (pp. 294–295).
2. Input Sizing: the Sizing palette of the Color page. Image Stabilization comes between Edit Sizing and Input Sizing (p. 295).
3. Fusion effects.
4. The Pre-Clip grade of a group.
5. The Open FX and Resolve FX of the Cut page and the Edit page.
6. The clip grade.
7. The Post-Clip grade of a group.
8. Speed Effects.
9. Track compositing: alpha, composite modes and opacity.
10. The timeline grade.

**After the timeline:**

1. Subtitles.
2. Output Sizing, then its Blanking (p. 296).
3. The output LUT.
4. The timeline color space goes into the output color space: Resolve Color Management, or the ACES RRT and ODT.
5. Data Burn-In.
6. The output of the Deliver page.

The display LUT of the Color page is on a branch after Data Burn-In. The output of the Deliver page does not get it.

vidcut runs the timeline grade, then the burned-in subtitles, then the output LUT. The viewer of the Color page then runs the display LUT on its own branch ([the display LUTs](#the-lut-tables)). [§8.20](color-correction.md#820-primaries-palette-pp-118-31413159) gives the facts of the timeline grade.

**Sizing:**

- Resolve combines the fit to the timeline, Edit Sizing and Input Sizing into one transform of the source (p. 287).
- Output Sizing does not go back to the source. It enlarges the picture that the earlier stages give (p. 296).

### The LUT tables

These rules are for a project with no color management. The LUT is on the node of a clip, or it is the `Input LUT` property of a Media Pool clip.

- A 3D table is trilinear. Red changes fastest, then green, then blue.
- A 1D table is linear on each channel.
- The input is clamped to 0..1 before the lookup. The values of the table and the output are not clamped.
- `DOMAIN_MIN` and `DOMAIN_MAX` have no effect.
- `LUT_1D_INPUT_RANGE lo hi` and `LUT_3D_INPUT_RANGE lo hi` apply: the place in the table is `(x - lo) / (hi - lo)`, clamped to 0..1.
  - The same rule applies when `lo` is above `hi`. A range of `1 0` reads the table backward.
  - When `lo` equals `hi`, each pixel gets the first row of the table.
- `LUT_IN_VIDEO_RANGE` compresses the input to 10-bit SDI video range before the table and its input range: `x * 876/1023 + 64/1023`.
- `LUT_OUT_VIDEO_RANGE` expands the table output from 10-bit SDI video range after lookup with no clamp: `(y - 64/1023) * 1023/876`.
- A file with both tables runs the 1D table, then the 3D table. Each table uses its own range. The 1D rows come first in the file.
- These sizes work:
  - `LUT_3D_SIZE`: 2, 3, 5, 17, 33, 65, 129 and 256.
  - `LUT_1D_SIZE`: 2, 5, 17 and 65536.
- `TITLE`, comments, blank lines and tabs are read.
- With no LUT, the input comes out unchanged, also below 0 and above 1.
- A LUT does not change the alpha of a picture. In these results, `T` is the table, `C` is the color in the file and `A` is the alpha:
  - With the Alpha Mode Straight, the result is `T(C) * A`.
  - With the Alpha Mode Premultiplied, the result is `T(clamp(C / A)) * A`. With `A` at 0, the result is 0.
  - With the Alpha Mode Premultiplied and no LUT, `C` stays where `A` is 0.

**The LUT file types** (pp. 153, 3478, 3483–3484):

- The manual names these LUT formats (p. 3478):
  - `.cube`, with a 1D table, a 3D table, or a shaper LUT. A shaper LUT is a 1D table before a 3D table.
  - the Panasonic VLUT format. Resolve reads it, and Generate 3D LUT makes it (p. 3484).
  - LUTs with metadata that marks their data as video range.
  - CLF, the Common LUT Format. It is XML, with math operations and tables.
  - DCTL. A DCTL file is a program that changes the picture.
- Resolve also reads LUTs in the Shaperlut format (p. 153).
- The right-click menu of a node has the LUT submenus 1D Input LUT, 1D Output LUT, 3D LUT, DCTL and CLF (p. 3483).
- An exported LUT, also a VLUT, can go on a clip, on a node, or in the LUT settings of the project (p. 3484).
- The developer docs of Resolve (`LUT/README.txt`) give the video range metadata as two `.cube` keywords: `LUT_IN_VIDEO_RANGE` and `LUT_OUT_VIDEO_RANGE`.
- The LUT folder that Resolve installs also has `.ilut`, `.olut` and `.dat` files.
  - The CLF files in that folder have the extension `.xml`.

The Panasonic spec of the `.vlt` format (VARICAM 3DLUT Reference Manual, Rev. 1.0, pp. 2–3):

- The file is ASCII text. Lines 1 to 4 are the header:
  - `# panasonic vlt file version 1.0`;
  - `# source vlt file "NAME"`, also with an empty name;
  - `LUT_3D_SIZE 17`;
  - an empty line.
- Each next line has the output R, G and B, as whole numbers from 0 to 4095, with spaces between them.
- The 17 grid points of each input are 0, 256, 512, …, 3584, 3840 and 4095.
- Red changes fastest, then green, then blue. The file has 4913 rows.

Resolve with a `.vlt` file:

- A value `v` of the file is `v / 4095`.
- Grid point `n`, from 0 to 16, is at the input `n / 16`. The codes 0, 256, …, 3840 and 4095 do not set the places.
- Resolve rounds the weight between two grid points to the nearest 1/256 ([gotchas](../gotchas.md#resolves-renders)).

Resolve with a CLF file (Studio 21.2.1, unmanaged timeline):

- `.clf` files load from any LUT subfolder. Shipped CLF files in the root LUT folder use `.xml`.
- Each node carries `inBitDepth` and `outBitDepth`: `8i` (255), `10i` (1023), `12i` (4095), `16i` (65535), `16f` (1) and `32f` (1).
  - Adjacent operations must share the same bit depth.
- `Matrix` takes 3×3 or 3×4 arrays, in both v2 (`dim="3 3 3"`, `dim="3 4 3"`) and v3 (`dim="3 3"`, `dim="3 4"`) forms.
  - The fourth column adds an offset scaled by `outBitDepth`.
- `Range` scales and offsets from `minInValue`..`maxInValue` to `minOutValue`..`maxOutValue`.
  - `style="Clamp"` and an omitted `style` clamp to the output bounds. `style="noClamp"` does not clamp.
- `ASC_CDL` supports `Fwd`, `Rev`, `FwdNoClamp` and `RevNoClamp`, with `<SOPNode>`, `<SatNode>` or both.
  - Saturation uses BT.709 luma weights (0.2126, 0.7152, 0.0722).
  - In `FwdNoClamp`, negative luma clamps to 0 before saturation.
  - `Rev` and `RevNoClamp` invert saturation first, then power, offset and slope, with no clamp between saturation and SOP.
- `LUT1D` reads 1-channel and 3-channel tables, including `halfDomain="true"` and `rawHalfs="true"`, with linear interpolation. `interpolation="cubic"` interpolates linearly.
- `LUT3D` indexes with blue changing fastest. `trilinear` and `tricubic` use trilinear interpolation. `tetrahedral` uses tetrahedral interpolation.
- `Log` and `Exponent` evaluate the CLF v3 analytical curves.
- `bypass` and `inverseOf` attributes have no effect.

In vidcut:

- vidcut reads `.cube`, `.vlt`, `.clf` and `.xml` files in all places that take a LUT. The extension, in upper or lower case, selects the reader.
  - `.clf` and `.xml` read as CLF files. A path with another extension reads as a `.cube` file.
- A value `v` of a `.vlt` file is `v / 4095`.
- Grid point `n` of a `.vlt` file is at the input `n / 16`, as in Resolve.
- The weight between two grid points is a 32-bit float.
- vidcut refuses a `.vlt` file that the Panasonic spec does not allow:
  - a size other than 17;
  - a 1D table, an input range, or a video-range keyword;
  - a value that is not a whole number from 0 to 4095.
- vidcut reads CLF v2 and v3 files with `Matrix`, `Range`, `ASC_CDL`, `LUT1D`, `LUT3D`, `Log` and `Exponent` in sequence.
  - It matches Resolve's rules above, and also accepts CLF v3 one-sided `Range` clamps ([gotchas](../gotchas.md#resolves-renders)).
  - It refuses broken CLF files, mismatched adjacent bit depths, unknown operations and `IndexMap` ([gotchas](../gotchas.md#resolves-imports)).
- vidcut applies `LUT_IN_VIDEO_RANGE` before the `.cube` tables and `LUT_OUT_VIDEO_RANGE` after them, using the same 10-bit SDI formulas.
- vidcut does not read DCTL files, or the `.ilut`, `.olut` and `.dat` files ([todo](../todo/luts.md)).

**Where a LUT goes:**

- The `Input LUT` of a clip and a LUT on its node use the same math.
- The `Input LUT` is a property of the Media Pool clip (p. 3480). Each use of the file in a timeline gets it.
- A script cannot set the `Input LUT` of a compound clip or of a timeline.
- A LUT on the node of a compound clip gives the same picture as a LUT on the node of a plain clip.
- A generator and a title have no Media Pool clip. A script gets no node graph for them, so it cannot give them a LUT.
- A LUT on the node of a Text+ title gives `T(C / A) * A`. vidcut titles take no grade ([todo](../todo/luts.md)).

**The Input LUT of a clip:**

- The Media Pool menu of a compound clip has no LUT item. vidcut has none either.
- The viewer of the Media page shows the Input LUT. The Source Viewer of the Edit page shows the source LUTs too (p. 811).
  - The source viewer of vidcut shows it.
- A subclip made after its parent gets an Input LUT copies that LUT. A subclip made before keeps none.
  - After that, each one keeps its own. A change on the parent or on a subclip does not change the others.
  - vidcut does the same: `create_subclip` copies the media item with its LUT.
- With the Alpha Mode Invert, the alpha is `1 - A`:
  - With no LUT, the color is `C * (1 - A)`.
  - With a LUT, the color is `T(C) * (1 - A)`.
  - vidcut does the same: Invert is a straight alpha of `1 - A`.
- In a Smooth Cut, the LUT works on each source picture before the frames between them are made. The alpha of the clip stays.
  - vidcut does the same: the made frame of a Smooth Cut gets no LUT of its own.

**The Input LUT of the project** (p. 152):

- It applies a table as the Output LUT of the project does.
- It applies to clips. A gap stays black.
- The viewer of the Media page and the thumbnails of the Media Pool show it.
  - The source viewer and the thumbnails of the pool of vidcut show it.
- It does not apply to a Solid Color generator, a Text title or a Text+ title.
- On a compound clip, it applies once, to the clip inside. It does not apply again to the compound clip.
  - The uncovered part of the compound clip stays black, not `T(0)`.
- In a timeline with its own settings, the Lookup Tables section of the settings shows a warning. The LUT still applies there.
  - vidcut applies it there too.
- A picture with alpha gives `T(clamp(C / A)) * A`, and each layer gets its own `T` before the mix.
- The Input LUT of a clip replaces it on that clip.
- vidcut does the same. Each clip of a media item with no `input_lut` gets the `input_lut` of the project in the render plan.
  - `project.set` with `input_lut` sets it, and an empty path clears it.
  - The Input LUT row of the Project Settings window sends that request. It lists the LUTs of the LUT folders.

**The Output LUT of the project:**

- It uses the math of a node LUT.
- It works on the mixed picture of the timeline.
- It also applies to a gap. In a render without alpha, a gap becomes `T(0)`.
- In a render with alpha, a picture with alpha gives `T(clamp(C / A)) * A`. The alpha does not change. Where `A` is 0, the result is 0.
  - A gap stays RGB 0 and alpha 0.
- vidcut does the same (`fs_lut`, [design](../design/README.md#lut-files)).

A script gets no error for a broken file, and the window shows no message:

- A lower-case `lut_3d_size` line, or no size line, gives no LUT.
- Too few rows give a changed picture.
- Too many rows: only the first rows that the size calls for are used.
- `LUT_3D_SIZE 1` gives a black picture.
- vidcut refuses these files ([gotchas](../gotchas.md#resolves-imports)).

**The Video Monitor LUT, the Color Viewer LUT and the Scopes LUT** (pp. 152, 811):

- The Video Monitor LUT works on the picture after every other step. It is only for monitoring. A render and the output of the Deliver page do not get it (p. 152).
- The Color Viewer LUT works on the viewer on the computer display. By default, it follows the Video Monitor LUT (p. 152).
- The Color Viewer LUT changes only the viewer of the Color page. The viewers of the Edit page do not get it (p. 811).
- The scopes analyze the data as it is. The Scopes LUT can make them use the Video Monitor LUT or another LUT (p. 152).

In vidcut:

- `project.set` sets `video_monitor_lut`, `color_viewer_lut` and `scopes_lut`.
  - `color_viewer_follows` makes the Color Viewer LUT follow the Video Monitor LUT again.
  - `scopes_follow` makes the scopes use the Video Monitor LUT.
- The viewer of the Color page runs its LUT after the output LUT, on its own branch. The viewers of the other pages do not get it.
- The scopes read the picture through the Scopes LUT, on all pages. With none, they read the data as it is.
- An export, the render cache and a proxy get neither LUT.

**The LUT menus** (pp. 152, 3479–3480):

- The right-click menu of a Media Pool clip has one `LUT` item with a submenu.
  - Its first entry is `No LUT selected`. Then come the LUT files of the LUT folders, by name with no extension.
  - Each subfolder is its own submenu.
  - A check mark is on `LUT`, and on the subfolder that holds the current LUT of the clip.
- The Color Management panel of the Project Settings has Lookup Tables. They start with `Input lookup table`, `Output lookup table`, `Video monitor lookup table` and `Color viewer lookup table`.
  - Each row is one dropdown. Its list is `No LUT selected`, then the LUTs by name, flat, with no submenus.
  - `Color viewer lookup table` is `Use video monitoring selection` by default.
  - Each row also has a `…` button.
- A list in the General panel of the System Preferences adds folders where Resolve looks for LUTs, with Add and Remove (p. 3479).
  - Its name is LUT Locations (p. 107).
- The menus list the LUTs in the master LUT folder and in those folders (p. 152).
  - `Update Lists` refreshes the menus after files are added. `Open LUT Folder` opens the master folder.
- The entries of the submenu are in the order of their paths, by character code.
  - For example, `LMT Neon Suppression` comes before `Leica`. The file `Sony SLog2 to Rec709` comes before the subfolder `Sony`.
- The flat dropdown lists the LUTs in the order of their paths in the LUT folder, not in the order of their names.

In vidcut:

- The LUT folder of vidcut is `LUT` in the folder of its preferences. `luts.folders` in the preferences adds more folders.
  - The LUT Locations row of the General page of the Preferences window adds and removes them.
- vidcut lists the `.cube`, `.vlt`, `.clf` and `.xml` files of these folders and of their subfolders. The list is in the order of their paths in their folders, by character code.
  - It reads the folders at start, on `Update Lists`, and when the LUT Locations change. `luts.list` gives the list to a script.
  - A `luts.list` from a script does the same as `Update Lists`. The menus of an open GUI show its list.
- The `LUT` submenu of the pool and the Input LUT row of the Inspector set the Input LUT of media items.
- The Project Settings window has the rows Input LUT, Output LUT, Video Monitor LUT, Color Viewer LUT and Scopes LUT, each one dropdown. It also has `Update Lists` and `Open LUT Folder`.
  - The lists of the Color Viewer LUT and the Scopes LUT have `Use video monitoring selection` after `No LUT selected`.
  - The default of the Color Viewer LUT is `Use video monitoring selection`. The default of the Scopes LUT is `No LUT selected`.
  - `Update Lists` also reads the LUT files of the viewers, the scopes and the thumbnails again.
- A LUT that is set but not in the list shows by its file name, with its check mark.
- `media.set` and `project.set` take the path of any `.cube`, `.vlt`, `.clf` or `.xml` file. A script can give a file outside the LUT folders.

### The scaling filter

The default Resize Filter of a project is Sharper.

- Project Settings, Timeline Settings and the Inspector Scaling group set Resize Filter.
- A clip defaults to Project Settings and uses the timeline filter.
- `project.set`, `timeline.new`, `timeline.set` and `picture.set` take `resize_filter`.
- An export uses this filter for a zoom, a fit to the timeline, a rotation and a move by a fraction of a pixel.
- It also uses this filter when it rounds an odd frame size for an encoder.
- The ten filters are:
  - `Sharper`: 16-tap half-pixel Hann-windowed sinc.
  - `Smoother` and `Mitchell`: Mitchell-Netravali cubic (`B = 1/3`, `C = 1/3`, radius 2).
  - `Bicubic`: Catmull-Rom cubic (`B = 0`, `C = 1/2`, radius 2).
  - `Lanczos`: 3-lobe Lanczos (radius 3).
  - `Sinc`: 4-lobe Hann-windowed sinc (radius 4).
  - `Quadratic`: quadratic B-spline (radius 1.5).
  - `Bilinear`: linear triangle filter (radius 1).
  - `Box` and `Nearest Neighbor`: box averaging filter (radius 0.5).
- For `Sharper`, each output pixel reads 16 source pixels across and 16 down. A rotated picture reads along its own axes.
  - `d` is the distance from the output pixel to a source pixel, in source pixels.
  - `s` is the output size divided by the source size. `s` is 1 when the picture enlarges.
  - At each half pixel of `d`, the weight is `s × sinc(s × d) × (0.5 + 0.5 × cos(π × d / 8))`. From `d` = 8, the weight is 0.
  - Between two half pixels, the weight is on a straight line.
- For the other filters, a shrink widens the support by the scale ratio up to 4× before halving mip levels.
- The weights of each axis are divided by their sum.
- A read past the edge of the picture takes the edge pixel.
- The filter works in the timeline gamma.
- Above a shrink of 8:1, vidcut is different ([gotchas](../gotchas.md#resolves-renders)).

### The fit to the timeline

These rules are for a project that scales a picture to fit.

- One factor scales the picture on both axes. It is the smaller of two values: frame width / picture width, and frame height / picture height.
- The picture is centered. A bar at its side can be a part of a pixel.
- A pixel that the picture covers in part reads that part of its value, over the track below or over black.
- The Zoom and the Position of a clip work on this fit. They do not start from a rounded size.
- The fit uses the display size. For example, 1000 x 800 with pixels of 9:8 shows as 1125 x 800.
  - Each part of the picture is at its place in the display size.
- A rotation of 90, 180 or 270 in the `tkhd` matrix of the file turns the picture clockwise by that angle. The fit uses the upright size.
- The fit rounds no size and no place.
- vidcut fits each file in this way.

### Input scaling (pp. 292–293)

- The Image Scaling panel of Project Settings sets how a picture of another size goes into the frame (pp. 292–293).
- Its row is Mismatched resolution files. It has four values:
  - Center crop with no resizing: the picture keeps its size. A smaller picture has black around it, and a larger picture is cut.
  - Scale full frame with crop: the picture fills the frame, and the excess is cut.
  - Scale entire image to fit: the default. The picture fits in the frame, with bars at two sides.
  - Stretch frame to all corners: the picture fills the frame on each axis.
- A timeline with its own settings has its own value.
- The Scaling group of the Inspector sets Scaling and Resize Filter for a clip (pp. 739–740).
  - Its Scaling menu is Project Settings, Crop, Fit, Fill and Stretch.
  - Its Resize Filter menu is Project Settings and the ten resize filters ([the scaling filter](#the-scaling-filter)).
  - Project Settings uses the value of the timeline.
  - Crop, Fill, Fit and Stretch give the same pixels as the four timeline values, in that order.
- The maps:
  - The source is sw x sh, and the timeline is W x H.
  - Each map puts the middle of the picture on the middle of the frame. It rounds no place and no size.
  - Crop: the scale is 1.
  - Fit: the scale is min(W / sw, H / sh) on both axes ([the fit to the timeline](#the-fit-to-the-timeline)).
  - Fill: the scale is max(W / sw, H / sh) on both axes.
  - Stretch: the scale is W / sw across and H / sh down.
  - On pixels that are not square, Stretch also applies the pixel aspect ratio. The picture is W × PAR wide and H high ([gotchas](../gotchas.md#resolves-renders)).
  - Zoom multiplies the scale of the map on each axis.
  - Position X moves the picture by X × (mapped width / W). Position Y moves it by Y × (mapped height / H).
  - The mapped size is the size before the zoom.
- vidcut:
  - `project.set`, `timeline.new` and `timeline.set` take `scaling`: `crop`, `fit`, `fill` or `stretch`. Usual: `fit`.
  - `picture.set` takes `scaling` for its clips: `project`, `crop`, `fit`, `fill` or `stretch`.
  - The map uses the size of the media file. A proxy or an upscale does not change it.
  - Stretch fills the frame on each axis, also on pixels that are not square.
  - The crop, the anchor point and the Dynamic Zoom boxes are in fractions of the mapped picture.
  - Position X and Y move the picture by its mapped size, as above. A new scaling also moves a moved picture.
  - Bypass re-encode copies no frame of a clip with another map than the fit.

### The limit for a thin bar

- For each corner of the frame, take its distance to the picture. The distance is 0 when the corner is inside the picture.
- If all four distances are under 0.2 of a timeline pixel, no bar shows.
  - Each edge pixel reads its full value, and the track below does not show.
  - The picture keeps its exact scale and place. It does not stretch to the frame.
- If a distance is 0.2 or more, each bar shows at its exact width. This includes a thinner bar at another side.
- The limit is the same for the fit, the Zoom, the Position and the Rotation, alone or together.
- With bars bx and by at a corner, the distance is √(bx² + by²).
- A part of the picture past the frame does not count.
- A crop on any side stops the limit, also a crop that cuts no source pixel. Each bar then shows at its exact width.
- A Crop Softness above 0 does not stop the limit. A Crop Softness below 0 stops it.
- A Pitch or a Yaw other than 0 stops the limit, also one that is too small to lean the picture.
- **A lean** (a Pitch or a Yaw):
  - The lean starts at a value between 0.0003 and 0.0005. A smaller value does not lean the picture. Its edges stay where 0 puts them.
  - Each edge is 0.5 px farther out than the projective lean gives, along its normal. This includes the far, the near and the side edges.
  - The 0.5 px is in frame pixels. It does not change with the lean, the Zoom, the timeline or the pixel aspect ratio.
  - The slopes of the edges are those of the projective lean.
  - Each edge has one partial pixel. Its value is the covered area. There is no blur.
  - The picture inside the edges follows the projective lean.
  - With Pitch 0 and Yaw 0, each edge is at its exact place.
  - With a Rotation, a lean also puts each edge 0.5 px out along its normal. A Rotation alone puts no edge out.
  - A lean puts the cut edge of a crop 0.5 px out too.
- The fit into the even size of an encoder does not use the limit.
- A compound clip, with Zoom X on the clip inside and on the compound clip:
  - The clip inside keeps the limit for its own bars.
  - With Zoom X 1 inside, the compound clip keeps the limit too.
  - With another Zoom X inside, the compound clip shows its bar at its exact width.
- vidcut:
  - A crop on any side and a Crop Softness below 0 stop the limit.
  - A Pitch or Yaw other than 0 stops the limit.
  - A Pitch or Yaw under 0.0005 does not lean the picture.
  - It draws each edge of a leaned picture 0.5 px farther out than the projective lean gives, along its normal. The picture inside follows the lean.
  - This includes a cut edge and the edges of a turned picture.
  - A clip in a compound clip uses the rule for its own bars.
  - The level of a compound clip uses the rule only when the one picture in it keeps its place there.
    - The picture keeps its place when it has no transform, no crop, no Dynamic Zoom and no motion of a transition.
    - A Zoom X other than 1 inside makes each bar of the compound clip show at its exact width.
    - With two or more tracks inside, each bar of the compound clip also shows at its exact width.
    - So does a compound clip that holds a compound clip that does not use the rule.
  - It does not use the limit in the fit for an encoder.
  - On pixels that are not square, a Rotation leaves the gaps of the turn of those pixels. The limit acts at W / 2 × θ / p under 0.2.

## Decisions

- **D34. Interlaced sources** (p. 741).
  - A stream is interlaced if its field order says so, or if its first frame has the interlaced flag.
  - Frames with the flag are deinterlaced everywhere by the method of `bwdif`. Each frame gives one frame, except in the field render below.
  - The deinterlacer keeps the first field.
  - The rows that the deinterlacer makes stay in the code range of the source, as in `bwdif`.
  - An interlaced clip comes in with deinterlacing on.
  - Resolve's Clip Attributes has no switch that turns it off.
  - Output is never interlaced.
  - An Individual clips render of an interlaced clip is at its field rate (§10.1). Each field is a frame of the file.
    - Resolve doubles the rows of each field there. vidcut makes the missing rows with the deinterlacer ([gotchas](../gotchas.md#resolves-renders)).
    - The first frame of each pair keeps the first field. The second frame keeps the second field, as `bwdif` does in its field mode.
  - Other output is at the frame rate of the timeline, not at the field rate.
- **D35. HDR and color** (pp. 230–239).
  - A clip is HDR when its transfer is PQ or HLG.
  - SDR output tone-maps it to BT.709.
  - The tone-map keeps up to 80% of the 203-nit reference white, and rolls highlights off up to 1000 nits.
  - HDR output (D44) is BT.2100 in 10 bits, with SDR white at 203 nits (BT.2408).
  - This is the same as Resolve's "203 nits" option (p. 238).
  - Untagged media are BT.709 when they are 1280 wide or have more than 576 lines. Else they are BT.601.
  - The Input Color Space of a media (§3) stands in for its tags, and drops its HDR metadata.
