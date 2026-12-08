# Compositions: the tools

#### The Text+ tool

- The Text+ tool draws text into a 2D picture. Its Effect Mask input crops the text (p. 2381).
  - Each shading element has a Color Image input. It takes the picture of an element of the Image type (p. 2392).
  - vidcut: the node shows the Color Image input of an element when its Type is Image or a node is on it.
- The picture has the size of the clip's own picture, W × H. Outside the text, it is clear.
- Blend mixes the text with a clear picture.

The values of a new Text+ node:

- Styled Text: no text.
- Font: Open Sans. Style: Bold.
  - vidcut: without Open Sans, the usual sans-serif font of the system.
  - vidcut: the face is found by the words of its name: the weight, Italic or Oblique, and the width.
  - An empty font resets to Open Sans Bold. An uninstalled font has no fallback and fails to render.
    - vidcut draws nothing when an explicit font is not installed.
- Color: white.
- Size: 0.08. Tracking: 1. Line Spacing: 1. V Anchor: 0. V Justify: 0. H Anchor: 0. H Justify: 0.
- Layout: Point. Center: (0.5, 0.5). Size: 1. Angle: 0.
- Text Box: Width 0.5, Height 0.5, Wrap to Text Box on, Clip to Text Box off.
- Circle: Width 0.5, Fit Characters Adjust Spacing to Fit.
- Path: Position on Path 0.5, and no path.

The controls:

- A line break in Styled Text starts a new line.
- Two menus set the family and the face of the font (p. 2383).
- Color sets the fill color of the text (p. 2383). It is the color of shading element 1.
- The size is relative to the width of the picture (p. 2383).
- The Text tab has Tracking, Line Spacing, V Anchor, V Justify, H Anchor, H Justify and Tab Stops (pp. 2383–2385).
  - Tab inserts a tab character in Styled Text and in the viewer edit.
  - A Text+ takes up to 8 tab stops. Each stop has a Position in picture widths from Center and an Alignment: Left, Center or Right.
  - A new tab stop k starts at 0.125 × k from Center.
  - With tab stops set, the k-th tab character on a line aligns the text after it to the k-th stop.
  - The untabbed text before the first tab stays anchored on Center by H Anchor.
  - Left puts the start of that text on the stop. Center puts its middle there. Right puts its end there.
  - With all 8 stops set, a 9th or later tab character on the line clamps to the 8th stop.
  - With fewer than 8 stops set, an extra tab character advances by the default tab width.
  - With no tab stops set, a tab character advances by the default tab width.
  - In a Text Box with Wrap to Text Box on, tab characters collapse to zero width and lines wrap to the box.
  - With Wrap to Text Box off, tab stops apply inside a Text Box.
- The Layout tab has Type, Center, Center Z, Size, Perspective, Rotation and Angle X, Y and Z (p. 2387). A Text Box also has Wrap to Text Box, Clip to Text Box, Width and Height.
- A Circle also has Width and Fit Characters.
- A Path also has Position on Path (p. 2387).
- A typed value can go past the end of a slider. The program takes:
  - Size, the Width and Height of a Text Box, Thickness, Round and Softness: 0 to 1000000.
  - Opacity: 0 to 1.
  - Each other number, also each part of Center and Color: −1000000 to 1000000.
- vidcut, past the ends of a slider:
  - The anchors and V Justify go on in a straight line past −1 and 1.
  - H Justify below 0 changes nothing.
  - A Layout Size below 0 also turns the text half a turn.

The size and the place of the text, with S the Size:

- The line height of the font, from its hhea ascent to its hhea descent, is 0.8 × S × W.
- The baselines of two lines are 0.8 × S × W × Line Spacing apart. The line gap of the font is not used.
- Tracking adds (Tracking − 1) × S × W between two characters. It adds nothing before the first or after the last.
- The block of n lines goes from one em less the descent above the first baseline, down to the last baseline.
- V Anchor sets the point of the block that goes on Center: −1 the top, 0 the middle, 1 the last baseline. A value between gives a straight blend.
- H Anchor sets the point of each line that goes on Center: −1 its start, 0 its middle, 1 its end.
  - The start is the origin of the first glyph. The end is the end of the advance of the last glyph.
  - vidcut: for a right-to-left line, −1 also puts the left end of the line on Center.
- Center is in fractions of the picture, from its bottom left. Y goes up.
- The Size of the layout scales the laid out text about Center. Angle turns it counterclockwise about Center.
- The text is drawn at its exact place, with no step to whole pixels.

The layouts (p. 2387):

- The Type menu of the Layout tab has Point, Text Box, Circle and Path. The manual calls Text Box "Frame".
- Point: the anchors put the text on Center, as above. H Justify changes nothing.
  - vidcut: V Justify changes nothing either.
- Text Box: the text lies in a box of Width × W by Height × H, about Center.
  - Wrap to Text Box breaks a line at a space where the next word does not fit in the width of the box. The spaces at a break are not drawn.
  - A word wider than the box breaks between its letters. Each line takes as many letters as fit.
    - The word starts on the line where the word before it ends, when one of its letters fits there.
  - H Anchor sets where each line lies across the box.
    - At −1, the start of each line is on the left side. At 0, its middle is on the middle. At 1, its end is on the right side.
  - H Justify spreads each line toward the width of the box. The spaces take the room, and the letters of a word keep their places. At 0.5, a line spreads half of the way.
  - The last line of each paragraph does not spread. It keeps the place that H Anchor gives it.
  - The block goes from the hhea ascent of the first line to the hhea descent of the last line, also at Line Spacing 1.5.
  - V Anchor sets where the block lies down the box.
    - At −1, the top of the block is on the top of the box. At 0, its middle is on the middle. At 1, its bottom is on the bottom.
  - V Justify spreads the lines down. At 1, the descent of the last line is on the bottom of the box.
  - With Wrap and Clip both off, the block is the block of Point. V Anchor puts it in the box in the same way.
  - With Wrap off and Clip on, the lines do not break. The block is as with Wrap on.
  - Clip to Text Box draws only the characters that are fully inside the box. It cuts no character.
  - The Size and the Angle of the layout scale and turn the box with the text.
