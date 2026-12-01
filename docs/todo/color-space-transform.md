# Color Space Transform

- Add the other color spaces and gammas of the menus (spec §8.16). Check each one against a render of Resolve.
- Tone Mapping Method: Simple, Luminance Mapping, DaVinci and Saturation Preserving, with their sliders. Then make DaVinci the default.
- Tone Mapping Clip: measure the limit of an HLG output with Max. Output on, and ACEScct above 247.9.
- Gamut Mapping Method: Saturation Compression.
- Use HDR Standard Conversion. Measure it off with the OOTF boxes on.
- Make the OOTF boxes change with the menus. Measure the rule.
- DCDM: measure its White Point Adaptation, which is not plain CAT02.
- Measure Use timeline as the output, and in an HLG timeline.
- Measure Use Alpha off.
- Put the effect on a node of a grade. There it gives the values of the effect on the clip.
- The tool on the Effects page.
