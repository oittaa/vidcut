# Upscale

- AI upscaling of only the part of the picture that shows.
- Noise Reduction and the Enhanced modes.
- AI Slow refuses HDR media in an HDR timeline. Make it take HDR media there.
  - Test it with `hdr_models scale` on hdr10plus-croatia-av1 and hlg-croatia-av1, in a PQ timeline and in an HLG timeline.
  - The result must be nearer to the real frame than Classic. This applies to the whole frame, the brightest 1% of the pixels and the darkest 1%.
- Add hlg-croatia-av1 to the clips of `hdr_models`.