- vidcut, for the Text Box:
  - A text with no space, for example Chinese, breaks between its characters as a long word does.
  - H Justify does not close the spaces of a line wider than the box.
  - Clip tests the advance of a character and the ascent and the descent of the font, not its ink.
  - Clip does not change a border. A border around clipped characters goes around the characters that stay.
- Circle: the text runs clockwise along a circle about Center. Its diameter is Width × W.
  - The text is laid out as for Point. The point that Point puts on Center goes on the top of the circle.
  - H Anchor −1 puts the start of the line on the top. 1 puts the end of the line there.
  - V Anchor sets how far out the line lies: −1 the top of the block on the circle, 0 its middle, 1 the baseline.
  - Each character stands upright on the circle. It turns about Center to the middle of its advance.
  - At Line Spacing 1, the baselines of two lines are 0.8 × S × W apart. The first line is outside the second.
  - The Size of the layout scales the circle with the text. The Angle turns the circle about Center.
  - Line Spacing 1.5 moves the baselines of two lines apart as for Point.
  - Height does not change the circle.
  - A text longer than the circle goes on around it, over its start.
- Fit Characters sets how the characters fit along the circle (p. 2387):
  - Adjust Spacing to Fit: the advances go along the baseline of the line. This is the usual item.
  - None: the advances go along the circle.
  - Adjust Horizontal Size to Fit: as None. Each character is also narrower by the ratio of its baseline radius to the circle radius.
  - Adjust Size to Fit: as Adjust Horizontal Size to Fit. The character is also lower by the same ratio, about its baseline.
  - Each item holds with two lines, each line with the radius of its own baseline.
- A border on a circle is one box for each character, at each level.
  - One line at the Text and the Word level.
  - Two lines at the Text, Line, Word and Character level. The four levels give the same pixels.
  - Each box is the box of the Character level. It stands upright on the circle as its character does.
  - The ends of the border are straight.
- vidcut, for the Circle:
  - With rounded corners, each border level gives the boxes of the Character level.
  - The Offset of a shading element moves the placed text across the layout.
  - H Justify and V Justify change nothing.
- Path: the text runs along a path (p. 2387).
  - Each point of the path is an offset from Center, in picture widths and picture heights, y up.
  - Each point has a left and a right handle, relative to the point. Each segment is a cubic Bezier curve.
  - The draw in the viewer puts each handle one third of the way to the next point.
  - With no path, the text lies as for Point.
  - The text is laid out as for Point. The point that Point puts on Center goes on the path at Position on Path.
  - Position on Path is a part of the arc length of the path, from its first point.
  - Below 0 and above 1, the text goes on along the line of the end of the path (p. 2387).
  - Each character turns with the path about the middle of its advance, as on a Circle.
  - The advances go along the path itself, also at V Anchor −1 and 1. The characters crowd inside a corner and spread outside it.
  - H Anchor −1 puts the start of the line on the place, 1 its end.
  - V Anchor −1 puts the top of the block on the path, 1 the baseline.
  - The Size and the Center of the layout scale and move the path with the text.
  - After the draw, the path has a keyframe at frame 0. The menu of "Right-click here for shape animation" animates the path (p. 2388).
- vidcut, for the Path:
  - With one point, the text lies as for Point.
  - The Angle of the layout turns the path with the text.
  - A second line follows the path at the distance of its baseline.
  - A border is one box for each character, as on a Circle.
  - The path has no keyframes, and the viewer has no tools for the path ([todo](../todo/title-nodes.md)). The `path` value of `comp.set` sets the points.
  - vidcut keeps at most 128 points in a path, as in a polygon mask.

The Transform tab (pp. 2388–2389):

- The Transform menu shows the controls of Characters, Words or Lines. The changes of all three levels apply together (p. 2388).
- Each level has Spacing, Pivot, Rotation with X, Y and Z, Shear X and Y, and Size X and Y.
- The axis of a character is the middle of its advance, on its baseline.
- The axis of a word is the middle of its advance, on its baseline.
- The axis of a line is the middle of its advance, on its baseline.
- Pivot moves the axis by (X × W, Y × W), with Y up.
  - The manual says that Pivot (0.1, 0.1) moves the axis down and to the right. Resolve moves it up and to the right.
- Z turns counterclockwise about the axis.
- Size X and Size Y scale about the axis.
- Shear X 0.5 moves each point left by 0.5 × its height above the axis.
- Shear Y 0.5 moves each point down by 0.5 × its distance to the right of the axis.
- The Spacing of Characters is Tracking, and the Spacing of Lines is Line Spacing. A script reads the same value from both controls.
- The Spacing of Words makes each space between two words wider. At 2, each space is twice as wide.
- In scripts, vidcut calls Z `angle`, and X and Y `x_rotation` and `y_rotation`.
- A change sizes, then shears, then turns.
- A character changes first, then its word, then its line.
- A Character border changes with its character, its word and its line. A Word border changes with its word and its line.
- A Line border changes with its line. A Text border does not change.
- On a Circle, a character changes before it goes to its place on the layout.
- In a Text Box, Z and Spacing of Words act on each word, with Wrap on and with Wrap off.
- vidcut, for the Transform tab:
  - On a Path, a character changes before it goes to its place on the layout.

The 3D turns (pp. 2387–2389):

- Rotation sets the order of the turns, and the angles X, Y and Z set the turns. The Layout tab and each level of the Transform tab have both.
- X turns about the line across the axis. A positive X takes the top away from the viewer.
- Y turns about the line up through the axis. A positive Y brings the right side toward the viewer.
- Rotation XYZ turns about X, then Y, then Z, as the manual says (p. 2389). ZYX turns in the reverse order.
- The Rotation of a level acts as the Rotation of the layout.
- A character, a word and a line turn in 3D about their own axes.
- Pivot Z moves the axis away from the viewer by Pivot Z × W. The manual says that a positive value moves the axis away (p. 2388).
- Center Z moves the text away from the viewer by Center Z × W.
- The Size of the layout also scales the depth.
- On a Circle, a character keeps its depth at its place on the layout.
- A Character border turns in 3D with its character.
- A shading element moves by its Offset before the turns of the layout.
- The perspective:
  - z is the depth of a point after the turns, in W, with Center Z added.
  - A point at (x, y) from the middle of the picture goes to the middle + (x, y) / (1 + Perspective × z).
  - x and y include the offset of Center from the middle of the picture.
  - The layout turns about Center.
  - At Perspective 0, a point stays at (x, y).
  - When 1 + Perspective × z is below 0, the point is behind the viewer. The text then shows upside down and reversed.
