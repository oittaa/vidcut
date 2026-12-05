# Compositions

### 8.19 Compositions (pp. 1332, 1385, 1403, 1420, 2108–2111, 2472, 2480, 2483, 2490–2492, 2500)

This section follows the Fusion page.

- A clip of footage, a still, an image sequence or a compound clip can have a composition: a set of nodes. A generator has none.
- The composition works on the clip's own picture, in its own pixels. It works before the crop, the transform and the effects of the clip.
  - Thus a clip at Zoom 0.5 with a Blur in its composition keeps a sharp edge.
- A clip without a composition shows its picture as it is. The Effects page shows it as `MediaIn1` joined to `MediaOut1` (p. 1332).
- The picture goes from the MediaIn node, through the tools that each input joins, to the MediaOut node.
  - Without a MediaOut node, or with nothing on its input, the clip shows nothing.
  - Then a render stops with an error. vidcut: an export also stops with an error.
- The MediaIn node has one effect mask input and one output (p. 1341).
  - A mask on its effect mask input makes an alpha channel. The picture stays inside the mask, and the outside is clear (p. 1341).
- The MediaOut node has one picture input (p. 2420).
  - It also has an output. A node can take its picture, but the clip shows only what reaches the MediaOut node.
- Tools:
  - Blur: the Blur tool of the Fusion page (pp. 2108–2111). See below.
  - Tracker: it follows patterns in the picture, and passes its input on as it is (pp. 1783–1789). See [The Tracker](compositions-page.md#the-tracker).
  - Merge: it puts the picture on its Foreground input over the picture on its Background input (pp. 2211–2218). See [The Merge](#the-merge).
  - Text+: it draws text on a clear picture (pp. 2381–2390). See [The Text+ tool](compositions-tools.md#the-text-tool).
  - Background: it makes a picture of one color or of blended colors (pp. 2357–2360). See [The Background tool](compositions-tools.md#the-background-tool).
  - Fast Noise: it makes a picture of Perlin noise (pp. 2363–2366). See [The Fast Noise tool](compositions-tools.md#the-fast-noise-tool).
  - Plasma: it makes bands of color in rings about four circles (pp. 2379–2380). See [The Plasma tool](compositions-tools.md#the-plasma-tool).
  - Mandelbrot: it makes a picture of the Mandelbrot set (pp. 2366–2368). See [The Mandelbrot tool](compositions-tools.md#the-mandelbrot-tool).
  - Day Sky: it makes the light of a clear sky by day (pp. 2360–2363). See [The Day Sky tool](compositions-tools.md#the-day-sky-tool).
  - The six kinds of clip effect (§8.16), with their own values. Each is a Resolve FX in the Fusion page.
- Masks: Ellipse (p. 2472), Polygon (p. 2480) and Rectangle (p. 2490).
  - A mask on the effect mask input of a tool limits the tool to the inside of the mask (p. 1403).
  - Multiply by Mask: off (p. 2131). On, with a mask on the effect mask input:
    - The tool works on the full picture, with no mask and no Blend.
    - Its RGB and alpha are then multiplied by the masks and by the Blend. Outside the masks, the picture is clear.
    - Thus a Text+ gives the same picture with Multiply by Mask on or off.
  - With no mask on the effect mask input, Multiply by Mask changes nothing.
  - The Settings tab of a Text+ has Multiply by Mask and no Blend. The Settings tab of a Tracker has both.
  - A mask on the effect mask input of a mask joins the two by the Paint Mode of the mask (p. 2474). See [The masks](#the-masks).
- Names: the tool's name and the first free number, as `Blur1`, `GaussianBlur1`, `Ellipse1`, `Polygon1`.

#### The tools in clip pixels

The sizes of the tools follow the clip's own picture, W × H pixels. On a 16:9 picture, √(W × H) is 0.75 × W.

- Blur:
  - The spread follows W, across and down. With Fast Gaussian, the sigma is 0.000598 × Blur Size × W.
  - Filter: Box, Bartlett, Multi-box, Gaussian or Fast Gaussian. Usual: Fast Gaussian.
    - Box: one flat box, 0.002831 × Blur Size × W wide.
    - Bartlett: a triangle. It is the same as Multi-box with 2 passes.
    - Multi-box: Num Passes flat boxes, with the sigma of Fast Gaussian. Usual: 4 passes.
    - Gaussian: a sigma of 0.000605 × Blur Size × W.
  - Lock X/Y: on. Off, Y Blur Size sets the blur down. Blur Size: 1, from 0 to 1000000.
  - Clipping Mode: Frame. Frame and Domain repeat the edge pixels. None takes clear black beyond the edges.
  - Red, Green, Blue and Alpha: on. Blend: 1.
- Gaussian Blur: the sigma is 0.075 × Strength² × √(W × H). The clip effect has the same rule, with the picture on the frame. A tool also has Blur Alpha: on.
- Mosaic Blur: a cell is √(W × H) / 50 at Pixel Frequency 100.
- Glow: the spread follows √(W × H).
- Vignette: the shape follows the picture's frame, W and H.
- Film Grain: the grain follows H.
- Sharpen: it works in the clip's pixels.

#### The masks

Each mask has these controls (pp. 2491–2492, 2500):

- Show View Controls: on. Off, the viewer shows no handles of the mask, also when its node is selected (p. 2491).
- Level: 1, from 0 to 1. The mask is this strong.
- Soft Edge: 0, from 0 to 1. The slider goes to 0.2. It blurs the mask by its Filter.
- Filter: Fast Gaussian. Box, Bartlett, Multi-box and Gaussian are the other choices. At Soft Edge s on a picture W wide:
  - Fast Gaussian: a sigma of 0.431 × s × W.
  - Gaussian: a sigma of 0.4276 × s × W.
  - Box, Bartlett and Multi-box: one, two or Num Passes flat boxes with a sum of a sigma of 0.4135 × s × W. Num Passes: 4, from 1 to 64.
- Border Width: 0, from −1 to 1. The slider goes from −0.2 to 0.2. The edge moves out by Border Width / 2 × W.
- Invert: off. On, the mask is outside its shape.
- Solid: on. Off, the mask is only a band of Border Width / 2 × W on each side of the edge.
- Center: (0.5, 0.5), as fractions of the picture from its bottom left. Y goes up.

A mask with a mask on its effect mask input (p. 2474):

- Paint Mode joins the input mask i with the new mask n of the node. Its row shows only when a mask is on the effect mask input (p. 2474).
- Paint Mode: Merge, Add, Subtract, Minimum, Maximum, Average, Multiply, Replace, Invert, Copy or Ignore. Usual: Merge (p. 2474).
- Invert and Level act on its own shape only. Invert comes first, then Level. n is the shape after Level.
- c is n / Level: the shape before Level.
- The Paint Modes:
  - Merge: n + i × (1 − c). With Level 1, c is n, and Merge is i + n − i × n.
  - Add: min(i + n, 1). Subtract: max(i − n, 0).
  - Minimum: min(i, n). Maximum: max(i, n). Average: (i + n) / 2. Multiply: i × n.
  - Invert: i + n − 2 × i × n.
  - Copy: n. Ignore: i.
  - Replace: n, the same as Copy. The manual says that the areas where n is 0 keep i (p. 2465) ([gotchas](../gotchas.md#resolves-fusion-page)).
    - vidcut follows the manual: n where n is above 0, else i.
- A delete of the input mask stops the render of the mask and of the tool after it ([gotchas](../gotchas.md#resolves-fusion-page)).
- The manual says that Level and Invert act on the whole mask (p. 2491). The render shows otherwise. vidcut follows the render.
- vidcut: the Paint Mode row shows only when a mask is on the effect mask input. A mask with nothing on that input is its own shape n.

The Image tab of a mask (pp. 2500–2501):

- Output Size: Default or Custom. Usual: Default.
- Custom adds these rows above Clipping Mode, in this order:
  - Process Mode: Full Frames, NTSC Fields, PAL/HD Fields, PAL/HD Fields (Reversed) or NTSC Fields (Reversed). Usual: Full Frames.
  - Width and Height: the size of the composition. Pixel Aspect: (1, 1).
  - Use Frame Format Settings: on.
  - Depth: Default, int8, int16, float16 or float32. Usual: Default.
- Clipping Mode: None or Frame. Usual: None. The manual gives Frame as the usual value (p. 2501).
  - None: the mask is made beyond the frame. The Soft Edge of an edge outside the frame reaches into the frame.
  - Frame: the mask is cut at the frame. The Soft Edge repeats the edge pixels of the frame.
- A viewed mask shows "int8" at the top right of the viewer.
- vidcut: Clipping Mode is the last row of a mask, with None and Frame. Usual: None. Output Size is not built yet ([todo](../todo/effects-page.md)).

The shapes:

- Ellipse: Width and Height 0.5, from 0 to 1000000. The sliders go to 2. Both are fractions of W. Angle: 0, counterclockwise.
- Rectangle: Width 0.5, a fraction of W. Height 0.5, a fraction of H. Both from 0 to 1000000, and the sliders go to 1. Angle: 0. Corner Radius: 0, from 0 to 1, a fraction of half the shorter side.
  - Border Style: a row of two groups of three buttons, above Center. Each rectangle has it, also with Solid on. The Ellipse has none.
  - The joins: Bevel, Round or Miter. Usual: Miter. Miter gives a square corner. Bevel cuts the corner with a straight line. Round gives a round corner.
  - The ends: Flat, Rounded or Square. Usual: Rounded. Flat stops at the end point. Square goes on past it with a square end. Rounded ends in a half circle.
  - With Solid off, Position and Length show under Border Style. Usual: 0 and 1.
  - Length 0.5 with Position 0 draws the band from the middle of the left side, over the top, to the middle of the right side.
  - vidcut: Border Style has the joins, as one switch of Bevel, Round and Miter. The joins act on the sharp corners. With Corner Radius above 0, the corners stay round.
  - vidcut has no ends, Position and Length yet ([todo](../todo/effects-page.md)).
- Polygon (p. 2483): its points, from its center. X is a fraction of W. Y is a fraction of H, up.
  - Size: 1, from 0 to 1000000. The slider goes to 5. The points move out from the center by this.
  - Z Rotation, X Rotation and Y Rotation: 0. Z turns the shape counterclockwise in square pixels. Then X tilts it, and then Y.
  - The tilts have no perspective. X 60 makes the shape half as high, and Y 60 makes it half as wide.
  - Fill Method: Alternate. A part that the sides go around twice is a hole. Non Zero Winding fills it.

A picture on the effect mask input of a tool (p. 2463):

- With nothing on its effect mask input, the Settings tab of a Brightness Contrast tool has these rows:
  - Blend, Process When Blend Is 0.0, Process R, G, B and A, Apply Mask Inverted and Multiply by Mask.
  - Use Object, Use Material and Clipping Mode. A Blur has its Clipping Mode on its Controls tab.
  - Use GPU, Hide Incoming Connections, the Layers rows, Comments and the render scripts.
- With a picture on the effect mask input, these rows follow Multiply by Mask:
  - Fit Mask: Crop, Stretch, Inside, Width, Height or Outside. Usual: Crop.
  - Channel: Red, Green, Blue, Alpha, Hue, Luminance, Saturation or Coverage. Usual: Alpha.
  - A range of Low and High. Usual: 0 and 1.
  - Clip: Black and White. Usual: both on.
- The Channel of the picture gives the mask:
  - Red, Green, Blue and Alpha: that channel. The mask takes the colors as they are, not multiplied by the alpha.
  - Saturation: (max − min) / max.
  - Coverage: 0 on a Background. A Background has no coverage channel.
  - Luminance: 0.114 × R + 0.587 × G + 0.299 × B. Hue: the hue of (B, G, R), in turns. Both swap red and blue ([gotchas](../gotchas.md#resolves-fusion-page)).
- The range gives the mask (r − Low) / (High − Low), clipped to 0 and 1. r is the level of the Channel.
  - Low equal to High gives a hard step. Low cannot pass High.
  - A High typed below Low sets Low to it. A Low typed above High sets High to it.
- Clip White off lets the mask go above 1.
- Clip Black off changes nothing. The mask does not go below 0.
- Fit Mask puts a picture of another size in the frame. A picture as high as the frame and half as wide gives these masks:
  - Crop, Inside and Height keep its size, in the middle of the frame. Outside the picture, the mask is 0.
  - Stretch fills the frame.
  - Width and Outside scale it by 2 on the two axes, in the middle of the frame.
- vidcut: a picture on the effect mask input of a tool gives the mask as above. Luminance and Hue use the Rec. 601 luma and the true hue.
- vidcut: each picture of a composition has the size of the frame. Thus there is no Fit Mask row ([todo](../todo/effects-page.md)).

#### The Merge

- The Merge has three inputs: Background, Foreground and Effect Mask (p. 2211). The output has the size of the background (p. 2212).
- vidcut: with nothing on the Foreground input, the Merge passes on its background.
- A mask on the Effect Mask input limits the Merge to the inside of the mask. Outside the mask, the background shows.

The transform of the foreground (pp. 2213, 2218):

- Center: (0.5, 0.5), as fractions of the background from its bottom left. Y goes up. The middle of the foreground goes there.
- Size: 1, from 0 to 1000000. The slider goes to 5. At 1, a pixel of the foreground is a pixel of the background.
- Angle: 0. The foreground turns counterclockwise.
- Flip Horizontal mirrors the foreground left to right. Flip Vertical mirrors it top to bottom. Both are off.
- The order is the flip, Size, Angle and then the move to Center. Each acts about the middle of the foreground.
- Invert Transform: off. On, the Merge uses the inverse of its transform (p. 2218).
  - On, a point q of the foreground goes to F × R⁻¹ × (q − c) / s of the background. Thus the flip acts last.
  - q, c and the result are in pixels from the middle of the frame, with y up. The foreground has the size of the frame.
  - c is the Center, s is the Size, R turns by the Angle and F is the flip.
- Flatten Transform: off. On, the node does not concatenate its transformation with the node at its output (p. 2218).
  - The node may still concatenate the transforms from its input (p. 2218).
  - Merge A with Size 0.1 on the foreground of Merge B with Size 10 gives a hard edge. Thus B reads the foreground of A once, through the two transforms.
  - With Flatten Transform on in A, the edge is soft: A reads its foreground, and B reads that picture. On in B only, the edge stays hard.
  - A Blur with Blur Size 0 between A and B ends the chain. A Merge at its defaults between them keeps it.
  - A Blend of 0.5 on A keeps the chain. A mask on A that covers the frame also keeps it.
  - In a chain, the foreground of A shows in B also outside the frame of A.
  - The read uses the filter of A, with the sum of the moves of A and B. 3 cases with moves under a pixel show it.
    - Example: Nearest Neighbor on A and Linear on B, with moves of 0.3 and 0.4 pixels. Pixel 960 is 1. Two reads give 0.4.
    - The read also uses the filter of A where B does not move the picture.
  - Each Merge applies its own Edges to the place in its own input. Then A reads its foreground once, at the place that results (4 cases).
    - Example: Wrap on B and Canvas on A, each with a move of −100 pixels. Pixel 1868 of B reads place 1968 of A.
    - That place wraps to 48, and A reads place 148 of its foreground.
    - The Canvas of B does not clear the places outside the frame of A. There, A gives the picture of its own Edges.
    - The Edges of A alone, or the Edges of B alone, do not fit the cases.
    - The cases have Wrap and Canvas on B, and each of the four Edges on A. Duplicate and Mirror on B are not measured.
  - The picture of A outside its frame stays also with Flatten Transform on. Four setups show it, with a Merge and with a Tracker.
  - vidcut: B reads the foreground of A once, through the two transforms, with the filter of A. The Edges act as measured.
    - vidcut: Duplicate and Mirror on B act by the same rule (not measured).
    - vidcut: when the outer two of three chained Merges have Edges other than Canvas, the inner one draws its picture first (not measured).
  - vidcut: the background of A goes through the transform of B, with the filter and the Edges of B (not measured).
  - vidcut: a picture with Flatten Transform on ends at the frame of its node ([todo](../todo/title-nodes.md)).
  - vidcut: a node joins its transform only when each node that takes its picture moves it (not measured).
  - vidcut: a node with a picture on its effect mask, or with Multiply by Mask and a mask, draws its own picture (not measured).
  - vidcut: with a turn, the read through the joined transforms has the two steps below (not measured).
- Filter Method: Linear. It sets how the foreground is read between its pixels (p. 2217).
  - The menu has Nearest Neighbor, Box, Linear, Quadratic, Cubic, Catmull-Rom, Gaussian, Mitchell, Lanczos, Sinc and Bessel.
  - Nearest Neighbor takes the pixel under the point.
  - Each other filter weighs the pixels near the point by a kernel k(d), across and down. d is the distance in pixels of the foreground. The weights add up to 1.
  - Where the foreground gets smaller by a factor, the kernel gets wider by that factor. Nearest Neighbor stays one pixel.
    - Measured at Sizes under 1 with Sinc, Linear, Quadratic, Gaussian, Mitchell and Box, each to 0.000001.
    - Box then gives the mean of the foreground over the square of each output pixel (4 cases).
    - At Size 2, Sinc, Cubic and Linear are not wider (3 cases).
  - Box: 1 for d under 0.5, and 0.5 at 0.5. Thus it takes the nearest pixel where the foreground gets larger.
  - Linear: 1 − d, out to 1. Quadratic: the quadratic B-spline, out to 1.5.
  - Cubic: the cubic B-spline, out to 2. Catmull-Rom: the Catmull-Rom spline, out to 2.
  - Gaussian: exp(−2d²), out to 2.5. Mitchell: the Mitchell-Netravali cubic with B and C at 1/3, out to 2.
  - Lanczos: sinc(d) × sinc(d / 3), out to 3.
  - Sinc: sinc(d) × the window, out to 4.
  - Bessel: 2 J1(πd) / (πd) × the window. R is 3.2383, the third zero of this function. The window has R as its reach.
    - Bessel reads the pixels with d over −R and up to R + 1. Here d is positive to the right and up.
    - Where the kernel gets wider by a factor w, these limits are −wR and wR + 1. The weight is the kernel at d / w.
    - Past R, the window keeps its formula. Hanning, Hamming and Blackman go on as cosines. Kaiser stays at 1 / I0(6.5).
  - Reads at the sizes 8 and 0.25 give each kernel to 5 decimals.
  - Reads at Size 1, with moves of 0.25 and 0.125 pixel, give Sinc and Bessel to 5 decimals.
  - Catmull-Rom, Mitchell, Lanczos, Sinc and Bessel have negative parts. Next to an edge, the alpha of the read can then be below 0. Clamp Coverage then counts it as 0.
    - It can also be above 1. Clamp Coverage then counts it as 1.
    - Measured over an opaque background: the alpha is a + 1 − clamp(a, 0, 1), with a the alpha of the read. Catmull-Rom and Mitchell gave it.
  - With a turn, the read has two steps, also at Size 1. Nearest Neighbor, Linear and Box at Size 1 are the exception. First the filter gives the foreground at its Size, on the pixels of the output.
    - In this step, the middle of the foreground goes to the middle of the frame. The move m of the Center is turned back by the Angle: the move is R(−θ) m.
    - Example: m (0.25, 0.4) px at Angle 30 gives a move of (0.4165, 0.2214) px in the first step.
  - Then Linear turns that picture about the middle of the frame. It weighs the 4 nearest of those pixels.
  - Linear and Box at Size 1 have one step: one Linear read of the foreground at C + R(−θ)(p − C − m).
    - Here p is the pixel of the output, and C is the middle of the frame and of the foreground.
    - Nearest Neighbor at Size 1 also has one step. It takes the nearest pixel of the foreground at that point.
  - With a turn at Size 1 and no move, Linear, Box, Catmull-Rom and Lanczos thus give the same picture. Cubic and Gaussian give a softer picture.
  - Measured fits of these rules, each to 0.00008 or better:
    - Linear and Box at Size 0.5 and Angle 45, and Cubic at Size 2 and Angle 30.
    - Linear and Box at Size 1 and Angle 45, and Linear at Size 1 and Angle 90.
    - Linear, Cubic, Catmull-Rom, Gaussian and Lanczos at Size 1 and Angle 30.
    - Moves of less than one pixel: Linear at Size 2 and at Size 0.5, and Cubic at Size 2.
    - A move of whole pixels: Linear at Size 2.
    - A foreground of 1000 x 600 on a frame of 1920 x 1080: Linear at Size 2 with a move.
    - At Size 1: Linear with a move of whole pixels and with one of less than one pixel.
    - At Size 1: Cubic with a move of less than one pixel, and Gaussian with a move of whole pixels.
    - Box, Quadratic, Catmull-Rom, Mitchell, Lanczos, Sinc and Bessel at Size 1, with a move of less than one pixel.
    - Linear at the Sizes 0.99, 1.01 and 1.0001 with a move. These have the two steps. Thus one step needs Size 1 exactly.
    - Nearest Neighbor at Size 1 with 3 moves and turns: 99.99 % to 100 % of the pixels. Two steps give 28 % to 67 %.
  - With Nearest Neighbor and a Size other than 1, the turn takes the nearest pixel of the first step. Measured at Size 0.5 and 0.7.
    - A point of the first step on a pixel edge took the pixel above at both Sizes.
    - Across, it took the right pixel at Size 0.5, and the left pixel in 94 % of the points at Size 0.7. The rule is not measured.
  - With Invert Transform, the read has the two steps of the inverse transform: first Size 1 / s, then a turn by −θ.
    - Measured with Linear and Cubic in 3 cases, each with the Center in the middle. Each pixel fit to 0.0011.
    - With the Center out of the middle, each Invert case gives the picture of a forward case in all pixels. 4 cases are measured.
    - That forward case has Size 1 / s, Angle −θ and the move −R(−θ) m / s.
    - Thus the turn is about the middle of the frame, and Linear at Size 1 has one read, as without Invert.
  - The first step is not cut at the frame. Thus a turn can bring in the foreground at its Size from outside the frame.
  - vidcut: the same, as measured.
  - vidcut: on a pixel edge, Nearest Neighbor takes the pixel above, as measured. Across, it takes the pixel to the right (not measured).
    - With no turn, vidcut takes the same pixels on a pixel edge (not measured).
  - At Size 1, Bessel also makes an axis with no move softer. In the reads, the next row gets 0.105 of the value of the row.
  - At Size 1 with no move, Quadratic, Cubic, Gaussian, Mitchell and Bessel make the foreground softer, on both axes.
    - The weights are the kernel at whole pixels, scaled to a sum of 1. Thus a sharp edge gets 0.875 and 0.125 with Quadratic.
    - Nearest Neighbor, Box, Linear, Catmull-Rom, Lanczos and Sinc leave the foreground as it is.
    - With a move on one axis only, the axis with no move gets the same values. Measured with 6 filters and a move of 0.25 pixel.
  - vidcut: the same, as measured. Its formulas give the measured edge values of the 11 filters to 5 decimals.
  - A wide kernel reads each pixel in its reach. Sinc at the Sizes 0.2, 0.1 and 0.05 reads 40, 80 and 160 pixels across.
    - These reads fit the full kernel to 0.000001. Lanczos at 0.05 and Linear at 0.04 and 0.02 fit too. The X and Y axes give the same.
    - A read of every second or every third pixel is off by 0.005 to 0.064.
  - At Angle 0, the output outside the area of the foreground and a band around it shows only the background.
    - The band does not grow with the kernel. It is a Resolve bug ([gotchas](../gotchas.md#resolves-fusion-page)).
  - A Text+ gives 8-bit values. With Depth Default, a Merge of a Text+ gives 8-bit values too, cut to 0 to 1.
    - Thus a Text+ at Size 0.5 is not the full kernel of the Text+ at Size 1.
    - That kernel, cut to 0 to 1 and rounded to 1/255, fits 4 cases to one or two steps.
    - With Depth float32 on the Merge, its output is float.
    - vidcut: a Merge gives 32-bit floats.
  - With Wrap, Duplicate and Mirror, the read is the full kernel. The Edges first extend the foreground past its frame:
    - Wrap: pixel i reads pixel i mod n. Duplicate: pixel i reads the nearest pixel of the frame.
    - Mirror: pixel −1 reads pixel 0, and pixel −2 reads pixel 1. At the far side, pixel n reads pixel n − 1.
    - 9 cases fit to 0.000001: Linear at Size 0.1, Sinc at 0.25 and Cubic at 0.2, each with the three Edges.
    - A mirror that does not repeat the side pixel is off by 0.11 to 0.22. A read that wraps the point first is off by 0.13 or more.
    - The kernels of these cases are 20 to 32 pixels wide. Not measured: a wider kernel with these Edges ([todo](../todo/title-nodes.md)).
  - vidcut: the read uses the full kernel, as measured, with no band.
    - vidcut: with Wrap, Duplicate or Mirror, a foreground that gets smaller is read across, then down. Each pass reads 4096 pixels at most.
    - A wider kernel reads every second pixel or fewer. Only a Size under 0.002 makes a kernel that wide.
    - vidcut: a read through a corner pin, with those Edges, reads 64 pixels at most across and down (not measured).
    - vidcut: so does a read of a chain where both Merges have Edges other than Canvas (not measured).
    - vidcut: a kernel reads the pixels from −1048576 to 1048576 at most.
    - Only a Size under 0.000004 reaches past them, or a Size over 250000 with Invert Transform.
- Window Method: Hanning. It shows only with Sinc and Bessel. It has Hanning, Hamming, Blackman and Kaiser (p. 2217). t is d over the reach of the filter:
  - Hanning: 0.5 + 0.5 cos(πt). Hamming: 0.54 + 0.46 cos(πt).
  - Blackman: 0.42 + 0.5 cos(πt) + 0.08 cos(2πt). Kaiser: I0(6.5 √(1 − t²)) / I0(6.5).
- Edges: Canvas. It sets what is around the foreground (p. 2218):
  - Canvas: clear.
  - Wrap: the foreground again, as a grid.
  - Duplicate: the edge pixels of the foreground, stretched out.
  - Mirror: the foreground again, mirrored in turn.

Reference Size sets the units of the Center fields. It does not change the picture (p. 2218):

- Width and Height: 1, from 1 to 32767. The Center fields show x × Width and y × Height.
- Example: with Width 100 and Height 100, the center 0.5 shows as 50.
- The Center stays a fraction. Requests read and write the fraction.
- Auto Resolution: off. The manual calls it Use Frame Format Settings.
- On, Width and Height are the size of the picture of the composition: the clip's own pixels. Then they cannot be set.
- Turned off, Auto Resolution leaves Width and Height at that size.

The Channels tab has the Depth Merge (p. 2219):

- Enable Depth Merge: off. On, the depth channels of the two pictures set which pixels are in front.
- Foreground Z Offset: 0, from -1000000 to 1000000. It moves the depth of the foreground away or nearer.
- Background Subtractive/Additive: 1, from 0 to 1. It is Subtractive/Additive for the pixels of the background that come in front.
- Without a depth channel in a picture, Enable Depth Merge does nothing. No picture in vidcut has a depth channel. Thus these three controls change nothing.

The sums use these names:

- F and B are the colors of the foreground and the background, premultiplied. fa and ba are their alphas.
- f = F / fa and b = B / ba are the straight colors.
- FG and BG are the four channels of each picture, RGB and alpha.

The controls of the sums (pp. 2213–2217):

- Apply Mode: Normal. It is one of 27 modes. The manual lists 26 of them. It does not list Hard Mix, which is in the menu (pp. 2213–2215).
  - The menu has 7 groups, with a line between two groups:
    - Normal, Screen and Dissolve.
    - Darken, Multiply, Color Burn, Linear Burn and Darker Color.
    - Lighten, Color Dodge, Linear Dodge and Lighter Color.
    - Overlay, Soft Light, Hard Light, Vivid Light, Linear Light, Pin Light and Hard Mix.
    - Difference and Exclusion.
    - Hue, Saturation, Color and Luminosity.
    - Hypotenuse and Geometric.
  - vidcut: the Apply Mode of a tracker's Merge shows the same groups.
- Operator: Over. Only Normal and Screen have an Operator (p. 2215).
- Subtractive/Additive: 1. Alpha Gain: 1. Burn In: 0. Blend: 1. Each goes from 0 to 1.
- Blend mixes the background with the result (p. 2217): BG × (1 − Blend) + result × Blend.
- Clamp Coverage: on. The manual does not describe it. Only Normal and Screen use it.
  - On, fa counts as 0 where it is below 0, and as 1 where it is above 1. Thus a foreground takes away none to all of the background, and no more.
  - Off, the sums use fa as it is. Then 1 − fa is below 0.
  - With fa from 0 to 1, Normal gives the same result on and off. This is also true with a color above 1.
  - vidcut also counts ba as 0 where it is below 0, and as 1 where it is above 1.
  - vidcut: the merge of a tracker has no Clamp Coverage row. It clamps, as a new Merge does.

The Operators of Normal give FG × x + BG × y (p. 2215):

- Over: x = 1, y = 1 − fa.
- In: x = ba, y = 0.
- Held Out: x = 1 − ba, y = 0.
- Atop: x = ba, y = 1 − fa.
- XOr: x = 1 − ba, y = 1 − fa.
- Under: x = 1 − ba, y = 1.
- Conjoint: FG where fa > ba. Else FG + BG × (1 − fa / ba).
- Disjoint: FG + BG where fa + ba < 1. Else FG + BG × (1 − fa) / ba.
- Mask: BG × fa.
- Stencil: BG × (1 − fa).

Screen uses the same sums with a coverage for each channel. The coverage of a channel is its value, of F and of B, in place of fa and ba.

- With Clamp Coverage on, each coverage stops at 1. Off, it does not stop.

The sliders, with Normal and Over:

- Subtractive/Additive s: the color is F × (s + (1 − s) × fa) + B × (1 − fa). The alpha is the alpha of Over.
- Alpha Gain g: the alpha of the foreground becomes g × fa, and F stays. The color is F + B × (1 − g × fa).
- Burn In u: the color is F + B × (1 − (1 − u) × fa). The alpha is fa + ba × (1 − (1 − u) × fa).

The other modes have no Operator. Their alpha is fa + ba × (1 − fa). Their colors have these forms, with m(s, d) on each channel:

- fa × m(f, B) + B × (1 − fa), with s from f and d from B:
  - Multiply: s × d.
  - Darken: min(s, d). Lighten: max(s, d).
  - Pin Light: min(d, 2s) where s < 0.5. Else max(d, 2s − 1).
  - Exclusion: s + d − 2sd.
  - Overlay: 2sd where d < 0.5. Else 1 − 2(1 − s)(1 − d).
  - Hard Light: the same as Overlay, with the test on s.
  - Soft Light: d − (1 − 2s) × d × (1 − d) where s ≤ 0.5. Else d + (2s − 1) × (D − d). D is ((16d − 12) × d + 4) × d where d ≤ 0.25, else √d.
  - Linear Dodge: min(1, s + d).
  - Linear Light: max(0, 2s + d − 1) where s < 0.5. Else min(1, 2s − 1 + d).
  - Hard Mix: 1 where s + d > 1, 0 where s + d < 1, else d.
  - Vivid Light: where s < 0.5, 1 − (1 − d) / 2s, or 0 at s = 0. Else d / (2 − 2s), or 1 at s = 1. Each is clamped to 0 to 1.
  - Hue: the hue of s with the HSL saturation and lightness of d.
  - Saturation: the hue and the lightness of d with the HSL saturation of s.
    - The HSL saturation is (max − min) / (1 − |max + min − 1|). Where max + min is above 2, it is below 0.
  - Color: the Y of d with the I and the Q of s, in YIQ.
  - Luminosity: the Y of s with the I and the Q of d, in YIQ.
- F × (1 − ba) + B × (1 − fa) + fa × ba × m(f, b):
  - Linear Burn: max(0, s + d − 1).
  - Darker Color: the color, s or d, with the lower Rec. 601 luma. Lighter Color takes the higher.
- On F and B, with no alpha in the sum:
  - Difference: |F − B|.
  - Color Dodge: 0 where B = 0, 1 where F ≥ 1, else B / (1 − F).
  - Color Burn: m(F + 1 − fa, B). m(s, d) is 1 where d = 1, 0 where s = 0, else 1 − (1 − d) / s.
- On FG and BG:
  - Hypotenuse: √(FG² + BG²).
  - Geometric: 2 × FG × BG / (FG + BG), and 0 where FG + BG is 0.
- Dissolve: the same as Normal with Over. The manual calls it an average of the two pictures (p. 2213).
  - At a Blend below 1, Dissolve mixes the colors with Blend. It does not take pixels at random.

YIQ: Y = 0.299 R + 0.587 G + 0.114 B. I = 0.596 R − 0.274 G − 0.322 B. Q = 0.212 R − 0.523 G + 0.311 B.

The rows of the sliders change with the mode:

- Normal with Over: Subtractive/Additive, Alpha Gain, Burn In and Blend. Normal with another Operator: the same rows without Burn In.
- Screen and the 25 other modes: Gain and Blend.
- Gain is Alpha Gain with another name. It keeps its value when the mode changes.
- Normal and Screen also show Clamp Coverage under Blend.

With a mode other than Normal:

- Subtractive/Additive and Burn In do not act. A value set under Normal changes nothing.
- Gain multiplies F and fa. Then the sum of the mode follows. With Normal, Alpha Gain multiplies only fa.

With Normal, Burn In acts only with the Over operator. With another Operator, a value set under Over changes nothing.

Resolve gives wrong values with Screen and Conjoint, Screen and Disjoint, Hue and Saturation. vidcut does not copy these faults ([gotchas](../gotchas.md#resolves-renders)).
