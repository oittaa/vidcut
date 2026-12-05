# Primaries, Auto Color and Curves

### 8.20 Primaries palette (pp. 118, 3141–3159)

- **Modes** (p. 3142):
  - The Primaries palette of the Color page has three modes: Wheels, Bars and Log.
  - Wheels and Bars show the same controls: Lift, Gamma and Gain of Y, R, G and B, and Offset of R, G and B.
  - Log shows Shadow, Midtone, Highlight and Offset wheels. It also shows Low Range and High Range (p. 3156).
  - Each clip has one or more nodes, and each node holds corrections (p. 3385).
  - vidcut: the palette shows the corrector that is the current node ([§8.21](color-nodes.md#821-color-page-nodes-pp-33853399-34093415)).
- **Clips**:
  - Generators and Text titles take no grade. They are not in the clip strip of the Color page.
  - Text+ titles and compound clips take a grade.
  - With a generator above a clip at the playhead, the Color page shows the clip below.
  - vidcut: `grade.set` refuses a title or a generator. The Color page takes the topmost clip at the playhead that takes a grade.
- **Values** (pp. 3146–3147):
  - Lift and Gamma are 0. Gain is 1. Offset is 25.
  - Contrast is 1, and Pivot is 0.435.
  - Temp goes from −4000 to 4000. Tint goes from −100 to 100. Each is 0.
  - Midtone Detail, Color Boost, Shadows and Highlights go from −100 to 100. Each is 0.
  - Saturation goes from 0 to 100 and is 50. Hue is 50. Lum Mix is 100.
  - The Log wheels are 0. Low Range is 0.333, and High Range is 0.550.
  - A double-click on the name of a value resets it (p. 3146).
- **How the values work**:
  - A change of 1 in the Offset number moves its channel by 7.5/1023 in code values.
  - In the render, Gain is 0.001 at least, and Lift is 0.4995 at most.
  - Lift also stops where the slope of its channel reaches 200. Thus no Lift and Gain give an infinite slope.
  - At a Lum Mix of 100, a change to R, G or B moves the other two channels. Thus the luma stays (p. 3147).
  - Offset and printer points change only their own channel. They do not use Lum Mix (p. 3157).
  - Shadows, Highlights and Midtone Detail use a smoothed luma. A guided filter makes it, so edges stay.
  - The smoothed luma counts the clear parts of a picture as black.
  - On a picture with alpha, the grade changes the colors before the alpha multiplies them. The alpha does not change.
  - Contrast continues on straight lines below 0 and above 1.
  - Without color management, the grade is the same in Rec.709, Rec.2020, DaVinci Wide Gamut, Rec.2100 ST2084 and Rec.2100 HLG timelines.
  - The grade of a clip comes after its effects and before its speed change, composite mode and opacity ([§13](order-of-operations.md#13-order-of-operations-pp-287296-3407)).
  - vidcut matches the renders, apart from a fault of Resolve that [gotchas](../gotchas.md#resolves-renders) names. [design](../design/export.md#the-grade) gives the math and the order of the parts.
- **Printer points** (pp. 3157–3159):
  - In Bars mode, each Offset bar has a Plus button at the top and a Minus button at the bottom.
  - One point moves its channel by the Step Size times the Density Increment of that channel. With the defaults, this is 1 on the Offset number.
  - The Color panel of the User Preferences has Printer Light Step Calibration (p. 118). It has Lab Aim Density, Step Size and Density Increment for R, G and B.
  - Defaults: Lab Aim Density is 25, Step Size is 1, and Density Increment is 1. Lab Aim Density does not change a printer point.
  - Printer Light Hotkeys in the Color menu turn on the printer point keys of the numeric keypad (p. 3158). Its key is Ctrl+Alt+` (Option-Command-` on a Mac).
  - Cyan moves G and B, Magenta moves R and B, Yellow moves R and G, and Master moves all three.
  - The full point keys (p. 3158):

    | Channels | Plus | Minus |
    |---|---|---|
    | Master | Num++ | Num+Enter |
    | Red | Num+7 | Num+4 |
    | Green | Num+8 | Num+5 |
    | Blue | Num+9 | Num+6 |
    | Cyan | Num+1 | Num+- |
    | Magenta | Num+2 | Num+0 |
    | Yellow | Num+3 | Num+. |

  - The same keys with Ctrl (Command on a Mac) give a quarter point, for example Ctrl+Num+7. The half points have no keys (p. 3158).
  - A key of the numeric keypad is a key of its own in Keyboard Customization (p. 125).
  - A key of the numeric keypad that has an action does that action. The other keys of the numeric keypad type timecode (p. 878).
  - On Windows:
    - The Color menu has the item Printer Light Hotkeys (Ctrl+Alt+`). Under it are three submenus: Full Printer Light, Half Printer Light and Quarter Printer Light.
    - Each submenu has 14 items in this order: Master +, Master -, Red +, Red -, Green +, Green -, Blue +, Blue -, Cyan +, Cyan -, Magenta +, Magenta -, Yellow +, Yellow -.
    - The menu and Keyboard Customization name a key of the numeric keypad Num+ and the key, for example Num+7, Num++ and Num+Enter.
    - The state of Printer Light Hotkeys stays after a restart.
    - On the Edit page, the item Printer Light Hotkeys is grey, and its check mark stays. The three submenus are grey too.
    - A held key of the numeric keypad repeats. Each repeat moves one point.
    - With Num Lock off, the 7 of the numeric keypad gives Home. It does not move a printer point.
  - vidcut: the Plus and Minus buttons, and the Color page of the preferences with Step Size and Density Increment.
  - vidcut: the Color menu has the three submenus, with the 14 items each. Each item sends `grade.printer` for the current node of the grade that the palette shows.
  - vidcut: on the other pages, the three submenus are grey.
  - vidcut: the Color menu has no Printer Light Hotkeys item, and the printer items have no keys. The keys of the numeric keypad wait for egui ([todo](../todo/egui-keypad-keys.md)).
- **Grades in timeline files**, with a CDL on a clip:
  - The OTIO export has no grade. The `Resolve_OTIO` metadata of the clip is empty.
  - The EDL export with CDL gives each event an `*ASC_SOP` line and an `*ASC_SAT` line, with six decimals.
  - The ALE export with CDL gives the columns `ASC_SOP` and `ASC_SAT`, with four decimals.
  - A timeline import of an OTIO or an EDL gives no grade. This is also true for the `cdl` clip metadata of the CMX adapter of OTIO.
  - Only a Final Cut Pro X XML brings a primary grade in on import (p. 469).
  - ColorTrace from CDL applies the CDL of an EDL to the clips of a timeline (pp. 3472–3474). The result is the same as a CDL that a script sets.
  - vidcut: an OTIO file of vidcut keeps the grade of each clip in the vidcut metadata of its picture. Resolve does not read it.
- **Timeline grade** (pp. 3404–3405, 3407):
  - The Node Editor has a Clip mode and a Timeline mode. A menu at its top right selects the mode.
  - The Timeline grade is one grade for the whole timeline. It applies to all clips at the same time.
  - It comes after the track compositing ([§13](order-of-operations.md#13-order-of-operations-pp-287296-3407)).
  - The Reset All Grades and Nodes command of the Color menu can reset the Timeline grade (pp. 3393, 3404).
  - The math is the math of a clip grade. The stored Lift is two times the field. Thus Lift Y 0.2 gives 0.4 + 0.6 × x.
  - The grade works on the mixed picture of all tracks.
  - A gap gets the grade.
  - The black bars around a smaller clip get the grade. The filter of Shadows reads them.
  - At an edge with partial alpha, the result differs from a clip grade. The timeline grade works after the alpha mix.
  - Burned-in subtitles come after the grade.
  - The OTIO export of Resolve has no timeline grade. An OTIO import gives no timeline grade.
  - Measured: the timeline grade of a new timeline has no node. Alt+S in the empty Node Editor then adds node 01.
  - vidcut: each timeline has one grade of nodes, as a clip has. The project file and the undo history keep it.
  - vidcut: a new timeline grade has one corrector ([todo](../todo/color-page.md)).
  - vidcut: the Color page has a Clip and Timeline switch at its top right. Timeline shows the timeline grade in the palette.
  - vidcut: an OTIO file of vidcut keeps the timeline grade in the vidcut metadata of the timeline. Resolve does not read it.

Requests: `grade.get`, `grade.set`, `grade.clear` and `grade.printer`.

- Each takes `clips` (`clip` for `grade.get`), or `timeline` for the timeline grade of the open timeline.
- `grade.set`, `grade.clear` and `grade.printer` take `node`, the number of a corrector. Without it, they change node 1.
- `grade.printer` takes `points`: 1 for a full point, 0.5 for a half point and 0.25 for a quarter point.
- `gui.page` with `grade` selects Clip or Timeline on the Color page.
- `gui.page` with `palette` selects the Primaries, Curves, Qualifier, Window, Magic Mask or Key palette. With `primaries`, it selects Wheels, Bars or Log.
- `gui.page` with `window` selects the current window of the Window palette.
- `gui.state` gives the `grade`, the `palette`, the `primaries` mode, the `curve` and the `window`.

### 8.25 Auto Color (pp. 117, 771, 3128–3129)

- The manual:
  - The Color section of the Cut page viewer Tools has one control, Auto Color (p. 771).
  - Auto Color balances the blacks and the whites of the current clip. It uses the frame at the playhead (pp. 771, 3128).
  - On the Color page, the A button of the Primaries palette and Color > Auto Color (Option-Shift-C) do it (p. 3129).
  - Auto Color uses the DaVinci Neural Engine. It is made for Rec. 709 at a gamma of 2.4 (p. 3128).
  - Use Legacy Auto Color in the Color panel of the User Preferences sets the A button to the legacy method (pp. 117, 3129).
  - The legacy method neutralizes the RGB balance of the darkest and of the brightest levels (p. 3129).
  - Then it sets Master Lift and Master Gain to reach 0 and 100 percent (p. 3129).
- **The result**:
  - The result is one node with one tool, Auto Color. The CDL of the clip stays the identity.
  - The tool holds six numbers E and three numbers W.
  - The tool can go off and on again. Off, the clip has no change.
  - The change is not one curve for each channel.
  - Each pixel x = (r, g, b) goes through these steps:
    1. v = E0 x + E1.
    2. v = sign(v) |v|^E2, for each channel.
    3. y = 0.299 r + 0.587 g + 0.114 b of v. Then v = y + (1 + E3)(v − y).
    4. v = E4 v.
    5. v = E5 + (1 − E5) v.
    6. Channel c becomes v_c × mean(W) / W_c.
  - Steps 3 to 5 can go in any order. No other order of the steps fits.
  - The steps hold also outside 0..1. Thus there is no clamp.
- **The analysis** that makes E and W:
  - E0, E1 and E3 are multiples of 1/1024 or of 1/4096.
  - No stretch of the levels gives these values. For example, a ramp from 0 to 1 gets values that compress it.
  - With the manual, this agrees with a trained network. Its weights are not available. Thus vidcut cannot match the analysis.
  - The same picture at two sizes gives the same values within 0.004.
  - At a small size, a few black and white pixels change W. At larger sizes, they do not.
- **Use Legacy Auto Color**:
  - With the preference on, the A button and Color > Auto Color (Alt+Shift+C) give the legacy method.
  - The Auto Color button of the Cut page viewer Tools and the script command stay on the neural method with the preference on.
  - The result is one node with Lift and Gain of red, green, blue and the master. Gamma and Offset keep their usual values.
  - The node shows the badge of the Primaries, not the badge of the Auto Color tool.
  - Each channel of the source picture uses its own values only.
  - For each channel, b = floor(99 × clamp(v, 0, 1)) of each pixel. k is 19.25 % of the pixels.
  - B is the mean of the k smallest b, divided by 99. W is the mean of the k largest b, divided by 99.
  - The black point is lo = B. The white point is hi = W + (1 − B) / 99.
  - The stored Lift is −lo / (1 − lo), but −2 at least. The Lift field shows half of it. The Gain is 1 / hi.
  - The master gives lo = 0.299 lo_R + 0.587 lo_G + 0.114 lo_B, and the same for hi.
  - These rules do not match Resolve in these cases:
    - The levels 0.1, 0.5 and 0.7 come out 0.196 / 99 higher than floor(99 v).
    - Pictures with two levels at 10 % and 90 % of the pixels fit a share of 25 %.
    - A clip at Zoom 0.5, with black bars, gets the Lift 0.01 on each channel.
  - On a clip with Gain and Offset, all values of Lift and Gain are new. The Offset stays.
  - The analysis then sees the output of the node with the Offset, and with Lift and Gain at their usual values.
  - The size of the picture changes the points by up to 0.0016.
  - A second run can change one value a little, for example Lift B by 0.01 in the field.
  - Two runs, then one Ctrl+Z, take back both. Redo then gives nothing back ([gotchas](../gotchas.md#resolves-edits)).
- **The Color tool of the Cut page viewer Tools**:
  - It has a switch, an Auto Color button and a reset icon. None of them has a tooltip.
  - Auto Color always adds the neural Auto Color tool to node 1, also with Use Legacy Auto Color on.
  - The button does not stay lit. The Color icon of the Tools gets a red dot. The clip in the timeline gets a color badge.
  - A second click changes nothing that shows. Each click is one undo step of the Color page.
  - Ctrl+Z on the Cut page does not take back Auto Color. It takes back the last switch to another timeline.
  - The switch off greys out Auto Color and the reset icon, and the clip shows the source.
    - Node 1 keeps the Auto Color tool. The red dot turns white.
    - The switch on gives back the result.
  - The reset icon removes the Auto Color tool from node 1, also one that the A button added.
- **Where the Auto Color tool acts in the node**:
  - The tool acts first, on the picture that comes into the node.
  - With an Offset on the same node, the result is the result of the tool plus the Offset.
  - With a Gain and Lum Mix 0 on the same node, the result is the result of the tool times the Gain.
  - Color > Reset > Selected Node Grade removes the tool.
- An OpenTimelineIO export holds no grade of a clip and nothing of Auto Color.
- vidcut matches these rules with its neural Auto Color network by default:
  - `grade.auto_color` runs it on a corrector of the grade of a clip. Left out, the node is node 1, and the frame is at the playhead.
  - The network predicts the six E and three W numbers of the Auto Color tool above. It runs on the GPU by default.
  - The A button of the Primaries palette, Color > Auto Color and Alt+Shift+C run it on the current node.
    - The analysis reads one frame of the clip alone, before that corrector.
    - Other clips, the opacity, the composite mode and the timeline grade do not change the frame.
    - Transitions do not change it. A clip or a track that is off still gives its frame.
    - By default, the result goes into the Auto Color tool of the node (`exposure` and `white`). The Primaries Lift and Gain stay.
    - With Use Legacy Auto Color on (`color.use_legacy_auto_color`), the legacy method above runs instead and replaces Lift and Gain of the node.
    - The legacy analysis reads the frame after the corrector with Lift and Gain at their usual values, while Offset stays.
  - The Color tool of the viewer Tools has a switch, an Auto Color button and Reset. They work on node 1.
    - The Color tool is greyed out on a title or a generator, which takes no grade.
    - Auto Color puts the neural result into the Auto Color tool (`grade.auto_color` with `tool`), even when Use Legacy Auto Color is on.
    - The button does not stay lit. The Lift and Gain of the node stay.
    - The node shows the badge of the Auto Color tool.
    - The switch turns the tool off and on (`grade.set` with `auto_color_on`). Without the tool, the switch is greyed out.
    - Off, the tool keeps its values, and Auto Color and Reset are greyed out.
    - Reset removes the tool (`grade.clear` with `auto_color`). A reset of the whole node also removes it. A reset of the Primaries keeps it.
    - The Color button has a red dot while node 1 has the tool. The dot is white while the switch is off.
    - The tool acts first, on the picture that comes into the node, in unclamped 32-bit float, as in Resolve.
  - Each run is one undo step. Redo gives it back.
  - The grade of the timeline has no Auto Color.
  - An OpenTimelineIO file of vidcut keeps the result in the vidcut metadata of the grade.

### 8.34 Curves palette (pp. 3189–3208)

- **The manual**:
  - The Curves palette changes the color and the contrast with curves. It has the Custom curves and six Hue and Sat curves (pp. 3189–3190, 3204).
  - The seven mode buttons are Custom, Hue vs. Hue, Hue vs. Sat, Hue vs. Lum, Lum vs. Sat, Sat vs. Sat and Sat vs. Lum (p. 3204).
  - A click on a curve adds a point at the pointer. The curve then goes through the new point (p. 3190).
  - A Shift-click adds a point and does not change the curve (p. 3190).
  - An Option-drag of a point of a Custom curve snaps the point to the neutral diagonal (p. 3190).
  - A right-click on a point removes it (p. 3191).
  - A point changes the part of the curve between its two neighbors (p. 3191).
  - The Curves palette is aware of the color space with Resolve Color Management or ACES (p. 3190).
- **Custom curves** (pp. 3193–3198):
  - The Custom curves change the Y, R, G and B channels. All four curves are in one editor (p. 3193).
  - The horizontal axis is the input, from black at the left to white at the right. The vertical axis is the output (p. 3194).
  - The neutral curve is a diagonal from the black point at the lower left to the white point at the upper right (p. 3193).
  - The black point and the white point are points of the curve (p. 3194).
    - A drag of the black point up or to the right is a lift. A drag of the white point down or to the left is a gain (p. 3195).
  - The curves are ganged by default. A change then acts on Y, R, G and B together (p. 3196).
  - A click on the edit button of a channel turns the gang off. The Gang button turns it on again (pp. 3196–3197).
  - With the gang off, the Y curve changes the luma alone (p. 3197).
  - The text puts the Gang button at the left of the edit buttons (p. 3197). The caption of the picture puts it at the right (p. 3196).
  - Each channel has an Intensity slider. 100, the default, gives the whole curve. 0 gives no change (p. 3197).
  - Lum Mix sets the share of the Y-only changes of the unganged Y curve. At 0, they have no effect (p. 3147).
  - At a Lum Mix of 100, a change of an unganged R, G or B curve moves the other two channels. Thus the luma stays (p. 3147).
  - The reset button at the right of the Intensity slider of a channel resets the curve of that channel (p. 3191).
  - Reset Custom Curve at the upper right of the palette resets all the curves (p. 3191).
  - The option menu has Editable Splines, Default Anchors and Copy to Red, Green and Blue (pp. 3195–3197).
  - The YSFX sliders turn each channel over by an amount (p. 3198).
  - The Soft Clip controls clip and compress the highlights and the shadows of each channel (pp. 3198–3201).
- **Hue and Sat curves** (pp. 3202–3208):
  - The Hue and Sat curves are flat by default (p. 3203).
  - In Hue vs. Hue, Hue vs. Sat and Hue vs. Lum, the horizontal axis is the hue, from red through green and blue back to red (p. 3203).
  - A change near one edge of a hue curve goes on at the other edge (p. 3203).
  - Each hue curve takes the hue of the RGB input of the node. A Hue vs. Hue change does not move the range of the other hue curves (p. 3203).
  - A click or a drag in the viewer samples the picture. It adds three points to the shown curve (p. 3203).
  - Each of the six patches adds three points for its color: two at the ends of its range and one in the middle (p. 3203).
  - The Input field and the second field give the values of the selected point. The label of the second field depends on the curve (p. 3203).
  - Hue vs. Hue changes a hue into another hue (p. 3204). Hue vs. Sat changes the saturation of a hue (p. 3204). Hue vs. Lum changes the lightness of a hue (p. 3205).
  - Lum vs. Sat changes the saturation by the luma (p. 3205). Sat vs. Sat changes the saturation by the saturation (p. 3206). Sat vs. Lum changes the luma by the saturation (p. 3207).
- **The window** (Resolve 21.2):
  - The buttons at the top right are the seven modes, Expand, Reset All and an option menu.
  - Expand opens the palette in its own window, with the same controls.
  - The Edit section has a link button, then Y, R, G and B, and Reset. The link is on by default, and then Y, R, G and B are all lit.
  - With the link off, one of Y, R, G and B is lit. A click on a button shows that curve.
  - A click on a channel button with the link on turns the link off. The link button turns it on again. The curves stay as they are.
  - With the link on, a drag on the shown curve gives all four curves that curve. The other curves are then gone.
  - Each channel has an Intensity row: a colored dot, a slider, a field and a Reset button. The rows have no label.
  - The Intensity goes from 0 to 100. A typed value outside the range goes to the nearest end.
  - With the link on, a typed Intensity goes to all four rows. With the link off, each row is apart.
  - With the link off, a typed Intensity or the Reset of a row shows the curve of that row.
  - The Reset of a row sets its Intensity to 100. Reset in the Edit section resets the four curves and the four Intensity values. The link stays.
  - The option menu has Copy to Lum, Copy to Red, Copy to Green, Copy to Blue and Copy to All. The item of the shown curve is grey.
  - It also has Editable Splines, Add Default Anchors and Histograms (Off, Input, Output). Input is the default.
  - A copy gives the target the curve and the Intensity of the shown curve.
  - The palette has no YSFX sliders.
  - A click on the curve adds a point. A click away from the curve adds no point. The palette shows no number for a point.
  - The editor draws the selected point as a ring, and the other points as dots.
  - With the link off, the editor draws the shown curve in its color and the Y curve in white.
  - Left of the black point and right of the white point, the editor draws no curve. A click there adds no point.
  - A right-click on the black point or the white point does nothing. A right-click on another point removes it.
  - A changed Intensity alone gives the node the Curves badge.
  - A click that adds a point and a drag of that point are one undo step. A click elsewhere between them makes two steps.
  - The fields of the Hue and Sat curves:

    | Mode | Under the editor | Fields | With no point | Typed range of a middle point |
    |---|---|---|---|---|
    | Hue Vs Hue | picker, 6 patches | Input Hue, Hue Rotate | 256.00, 0.00 | 0 to 359.99; −180 to 180 |
    | Hue Vs Sat | picker, 6 patches | Input Hue, Saturation | 256.00, 1.00 | 0 to 359.99; 0 to 2 |
    | Hue Vs Lum | picker, 6 patches | Input Hue, Lum Gain | 256.00, 1.00 | 0 to 359.99; 0 to 2 |
    | Lum Vs Sat | picker, black and white patch | Input Lum, Saturation | 0.00, 1.00 | 0.02 to 0.98; 0 to 2 |
    | Sat Vs Sat | picker | Input Sat, Output Sat | 0.00, 1.00 | 0.01 to 0.49; 0 to 2 |
    | Sat Vs Lum | picker | Input Sat, Lum | 0.00, 1.00 | 0.01 to 0.49; 0 to 2 |

  - The patches are red, yellow, green, cyan, blue and magenta, from left to right. They have no tooltip. No mode has a Bezier button.
  - The option menu of the six modes has only Histograms.
  - A fresh hue curve is a flat line with no point. A fresh Lum Vs Sat, Sat Vs Sat or Sat Vs Lum curve has a point at each end.
  - The end points of these three curves move up and down only. Their Input stays 0 or 1. Input Sat shows 0.50 at the right end.
  - The left edge of a hue curve is red. Input Hue shows 360 × the position − 104, plus 360 below 0. Thus red shows 256.
  - The Red patch adds points at the left edge, at the yellow line and at the magenta line. The Blue patch adds the cyan and blue points, and selects the blue point.
  - The black patch adds a point on the curve at Input Lum 0.25. The white patch adds one at 0.75.
  - A click on the middle line of a flat curve at 1.5 adds a point at the click, at Saturation 1.01 (1 case).
  - A typed Input Hue that puts a point past its neighbor shows in the field, and the point does not move (1 case).
  - Reset All at the top right resets the shown curve only. The other curves keep their points.
- **Stored values**:
  - Each Custom curve is a list of points. Each point is input and output, from 0 to 1023.
  - The list 0x86000506 is red, 0x86000507 green, 0x86000508 blue and 0x86000509 the luma.
  - A curve made in the window starts with the point (−1024, −1024). Then come the points of the curve, from the black point to the white point.
  - The points are a Bezier chain: an anchor, two handles, the next anchor, and so on. The anchors are the points that the editor shows.
  - A list with 3 points after (−1024, −1024) stops Resolve with an assertion.
  - In 7 curves made in the window, the handles have these places:
    - Each handle is 1/3 of the chord from its anchor to the next anchor.
    - The handle of the black point and the handle of the white point are on the chord to the next anchor.
    - The two handles of another anchor are on one line through it. Its slope is within 0.5 % of the slope from the anchor before to the anchor after.
  - With Editable Splines on, a new point keeps the handles of the other points. A drag of one handle also turns the other handle.
  - Add Default Anchors on a neutral curve gives anchors at 1/5, 2/5, 3/5 and 4/5.
  - 0x0600002A holds the Intensity of red, 0x0600002B green and 0x0600002D luma. The value is Intensity / 50 − 1.
  - The link is not stored.
  - The Hue and Sat curves are the lists 0x86000400 (Hue vs Hue) to 0x86000405 (Sat vs Lum). A list has no first point (−1024, −1024).
  - A point is x and y, from 0 to 1. y is 1 − value / 2 for a gain, and 0.5 − rotate / 360 for Hue Rotate.
  - The x of a hue curve goes from red at 0 through yellow, green, cyan, blue and magenta at steps of 1/6. The x of Input Sat is 2 × the shown value.
  - A hue list repeats its last two anchors at x − 1 before its anchors, and its first two at x + 1 after them. With one anchor, it repeats that one.
  - The handles of 33 lists made in the window follow one rule, within 0.00002:
    - A handle is |Δx| / 2 long, where Δx is the length of its segment.
    - At the first and the last anchor of the chain, the handle points along the chord to the next anchor.
    - At a highest or lowest anchor, or a flat one, the handles are flat.
    - At another anchor, the handles are parallel to the line from the anchor before to the anchor after.
- **The render**:
  - At a Lum Mix of 100, the R, G and B curves change each channel. Then each channel gets the difference of two lumas.
  - The difference is the Y curve of the input luma, minus the luma after the R, G and B curves.
  - The luma has the Rec.709 weights. Three cases match within 0.0003.
  - Each curve is a table of 32 entries. Entry i is the Bezier chain at i/32, with y found from x, minus i/32.
  - Past the black point and the white point, the chain goes on along its end handle. 2 cases with curved ends match within 0.0004.
  - From 0 to 1, the output is the input plus the table at 31 × input, linear between the entries.
    - Thus the white point is not met. A curve that goes up from the diagonal gives more than 1 at the input 1.
  - Below 0, the line goes on from entry 0 with the slope from entry 0 to entry 4. Above 1, from entry 31 with the slope from entry 27 to entry 31.
  - 31 cases match within 0.0008 from 0 to 1, and within 0.0025 outside. The steepest curve matches within 0.0055.
  - The stored Intensity value scales the table. A value of 0 gives no change. 7 cases match within 0.0008.
    - Thus Intensity 50 in the window gives no change. This is a bug ([gotchas](../gotchas.md)).
  - A list that starts with another point than (−1024, −1024) gives no change. The flags 0x860000BB, BD, BE and BF do not change the picture.
  - In a node, each R, G or B curve acts on its channel after the wheels and Offset of that channel. The Y curve acts on the luma after the master wheels.
  - Then comes the Lum Mix sum, then Saturation. 7 cases with Lift, Gain, Offset and Saturation match within 0.0015.
  - The curves act after Contrast, and the Log wheels after the Lum Mix sum. 2 cases match within 0.0021.
  - A Lum Mix of 0 or 50 scales the sum. With Lum Mix 0, the Y curve gives no change. 3 cases match within 0.0010.
  - The Hue and Sat curves come after the Custom curves and after Saturation. Lum Vs Sat reads the luma after the Gain wheel. 6 cases match within 0.0074.
  - Each Hue and Sat curve is its Bezier chain, with y found from x. 27 curves made in the window match within 0.0019 rms.
    - A spike 0.08 wide keeps its full height. Past x = 0 and x = 1, Lum Vs Sat, Sat Vs Sat and Sat Vs Lum stay flat.
  - Each curve reads one of three measures of its input. The luma is the Rec.709 luma.
    - The hue is the angle about the gray axis: atan2(√3 (G − B), 2R − G − B) / 360, red at 0. HSV hue matches worse.
    - The saturation is the length of RGB minus its mean, times √(3/2). A primary or a secondary color has the saturation 1.
  - The output of each curve. The value is 2 (1 − y) for a gain:
    - Hue Vs Sat, Lum Vs Sat and Sat Vs Sat: the luma plus the value × (RGB − the luma). The luma stays.
    - Hue Vs Lum: the luma × (1 + (value − 1) × w), with w = smoothstep(0, 1, 2 × saturation). Cb and Cr stay.
    - Sat Vs Lum: the luma × value, with no weight. Cb and Cr stay.
    - Hue Vs Hue: a turn of RGB about the gray axis by 360 (y − 0.5) degrees, then the luma back. Thus +30 moves the hue toward magenta.
  - The curves of one node read their measures by one rule. 15 cases with two or three curves match within 0.0022 rms:
    - Hue Vs Sat, Lum Vs Sat, Sat Vs Sat and Sat Vs Lum read the measures of the node input. The gains of the first three multiply.
    - The hue curves read the hue before Hue Vs Hue.
    - The w of Hue Vs Lum reads the saturation after Lum Vs Sat and Sat Vs Sat, but before Hue Vs Sat.
    - The gains of Hue Vs Lum and Sat Vs Lum multiply.
  - All six curves in one node match the rule within 0.004 rms (1 case).
  - Between two Dynamic keyframes, the render is the blend of the renders of the two curves: (1 − w) A + w B.
    - 4 cases on 7 frames match within 0.0003. The cases move a point up or to the side, add a point, or change Hue Vs Sat.
    - Thus the curves do not blend point by point.
    - Hue Vs Hue between keyframes is not measured.
  - With the playhead between two keyframes, the editor shows the curve of the keyframe before the playhead (1 case).
  - Resolve reads the hue curves about 0.0017 lower than the angle above. Hue Vs Hue turns about 0.27° more. vidcut does not do this ([todo](../todo/color-page.md)).
- vidcut:
  - Curves after Primaries at the top of the palette selects the Curves palette. It has the Custom mode.
  - The Edit row, the Intensity rows, the resets and the Copy items work as in the window.
  - The Reset of an Intensity row resets the curve of that row too, as the manual says. With the link on, it resets all four curves (not measured).
  - A curve has 1024 points at most (`MOST_CURVE_POINTS`). The editor keeps the points 1/1023 apart, so it cannot make more.
  - With the link on, the editor draws all four curves, and the Y curve on top.
  - A curve keeps only its anchors. vidcut makes the handles with the rule above, with the exact slope from the anchor before to the anchor after.
  - The render is the table above, with 33 entries, read at 32 × input. Thus the white point is met ([gotchas](../gotchas.md)).
    - 7 curves made in the window are within 0.017 of the renders from 0 to 1. The difference is largest near white.
    - 2 curves of the keyframe cases differ by up to 0.026 on grays and 0.042 in color ([todo](../todo/color-page.md)).
  - The Intensity scales the table by Intensity / 100, as the manual says. Thus 0 gives no change.
  - The curves come after Contrast and before the Log wheels, as in Resolve.
  - A handle stays between the inputs of its two anchors. Thus each input has one output (not measured).
  - A drag on the curve adds a point and moves it. A drag away from the curve and the points does nothing.
  - A point moves only between its neighbors. The black point and the white point move too.
  - Alt and a drag put the point on the diagonal. Shift and a click add a point on the curve.
  - A double-click on the dot of an Intensity row sets it to 100. A drag on the dot changes the Intensity.
  - Reset at the top of the palette resets the curves and the Intensity values. Reset in the Primaries palette keeps them.
  - Each keyframe of a corrector holds its curves, also the Hue and Sat curves. The editor shows the keyframe at the playhead or before it.
  - Between two keyframes, each curve is the blend of the two curves at each step of its render table. Thus the render blends as in Resolve.
    - A keyframe added between two keyframes holds that blend, with a point at each step of the table (not measured).
    - The added keyframe keeps each point in the range of its curve. A blend past the range is cut at the range.
  - The mode row at the top of the palette shows the Custom curves or one of the Hue and Sat curves.
  - A Hue and Sat curve keeps only its anchors: the x of the list, with the value or the rotate. vidcut makes the handles with the rule above.
  - The render reads a table of 257 entries for each Hue and Sat curve, linear between the entries. It follows the rules above.
    - 13 curves made in the window are within 0.0019 rms of the renders. The six curves of `all6` are within 0.004 rms.
  - The fields, the patches and their points, and the end points work as in the window.
  - A click adds a point at the click, also away from the curve. A drag of a new point moves it. A right-click removes a point, but not an end point.
  - With no point selected, the fields show the values of a fresh curve and are grey.
  - A typed Input that puts a point past its neighbor does not move it. The field then shows the Input of the point.
  - Reset at the top of the palette resets the shown curve only, as in the window. `grade.clear` with the palette `curves` resets all seven curves.
  - A changed Hue and Sat curve gives the node the Curves badge (not measured).
  - The picker, Soft Clip, Editable Splines, Add Default Anchors, the histograms and Expand come later ([todo](../todo/color-page.md)).
  - A click that adds a point and a drag of that point are two undo steps ([todo](../todo/color-page.md)).

Requests: `grade.set` with `curves`, `curve_intensity`, `hue_vs_hue`, `hue_vs_sat`, `hue_vs_lum`, `lum_vs_sat`, `sat_vs_sat` and `sat_vs_lum`. `grade.clear` with `palette` `curves`.

`gui.page` with `curve_mode` selects the shown curve, and with `curve` the Custom curve that the palette changes. `gui.state` gives both.