- vidcut, for the 3D turns:
  - A character turns in 3D before the layout turns.
  - On a Path, a character keeps its depth at its place on the layout.

The text in the viewer:

- With a Text+ selected, a double-click anywhere in the viewer starts an edit of its text in place (p. 2381).
- A click on the text moves the caret. Left and Right move it by one character, Up and Down to the next line (p. 2394).
- In the Point layout:
  - A double-click on a letter puts the caret before it. The caret is a white line with a small square on top. It does not blink.
  - Home and End go to the start and the end of the line. Up and Down go to the nearest letter boundary. On one line, they do nothing.
  - Shift+Right selects letters, and Ctrl+A selects all the text. Green brackets show above and below the selected letters. The letters get no fill.
  - Backspace and Delete remove one letter. Enter starts a new line. Tab puts in a tab.
  - The Inspector text field shows each change during the edit.
  - A click in the viewer away from the text moves the caret to the nearest letter. The edit stays on.
  - A click in the Node editor ends the edit.
  - Each key that changes the text is one undo step, during the edit and after it. The caret keys make no step.
  - Esc does not end the edit. It puts in a character that shows as a box ([gotchas](../gotchas.md#resolves-fusion-page)). In vidcut, Esc does nothing.
  - A click on an Inspector tab takes the keys from the viewer, and the caret stays. vidcut ends the edit when the keys leave the viewer.
- vidcut:
  - Shift with Left, Up, Down, Home or End also selects. Ctrl with Left or Right goes by words.
  - A double-click in the edit selects a word, and a triple-click selects all the text.
  - Ctrl+Shift+Z and Ctrl+Y redo. Copy, cut and paste work.
  - When the edit ends, each step goes in as its own `comp.set` with `text`.
  - `gui.show` with `text_plus_text` starts the edit, and `gui.close` ends it.
  - During an edit, `gui.show` with `text_plus_text` keeps the typed text and puts the caret at the end.
- The Text+ toolbar of the viewer has eight buttons. vidcut has no toolbar ([todo](../todo/title-nodes.md)).
  - Allow Typing in Viewer and Allow Manual Kerning come first.
  - No Text Outline, Text Outline Outside Frame Only and Show Always Text Outline come next. The second of them is on by default.
  - The Character, Word and Line pivot positions come last.
- vidcut does not edit the text in the viewer in these cases ([todo](../todo/title-nodes.md)). The Inspector edits it.
  - The layout is a Circle or a Path.
  - Angle X or Angle Y is not 0.
  - The Transform of the characters, the words or the lines turns, shears or sizes them.

The handles in the viewer:

- At a layout Size of 1 and an Angle of 0:
  - A selected Text+ shows a square at its Center, an arrow to the right and an arrow up. A line goes from the square to a dashed ring.
  - These are the shapes of the handles of a Merge ([§8.19](compositions-page.md#the-effects-page)). A red wavy line also shows on the baseline of the text.
  - A drag of the square moves the Center with the pointer. At 100 %, one pixel of the screen is one pixel of the picture.
  - A Text Box shows its box as a rectangle, with no squares on it.
    - A drag of a side moves the opposite side too. The Center stays.
    - A drag of a corner changes the Width and the Height in the same way.
    - Under the pointer, the box is red, and the side under the pointer is white.
  - A Circle shows its circle. A drag of the circle changes the Width. The Center stays.
    - Under the pointer, the circle is red, and the part under the pointer is white.
  - A Path with no path drawn shows only the handles at the Center.
  - Each drag is one undo step.
  - On the Fusion page, the square and the arrows are red. On the Edit page with Fusion Overlay, all the handles are green.
- vidcut:
  - The arrows change only X or only Y, and the line and the ring change the Angle, as for a Merge.
  - The box and the circle follow the Size and the Angle of the layout.
  - A side, a corner or the circle moves as far as the pointer moves. It does not jump to the pointer.
  - vidcut draws the handles in the color of its other handles. It draws no wavy line ([todo](../todo/title-nodes.md)).
  - With Angle X or Y, or with Center Z and Perspective, vidcut shows no box and no circle ([todo](../todo/title-nodes.md)).

The shading elements:

- A Text+ draws its text with eight shading elements. Only element 1 is on in a new node (p. 2389).
- Appearance sets what an element draws (p. 2390):
  - Text Fill: the characters, filled.
  - Text Outline: a line of Thickness × S × W, centered on the edges of the characters.
  - Border Fill: a box behind the text.
  - Border Outline: a line of Thickness × S × W, centered on the edge of the box.
- Outside Only keeps the half of the line outside the edge (p. 2390).
- Join Style sets the corners of a line: Sharp, Rounded or Beveled (p. 2390). Rounded is the usual style.
- Level sets what one box goes around: Text, Line, Word or Character (p. 2390). Character is the usual level.
  - A Character box is one advance wide.
  - A Word, Line or Text box is the advance of its run, plus the hhea descent on the left and on the right.
  - A box goes from the hhea ascent to the hhea descent of its lines. The Text box is as wide as the widest line.
  - A space has no Character box.
- Extend Horizontal and Extend Vertical change the size of each box (p. 2391). Each side moves out by 0.2 × Extend × S × W.
- Round makes the corners of a box round (p. 2391). The radius is Round × S × W, up to half of the shorter side.
- Offset moves the element by Offset × S × W, with Y up.
  - The manual says that an Offset Y of 0.1 moves the element down by 10 percent of the picture (p. 2393). The render moves it up, by 0.1 × S × W.
  - The offset turns with the Angle and scales with the Size of the layout.
- Offset Z moves the element away from the viewer by Offset Z × S × W.
  - The manual says first that a positive value moves the element away, then that it brings it closer (p. 2393). Resolve moves it away.
  - The third value of Offset has no effect. vidcut has no third value of Offset.
  - vidcut: Offset Z turns with the turns of the layout.
- Each element also has Pivot X, Y and Z, Rotation X, Y and Z, Shear X and Y, and Size X and Y (p. 2393).
  - Size X 2, Angle Z 30 and Shear X 0.5 of element 3 give the same pixels as these values of Characters.
  - Pivot (0.1, 0.1) moves the axis by 0.1 × S × W up and to the right. The manual says down and to the right (p. 2393).
  - The element changes before the change of Characters.
  - A Word border changes about the axis of its word.
  - vidcut, for the transforms of an element:
    - A Character border and a Line border change about the axis of their Level. A Text border changes about Center.
- Softness X and Softness Y blur the element across and down (p. 2392).
  - The edge then spreads as a Gaussian of 0.000589 × W × Softness + 0.30 px.
  - The Size of the text does not change the spread.
  - Each character, outline or border blurs alone. It then draws over the shapes before it.
- Softness Glow makes the blurred element brighter (p. 2392). The blur is multiplied by 1 ÷ (1 − Glow).
  - At Glow 1, the gain is 100000.
  - The values can go above 1. Over then takes them as they are.
  - With Softness 0, Glow has no effect. With Softness Y 0, it works on the blur across.
- Softness Blend mixes the blurred element with the sharp element (p. 2393). Each shape is Blend × its blur + (1 − Blend) × its sharp shape.
  - The gain is on the blur before the mix.
- vidcut, for the softness:
  - With Outside Only, each outline loses only the fill of its own character.
  - A shape blurs only from its part inside the picture.
  - Shapes whose blurs meet blur apart. Each shape keeps its own blur, at each count of shapes.
- Sort By sets the order of the elements (p. 2389). The menu has Priority, Distance and Z Position. Priority is the usual item.
- With Priority, an element of a higher Priority draws over an element of a lower Priority. The slider moves an element to the front at the right (p. 2393).
  - Of two elements with the same Priority, the lower element draws over.
  - The manual says that only Priority uses the slider (p. 2393). vidcut shows the slider only then.
- With Z Position, the element with the larger Offset Z draws behind.
  - Elements at the same Offset Z draw in the order of Priority.
- With Distance, each character of each element has its own place in the order.
  - The character that is farthest from the eye draws at the back. The eye is W ÷ Perspective in front of the middle of the picture.
  - The distance is to the axis of the character: the middle of its advance, on the baseline.
  - At Perspective 0, the order is the order of the depth.
- vidcut, for Distance:
  - A border goes by the axis of its Level. A Text border goes by Center.
  - Shapes at the same distance keep the order of Priority.
- Opacity sets how much of the element shows (p. 2390).
- Type sets how the element is colored (p. 2391). The menu has Solid, Image and Gradient. Solid is the usual type.
  - Solid colors the element with Color.
  - Gradient colors it with the stops of a bar. The usual stops are black (0, 0, 0, 1) at 0 and white (1, 1, 1, 1) at 1.
  - Image colors it with a picture.
- A gradient goes from the bottom (0) to the top (1) of a box.
  - Mapping Level sets the box (p. 2392). Character is the usual level.
  - Character: the advance of the character, from the descent to the ascent of the font.
  - Word and Line: the advance of the word or the line, with the descent of the font added at each side. This is the box of a border.
  - Text: as wide as the widest line, from the last baseline up to the top of the first line.
  - The top of the first line is one em less the descent of the font above its baseline.
  - Full Image: the picture.
  - Mapping Angle turns the gradient counterclockwise in the box, as in a square. At 90 it goes from the right (0) to the left (1) of the box.
  - Mapping Size 2 makes the gradient twice as long about the middle of the box.
  - Mapping Aspect 2 makes the gradient twice as long along its own line.
  - The colors of three stops blend in RGB.
  - Past its ends, the gradient keeps the color of the end stop.
  - An outline takes the box of its character.
  - A border takes the box of the text at Mapping Level Text. At the Level of the border, it takes the box of the border.
  - A Character border gives the same pixels at Mapping Level Character and Line.
  - At Mapping Level Character, a Word, Line or Text border does not follow the Size of the text ([gotchas](../gotchas.md#resolves-fusion-page)).
  - vidcut: each border takes its own box at Mapping Level Character.
  - Softness blurs the colored element. Apply Softness to Fill Color changes nothing with a gradient.
- vidcut, for the gradient:
  - The box goes with the characters as they change, bend and turn.
  - At Mapping Level Character, a mark with no advance takes the box of the character that it joins.
  - A border at Mapping Level Word or Line takes its own box, also at another Level. At Full Image it takes the picture.
  - The stops have no keyframes, and the bar has no Interpolation Space.
- An image fills the element with the picture of its Image Source (pp. 2391–2392). Image Source Tool is the usual source.
  - Tool takes the picture of the node on the element's Color Image input.
  - Clip reads a still image or video file from disk.
  - vidcut calls the path Clip File and adds Clip Offset and Clip Extend. Clip Offset adds a frame offset to the composition frame.
  - Clip Extend sets what shows outside a clip's frame range: Hold (usual), Loop, Ping Pong or Black.
  - Brush fills the element with a built-in brush picture.
  - vidcut draws 9 procedural brush pictures tinted by Color: Soft Circle, Circle, Square, Horizontal, Vertical, Cross, Checker, Stripes and Rings.
  - vidcut shows the Color Image input of an element when its Image Source is Tool or a node is on it.
  - Mapping Level sets the box, as for a gradient.
  - Shading Mapping Maintain Aspect is the usual mapping. The picture is then as high as the box, and it keeps its aspect.
  - The picture is centered on the middle of the box.
  - At Mapping Level Text, Maintain Aspect stretches the picture to the box.
  - Full Image: the picture fills the frame.
  - Stretch to Fit stretches the picture to the box.
  - Mapping Angle turns the picture counterclockwise, in the pixels of the picture, after the picture fits the box.
  - Mapping Size 2 makes the picture twice as large about the middle of the box. Mapping Size 0.1 makes it 10 times smaller.
  - Mapping Aspect 2 makes the picture twice as high along its own side. Then the picture turns.
  - Image Edges sets what shows past the edges of the picture.
  - Black shows nothing there. Wrap, the usual, shows the picture again. Duplicate draws out the pixels of the edge.
  - A Line box wider than the picture shows the picture again with Wrap.
  - Image Sampling Pixel, the usual, blends the four nearest pixels.
  - None takes one whole pixel of the picture.
  - With a picture of small text, Area takes the mean of a box of the picture. The box has the sides of the picture.
  - The box holds the picture under one pixel of the text. The pixel is 1920/1080 times as high as it is wide ([gotchas](../gotchas.md#resolves-fusion-page)).
  - With the Four Corner Background, Area gives the pixels of Pixel ([gotchas](../gotchas.md#resolves-fusion-page)).
  - With no node on a Tool input, or no readable file on a Clip source, the element draws in its Color.
  - With Apply Softness to Fill Color on, Softness blurs the colors with the alpha.
  - With it off, the sharp colors of the picture show under the blurred alpha.
  - Resolve stretches the picture by 1919/1918 ([gotchas](../gotchas.md#resolves-fusion-page)).
- vidcut, for the image:
  - Each pixel of the frame reads the place of the picture under it. vidcut does not stretch the picture by 1919/1918.
  - Image Sampling None takes the pixel of the picture that holds the place. Area takes the mean of the box under a square pixel, with each picture.
- Apply Softness to Fill Color is off on a new node.

The values of the shading elements of a new node:

- 1 White Solid Fill: Text Fill, white, Priority 8.
- 2 Red Outline: Text Outline, red, Priority 7.
- 3 Black Shadow: Text Fill, black, Softness X and Y 5, Offset (0.05, −0.05), Priority 6.
- 4 Blue Border: Border Fill, blue, Priority 5.
- Each of these has Opacity 1, Thickness 0.02, Join Style Rounded and Level Character.
- Elements 5 to 8 are a white Text Fill. Their Priority is 4 to 1.

The text modifiers (pp. 2383, 2395–2400):

- Right-clicking Styled Text adds text modifiers: Character Level Styling, Comp Name, Follower, Text Scramble, Text Timer and Time Code (p. 2395).
- Multiple modifiers chain in order. Text generators and Text Scramble change the string, while Follower and Character Level Styling override characters.
- vidcut holds up to 16 modifiers on a Text+ node and exposes them in the Modifiers fold of the Inspector.
- Character Level Styling overrides text, transform and shading properties on 0-based character ranges, counting spaces and newlines (pp. 2395–2396).
  - Overlapping edits overwrite only the modified attributes on those characters.
  - Each overridden property replaces the base Text+ value instead of adding to or multiplying it.
  - Overridden Font, Style, Size and Tracking update glyph metrics and advances on the baseline.
  - Character Level Styling supports Clear Selected, Clear All and step-keyframed style snapshots across frames.
  - vidcut syncs the active character range with the viewer text selection when editing text in place.
- Comp Name outputs the name of the clip or composition (p. 2396).
- Follower animates text, transform and shading curves per character with a timed delay (pp. 2396–2398).
  - Range chooses All Characters or Character Range (`first_character` to `last_character`, usual 0 to 20).
  - Order chooses Automatic, Left to Right, Right to Left, Inside Out, Outside In, Random One by One, Completely Random or Manual Curve.
  - Delay Type chooses None, Between Each Character (usual) or Between First and Last Character, scaled by Delay in frames.
  - Each affected character evaluates animated Follower curves at `frame - delay`. Unanimated values have no effect, and animated values replace base Text+ values.
- Text Scramble replaces characters with random picks from Substitute Chars while preserving length (pp. 2398–2399).
  - Randomness (0 to 1, keyframeable) sets the scrambled share. Animate on Time and Animate on Randomness control reseeding.
  - Keep Spaces (usual on) keeps spaces and tabs unchanged. Newlines always stay unchanged.
- Text Timer formats a Count Down (usual, from 00:01:00), Timer or Clock string (p. 2399).
  - Clock mode adds Day, Days, Month, Year and 24h checkboxes. Count Down and Timer modes add Start Hours, Start Minutes, Start Seconds, Start and Reset.
- Time Code formats the composition frame plus Start Offset at Frames Per Second (usual 24, p. 2400).
  - Hours, Minutes, Seconds and Frames join with `:`. Frames alone formats a frame counter zero-padded to Pad Digits (1 to 8).
  - Drop Frame skips frames 00 and 01 on non-10th minutes at 29.97/30 fps, keeping `:` separators. Fields appends `*` on odd half-frames.

#### The Background tool

- The Background tool makes a picture of one color or of blended colors (p. 2357).
- Its one input is an Effect Mask. A mask there limits the color to the inside of the mask (p. 2357).
- The picture holds the colors as they are set. The colors are not multiplied by the alpha.
- The color fields keep values above 1 and below 0. The picture keeps them too. The composition then works in 32-bit floats.
- The Settings tab has no Blend row.
  - vidcut: Blend mixes the picture with a clear picture, as on a Text+.

The Color tab (pp. 2358–2360):

- Type sets how the colors fill the picture. Usual: Solid Color.
  - Solid Color: one color, Color.
  - Horizontal: Left blends into Right.
  - Vertical: Top blends into Bottom.
  - Four Corner: Top Left, Top Right, Bottom Left and Bottom Right, one color in each corner.
  - Gradient: the colors of a gradient, from its Start to its End.
- Each color has Red, Green, Blue and Alpha rows. Usual: (0, 0, 0, 1).
- The types share three colors. Left, Top and Top Left are one color. Right and Top Right are one color. Bottom and Bottom Left are one color.
- Horizontal, Vertical and Four Corner blend in straight lines between the edge pixels:
  - Horizontal: column i of a picture W pixels wide is Left × (1 − u) + Right × u, with u = i / (W − 1).
  - Vertical: the same from the top row to the bottom row, with the height H.
  - Four Corner: first across, then down.
- Gradient Type sets the form of a gradient (p. 2359). Usual: Linear.
  - The gradient works in pixels. Start and End are at (x × W, y × H). P is the pixel, S is Start and E is End.
  - Linear: the projection of P − S on E − S, as a part of the length from S to E. Before Start it is below 0.
    - Pixel (i, j), with j from the top row, is at x = i ÷ (W − 1) and y = 1 − j ÷ (H − 1).
    - r = H ÷ W, and d = End − Start. k = ((x − Sx) × dX + (y − Sy) × dY × r²) ÷ (dX² + dY² × r²).
    - N = √((dX × (W − 1))² + (dY × (H − 1) × r)²). The part is (k − 1 ÷ (2N)) ÷ (1 − 1 ÷ N).
    - A horizontal ramp ends half a pixel inside Start and End. A vertical ramp ends 0.5 × W ÷ H rows inside.
    - vidcut: with N of 1 or less, the part is k.
  - Reflect: the absolute value of Linear.
  - Square: the larger of the distances across and up from S to P, divided by the length from S to E.
  - Cross: the smaller of the two distances, divided by the length from S to E.
  - Radial: the distance from S to P, divided by the length from S to E.
  - Angle: the angle of P − S, counterclockwise from the direction of End, in turns. With End to the right of Start, the pixels right of Start are 0 and the pixels above Start are 0.25.
- The forms also hold with End above Start and with End left of Start.
- With End above Start, Angle is black just left of the line from Start to End and white just right of it.
- Start and End: usual (0, 0.5) and (1, 0.5). The viewer shows them as two red points with a green line between them (p. 2359).
  - vidcut: the points show for a selected Background with Type Gradient. A drag moves a point.
- The gradient bar holds the colors of the gradient (p. 2359):
  - Two color stops set the start and the end color. Usual: black at the left end and white at the right end. The stop at 0 is selected, with the color (0, 0, 0, 1).
  - A click on the bottom of the bar adds a stop.
  - A drag moves a stop. A drag with Ctrl (Command on a Mac) copies it.
  - A drag up past the bar removes a stop.
  - A click on the bar adds a stop with a color between the colors of its two neighbors.
  - Between two stops the color blends in a straight line.
  - The menu of the bar has Set Key, Animate, From Image, KeyStretcher, Perturb, Publish and Switch (p. 2360). Then it has Connect To, Edit..., Edit Control..., Remove, Paste Setting and Expression.
  - Set Key, Edit... and Remove are gray.
  - Animate puts a keyframe on the bar. A change of a stop on another frame adds a keyframe there. Between the keyframes, the colors of the stops blend.
  - vidcut: the bar has keyframes (`comp.key` with `gradient`) and a menu with Animate, Set Key and Remove Key. Mismatched stop counts pad the shorter list with its last stop.
- Interpolation Space sets the colors between the stops (p. 2359): RGB, HLS, HSV or LAB. Usual: RGB.
  - HLS and HSV turn the hue the shorter way.
  - Two hues half a turn apart blend in a straight line on the hue scale, from 0 (red) to 1. The hue does not go across the end of the scale.
    - Blue to yellow and yellow to blue go through green and cyan.
  - A gray stop has the hue of red.
  - HLS blends L and S in a straight line. HSV blends V and S in a straight line.
  - LAB blends in CIE L\*a\*b\* with the D65 white. The values go to XYZ as linear values with the Rec. 709 primaries, with no gamma.
  - LAB uses the cube root for all values, also near black.
  - LAB can give values below 0.
  - The alpha blends in a straight line.
  - The row is after the gradient bar. `comp.set` sets it with `interpolation_space`.
- Offset moves the gradient along its line (p. 2359). Usual: 0.
  - The place along the line less Offset gives the color.
- Repeat sets what shows past the start and the end (p. 2360). Usual: Once.
  - Once: the end colors go on.
  - Repeat: the gradient starts again. The color comes from the fractional part of the place.
  - Ping-Pong: the gradient goes back and forth. The place −0.44 shows the color of 0.44.
- Sub-Pixel sets the samples in each pixel (p. 2360): 1x1, 2x2, 3x3, 4x4 or 5x5. Usual: 1x1.
  - N x N samples in each pixel are averaged.
  - The samples are k / N of a pixel right of the place of the one sample of 1x1, with k from 0 to N − 1.
  - vidcut: the samples also go up by k / N of a pixel.

The Effect Mask:

- The mask scales the color and the alpha alike.
- Apply Mask Inverted uses 1 − the mask. Multiply by Mask gives the same picture as without it.

The Image tab (pp. 2401–2402):

- Auto Resolution gives the picture the size of the frame format of the composition. Usual: on. The manual calls it Use Frame Format Settings (p. 2401).
  - In the composition of a clip, this size is the size of the clip's own picture, W × H.
- Width, Height and Pixel Aspect show the size, for example 1920, 1080 and (1, 1).
- Without Auto Resolution, the picture has the size of Width and Height. Its blends use that size.
  - As the Foreground of a Merge, a smaller picture goes pixel for pixel in the middle of the Background.
- Pixel Aspect sets the horizontal and vertical pixel scale when Auto Resolution is off. With (2, 1), a pixel is two units wide for a Radial gradient.
- Process Mode: Full Frames, NTSC Fields, PAL/HD Fields, PAL/HD Fields (Reversed) or NTSC Fields (Reversed). Usual: Full Frames.
  - vidcut stores and persists the chosen mode, and renders full frames.
- Depth: Default, 8bit int, 16bit int, 16bit float or 32bit float. Usual: Default.
  - Integer depths clamp to 0 and 1 and quantize to 1/255 or 1/65535. Float depths stay unclamped, and 16bit float rounds to binary16.
- Global In and Global Out limit the active frames inclusively. Outside the range, the generator gives no picture.
- Color Space and Remove Curve linearize RGB with the inverse transfer curve of the chosen space. Alpha stays unchanged.

#### The Fast Noise tool

- The Fast Noise tool makes a picture of Perlin noise (p. 2363).
- It has three inputs (p. 2363):
  - Noise Detail Map: a mask there gives flat noise where the mask is black and full detail where it is white. It works before the colors.
  - Noise Brightness Map: a mask there controls the noise map. With Detail 0, it takes the place of the noise.
  - Effect Mask: a mask there limits the noise to the inside of the mask.
  - The top map input is the Noise Brightness Map, and the bottom map input is the Noise Detail Map. Their tooltips give the names.
  - A picture dropped on the tile joins the Effect Mask. A drop on a map input joins nothing.
- The picture holds the colors of the level as they are. The colors are not multiplied by the alpha.
- The Image tab has the same rows and the same usual values as on the Background (p. 2401).
- The Settings tab has no Blend row. Its Layers rows also name the two maps.
  - vidcut: Blend mixes the picture with a clear picture, as on a Text+.

The Noise tab (pp. 2364–2365):

- Discontinuous gives hard lines along some contours of the noise. Usual: off.
- Inverted gives the negative of the noise. Usual: off.
- Center moves the noise. Usual: (0.5, 0.5).
- Detail adds layers of finer noise. The large pattern stays. Usual: 2.
- Brightness and Contrast change the level of the noise before the colors. Usual: 0 and 1.
- Scale sets how fine the noise is. Lock X/Y off gives an X Scale and a Y Scale. Usual: Lock X/Y on, Scale 2.
- Angle turns the noise. Usual: 0.
- Seethe changes the noise in place. On each frame, a tenth of Seethe Rate adds to Seethe. Usual: 0 and 0.
- With Detail 0, the level is 0.5 plus half of Brightness. Contrast and Inverted do not change it.

The noise:

- The noise has a grid of square cells, with Scale cells across the width. A grid point is at Center.
  - At a grid point, n is about 0.
- Scale multiplies the distance from Center.
- The noise follows the width of the frame. Both directions scale by the width.
- With Lock X/Y off, X Scale works across and Y Scale works up.
- Center moves the noise. Angle turns it counterclockwise about Center, in pixels.
- The level is 0.5 + Contrast × n / 2 + Brightness / 2. n is the noise, from −1 to 1. Inverted changes the sign of n.
- The level is not clamped. With Two Color, the color is not clamped either.
- A part of Detail adds the same part of the next layer.
- Discontinuous uses the absolute value of n:
  - The level is Contrast × |n| + Brightness / 2.
  - With Inverted, the level is 1 − Contrast × |n| + Brightness / 2.
  - With Detail 0, the level is Brightness / 2.
  - Contrast also multiplies the level of two layers.
- Seethe Rate changes nothing at frame 0. On frame f, the noise is the noise of Seethe + Seethe Rate × f ÷ 10.
- A mask on the Noise Brightness Map multiplies the level by the mask.
  - It multiplies the level after Contrast, Brightness, Inverted and Discontinuous.
- A mask on the Noise Detail Map multiplies Detail by the mask.
- A picture reaches a map input only through a mask. A Bitmap mask makes a mask of a picture.

The Color tab (p. 2366):

- Type: Two Color or Gradient. Usual: Two Color.
- Two Color: the level of the noise blends Color 1 into Color 2. Usual: Color 1 (0, 0, 0, 0) and Color 2 (1, 1, 1, 1).
- Gradient: the level of the noise picks a color on a gradient bar.
  - The bar, Interpolation Space, Offset, Repeat and Sub-Pixel are as on the Background. There are no Start and End rows.
  - Offset and Repeat act on the level: the level less Offset gives the color. Sub-Pixel averages the colors of N x N levels in each pixel.
  - Gradient Type: Uni, Linear, Reflect, Square, Cross, Radial or Angle. Usual: Uni.
  - With the usual bar, a level above 1 shows the color of the end stop.

vidcut makes the noise with unit-scaled 3D gradient Perlin noise:

- Each octave uses quintic interpolation and its own gradient seed, with 2x spatial frequency and 0.5x weight. Seethe moves along the third axis.
- At Center, the noise is 0. Across Center at Seethe 0, left and right values are odd-symmetric.
- The grid, Scale, Center, Angle, Lock X/Y, Contrast, Brightness and Inverted are as above.
- A fractional Detail blends the next octave linearly.
- Discontinuous sums the absolute value of each octave. The level before Brightness is then Contrast × that sum.
- Inverted takes the level before Brightness from 1. Without Discontinuous, this changes the sign of n, as above.
- Seethe Rate and the two map inputs are as above.
- The level is not clamped. Past the ends of a gradient, the colors of its end stops go on.

#### The Plasma tool

- The Plasma tool makes bands of color in rings about four circles (p. 2379).
- Its one input is an Effect Mask (p. 2379).
- The picture holds the colors as they are. The colors are not multiplied by the alpha.

The Circles tab (p. 2380):

- Scale changes the size of the whole pattern. Usual: 1.0. It takes 0 to 1000000.
- Operation joins the values of the circles: Add, Subtract, Multiply, Divide, Maximum, Minimum or Difference. Usual: Add.
- Each of the four circles has Circle Type, Circle Center and Circle Scale.
  - Circle Type is a switch: None, Type 1 or Type 2.
  - Usual: circle 1 is Type 1 at (0.33, 0.67). Circles 2, 3 and 4 are Type 2 at (0.67, 0.67), (0.67, 0.33) and (0.33, 0.33).
  - Circle Scale: usual 1.0. It takes 0 to 1000000.
- vidcut: the rows have the number of the circle in their labels, for example Circle 2 Scale.

The Color tab (p. 2380):

- Phase moves the colors of all four channels. Usual: 0.
- Red Phase, Green Phase, Blue Phase and Alpha Phase move the colors of one channel. Usual: 0.0625, 0.1875, 0.3125 and 0.4375.
- The phases take -1000000 to 1000000.

The values:

- u is the distance of a pixel from the middle of a circle, divided by the width × Scale × Circle Scale.
  - The middle of a circle at (x, y) is at the pixel x × width − 1 from the left. Pixels count from 0.
  - It is at the pixel (1 − y) × height from the top.
  - vidcut: a Scale × Circle Scale below 0.0000001 counts as 0.0000001.
- Type 1 gives 6.25 × (√(u² + a²) − a), with a = 0.0000502.
- Type 2 gives 0.351556 × (1 + sin(33.684211 × (√(u² + b²) − b))), with b = 0.0125. The sine takes radians.
- Operation joins the values c of the circles that are not None, from circle 1 to circle 4. The joined value v starts at 0.
  - Add: v + c. Subtract: v − c. Multiply: v × c. Minimum: the smaller of v and c. Difference: |v − c|.
  - Maximum: the larger of v and the fractional part of c.
  - Divide: 1 ÷ (nⁿ × the product of the values), where n is the number of these circles.
    - At the middle of a Type 1 circle, its value is 0. Resolve still gives a finite color there.
    - vidcut: where nⁿ × the product is below 1e-37 in size, v is 0. The pixel stays finite.
- Each channel is 0.5 + 0.5 × cos(2π × (v + Phase + the phase of the channel)).

#### The Mandelbrot tool

- The Mandelbrot tool makes a picture of the Mandelbrot set (p. 2366).
- Its one input is an Effect Mask (p. 2366).

The Generate tab (p. 2367):

- X Position and Y Position: the point of the plane at the middle of the picture. Usual: −0.5 and 0. X Position takes −3 to 2, and Y Position takes −2.1 to 2.1.
- Zoom: usual 1. It takes 1 to 1000000.
- Escape Limit: a point leaves the set at this distance from 0. Usual: 16. It takes 2 to 1000000.
- Iterations: the most steps of a point. Usual: 256. It takes 1 to 1000000.
- Rotation: usual 0, in degrees.

The Color tab (pp. 2367–2368):

- Grad Method: Continuous Potential or Iterations. Usual: Continuous Potential.
- Gradient Curve: usual 0.125. It takes 0 to 1.
- Red, Green, Blue and Alpha Phase: usual 0. Red, Green, Blue and Alpha Repetitions: usual 1.

The values:

- One pixel is 5 ÷ (the width × 1.25^(Zoom − 1)) in the plane.
- The pixel in column i and row j from the top is (i − width ÷ 2, j + 1 − height ÷ 2) pixels from the middle. Pixels count from 0.
  - Rotation turns this offset (dx, dy) to (dx × cos r − dy × sin r, dx × sin r + dy × cos r).
  - X Position and Y Position are then added.
- The steps of a point c: z starts at 0, and each step makes z² + c.
  - The point leaves the set at the first step k where |z| ≥ Escape Limit. It leaves only when k ≤ Iterations − 2.
  - A point that does not leave is 0 in all four channels.
- Continuous Potential gives a level t from G = ln|z| ÷ 2^k at the step k.
  - With g = Gradient Curve, v = (1 − G^g) ÷ g. At g = 0, v = −ln G.
  - t = (v − the lowest v) ÷ (the highest v − the lowest v), over all the points of the picture that leave the set.
  - vidcut: when all these points have the same v, t is 0.
- Iterations gives t = floor((Iterations − 1) × x^p) ÷ (Iterations − 1), with x = (k + 1) ÷ (Iterations − 1).
  - p is 1 − Gradient Curve.
  - vidcut: p is 0.000001 or more.
  - At Iterations 10000, Gradient Curve 1 gives 0.99989 to each point that leaves.
- Each channel is the fractional part of Repetitions × t + Phase. A whole number above 0 gives 1.

#### The Day Sky tool

- The Day Sky tool makes the light of a clear sky by day, from a model of the sky (p. 2360).
- Its one input is an Effect Mask (p. 2361).
- The tool list names it DaySky.

The Controls tab (pp. 2361–2362):

- Latitude 41.38, Longitude 2.15, Day 1, Month January, Time 12.0 and Turbidity 0.0. Day and Month are menus.
- Latitude, Longitude, Time, Turbidity and Exposure take 0 to 1000000.
- Do Tone Mapping: usual on. Exposure: usual 0.72. The Exposure row shows only with Do Tone Mapping on.

The Advanced tab (pp. 2362–2363):

- Horizon Brightness, Horizon Luminance Gradient, Circumsolar Region Intensity, Circumsolar Region Width and Backscattered Light. Each is 1.0.
- Each of them takes 0 to 1000000.

The values:

- The picture is the sky model of Preetham, Shirley and Smits ("A Practical Analytic Model for Daylight", 1999), with the turbidity T.
- Each pixel looks in one direction. Rows and columns count from 0 at the top left.
  - The angle θ from the zenith is 90° × (row + 1) ÷ (height + 1).
  - The azimuth is 360° × column ÷ width, from the south toward the east.
- The place of the sun:
  - The day J counts from 1 on 1 January. February has 28 days.
  - The solar time t is Time + 0.170 sin(4π(J − 80) ÷ 373) − 0.129 sin(2π(J − 8) ÷ 355) + (M − Longitude) ÷ 15.
  - M is 15 × floor(Longitude ÷ 15).
  - The declination δ is 0.4093 sin(2π(J − 81) ÷ 368). The latitude l is Latitude.
  - The sun is at 90° − asin(sin l sin δ − cos l cos δ cos(πt ÷ 12)) from the zenith.
  - Its azimuth from the south is atan2(−cos δ sin(πt ÷ 12), −cos l sin δ − sin l cos δ cos(πt ÷ 12)).
- T = 2 + 4 × Turbidity.
  - Above 1, Resolve gives a sky with no sun ([gotchas](../gotchas.md#resolves-fusion-page)). vidcut keeps T = 2 + 4 × Turbidity.
- The luminance Y and the chromaticities x and y each are the zenith value × F(θ, γ) ÷ F(0, θs).
  - F(θ, γ) = (1 + A e^(B ÷ cos θ)) × (1 + C e^(Dγ) + E cos² γ). γ is the angle to the sun, and θs is the angle of the sun from the zenith.
  - A to E and the three zenith values come from T and θs, as in the paper.
- The sRGB matrix (D65) gives R, G and B from X, Y and Z.
- Where Y is below 0, X and Z are 0. A Horizon Brightness of 2 gives such a Y near the horizon.
- Each Advanced value multiplies one of A to E, for Y, x and y alike.
  - Horizon Brightness multiplies A, and Horizon Luminance Gradient multiplies B.
  - Circumsolar Region Intensity multiplies C, and Circumsolar Region Width multiplies D.
  - Backscattered Light multiplies E.
- Do Tone Mapping multiplies each pixel by k ÷ (1 + k × Y). k is Exposure ÷ the log mean of Y in the picture, exp(mean(ln Y)).
  - vidcut: a Y below 0.000001 counts as 0.000001 in the mean.
