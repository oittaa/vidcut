# Color page

- The HSL picker. Its rule also gives the Hue and Sat values that the LUM picker sets. (Resolve GUI)
- Measure exact 3D Qualifier volume falloff and Despill constants against reference renders. (Resolve GUI)
- Matte Finesse of the Qualifier: measure Blur Radius at other radii and frame sizes, and the rules of Clean Black and Morph.
- The RGB qualifier with a switch off and soft edges: measure if the key gets Q.
- The qualifier picker: measure if it reads the input or the output of the node. (Resolve GUI)
- Find why the LUM picker of Resolve sets Lum up to 0.001 higher than vidcut in 3 of 5 cases. (Resolve GUI)
- Find why a channel value exactly on a hard RGB edge gives the key 1 in one case and 0 in another.
- The other modes of the Sizing palette: Edit, Output, Node and Reference Sizing, and the Input Sizing presets.
- Measure the place of a stabilization between Edit Sizing and Input Sizing. (Resolve GUI)
- Measure the blend between two Input Sizing keyframes. (Resolve GUI)
- Measure whether a window of the grade moves with the Input Sizing. (Resolve GUI)
- The picker of the Hue and Sat curves: a click or a drag in the viewer adds three points.
- Find why Resolve reads the hue curves 0.0017 lower and turns Hue vs Hue 0.27° more.
- Find why two Custom curves of the keyframe cases differ from Resolve by up to 0.04.
- A click that adds a curve point and a drag of that point as one undo step, as in Resolve.
- A drag of a pool clip into the Node Editor makes a matte node of it.
- A new timeline grade with no node, as Resolve has. vidcut starts it with one corrector.
- Effects in a node of a grade. Effects Search on the Color page then puts its effect into the current node.
