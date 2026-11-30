# Text+ and Merge nodes

- Sort By Distance, the Gradient and Image color types, and the softness of the Text+ shading elements.
- Draw and edit the path of a Text+ in the viewer, with the tools of a polyline.
- Keyframes on the path of a Text+, for an animated shape.
- Measure the Text+ border on a circle at the Line and the Character level, on two lines.
- Measure the Text Box of Text+ with Wrap off and Clip on, at V Anchor -1 and 1.
- Character Level Styling and the text modifiers of Text+.
- Text edits and Center handles of Text+ in the viewer.
- Pictures that reach outside the frame: a Merge or a Tracker with Flatten Transform on keeps its picture there.
- Measure a chain of two Merges that both move the picture: whose filter and Edges read it.
- Measure a turned Merge foreground with Cubic at Size 1, with Invert Transform, and with a move of less than one pixel.
- Measure the area of a Text+, of a Blur and of the output of a Merge.
- Find why a Text+ at Size 0.5 in a Merge is not the full kernel of the Text+ at Size 1.
- Measure the band outside the area of a Merge foreground: the other filters and Sizes, a turn, and mask edges on the left and bottom.
- When the area and the band are measured, give the picture of each node its area. Then stop a Merge read outside them.
- Measure a wide Merge kernel with Wrap, Duplicate and Mirror.
- Read a wide Merge kernel in two passes, across and then down. Then Wrap, Duplicate and Mirror can read the full kernel.
