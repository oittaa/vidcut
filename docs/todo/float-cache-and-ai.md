# Float pictures

- In an SDR timeline, the AI upscalers and the AI frames of Retime Process and Smooth Cut cut the colors outside 0..1.
  - These are colors of an SDR clip outside the SDR gamut. In a PQ timeline, the test clips have no values outside 0..1.
  - An upscaler: add back the part outside 0..1, enlarged with a bilinear filter.
  - A made frame: move that part of each frame with the motion that the model finds. Do not mix the two frames.
  - Test on tos-720p-mov in an SDR timeline. Its frames 13640 to 15576 have 10% to 21% of their pixels outside 0..1.
- The macOS scaler and the macOS frame rate conversion also cut these colors.
- ProRes 4444, ProRes 4444 XQ and DNxHR 444 cache files: keep the values outside 0..1 with the curve of [X32](../deviations.md#x32-prores-4444-and-dnxhr-444-render-cache-files-hold-only-01). This needs 12-bit input in FFmpeg's ProRes and DNxHR encoders. First measure the ends of that curve and color patches.
