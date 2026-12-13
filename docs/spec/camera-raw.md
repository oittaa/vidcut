# Camera Raw

## 8.39 Camera Raw (Ch. 7 pp. 165–177, Ch. 130 pp. 3135–3140)

Camera Raw decoding runs first in source processing, before color space conversion and input LUTs ([§13](order-of-operations.md#13-order-of-operations-pp-287296-3407)).

- vidcut supports two Camera Raw profiles:
  - CinemaDNG stills and numbered image sequences (`.dng`).
  - Blackmagic RAW clips (`.braw`), through the Blackmagic RAW SDK loaded at runtime.
- Three surfaces expose Camera Raw controls:
  - Project Settings holds per-profile defaults (`CinemaDNG`, `Blackmagic RAW`).
  - The Inspector shows Camera Raw settings for a selected RAW clip.
  - The Color page shows the Camera Raw palette (`Camera Raw` tab) for the clip at the playhead.

### Inheritance and decode quality

- Project `Decode Using` selects `Camera Metadata` (default), `Project`, or the format default (`CinemaDNG Default`, `Blackmagic RAW Default`).
- Clip `Decode Using` selects `Project` (default), `Camera Metadata`, `Clip`, or the format default.
- Controls are editable at the project level only when `Decode Using` is `Project`.
- Controls are editable at the clip level only when `Decode Using` is `Clip`.
- Project `Decode Quality` sets the default debayer resolution (`Full Res.` by default).
- Clip `Decode Quality` selects `Use Project Setting` (default) or an explicit resolution.
- CinemaDNG supports `Full Res.`, `Half Res.` and `Quarter Res.`.
- Blackmagic RAW supports `Full Res.`, `Half Res.`, `Quarter Res.` and `Eighth Res.`.
- Export `Force Debayer Highest Quality` decodes every RAW clip at `Full Res.` during export. It is on by default (p. 4121).

### Changes to the controls

- A `White Balance` preset sets `Color Temp` and `Tint` (pp. 171, 176).
- `Color Temp` and `Tint` count only with `Custom`.
- vidcut: a change of `Color Temp` or `Tint` sets `White Balance` to `Custom`. The other one keeps the value that the clip shows.
- vidcut: `Clip` as `Decode Using` starts from the values that the clip shows. A clip with values of its own from before gets them back.
- vidcut: `raw.set` and `project.set` follow the same rules.
  - They change only the values that they get. The other values stay.
  - A value of a control sets `Decode Using` to `Clip` in `raw.set`, and to `Project` in `project.set`.
  - A `Color Temp` or `Tint` together with another preset than `Custom` is refused.
  - In the project settings, an `Exposure`, `Color Temp` or `Tint` turns off its `Use Camera Metadata`. A preset turns it off for `Color Temp` and `Tint`.
  - A project `Color Temp` on `As Shot` turns on `Use Camera Metadata` for `Tint`, and a `Tint` for `Color Temp`. So each clip keeps its own other value.

### CinemaDNG controls

- `Color Science`: `Camera Metadata` (default) or `Gen 4`.
- `White Balance`: `As Shot` (default), `Daylight`, `Cloudy`, `Shade`, `Tungsten`, `Fluorescent`, `Flash`, `Custom`.
- `Color Space`: `Rec. 709` (default), `P3 D60`, `Blackmagic Design`.
- `Gamma`: `Rec. 709` (default), `2.4`, `2.6`, `sRGB`, `Linear`, `Blackmagic Design Film`, `Blackmagic Design Video`.
- `Exposure`: -5.0 to +5.0 stops, default 0.0.
- `Color Temp`: 2000 to 50000 K, default 6500 K.
- `Tint`: -150 to +150, default 0.0.
- Project Settings provides a `Use Camera Metadata` checkbox for `Exposure`, `Color Temp` and `Tint`.
- `Highlight Recovery`: off by default.
- `Apply Pre Tone Curve`: off by default.
- `Apply Soft Clip`: on by default, active when `Apply Pre Tone Curve` is off.
- `Sharpness`: 0 to 100, default 20.
- `Highlights`, `Shadows`, `Color Boost`, `Saturation`, `Midtone Detail`, `Lift`, `Gain`, `Contrast`: -100 to +100, default 0.

### Blackmagic RAW controls

- `Color Science`: `Camera Metadata` (default), `Gen 4`, `Gen 5`.
- `White Balance`: `As Shot` (default), `Daylight`, `Cloudy`, `Shade`, `Tungsten`, `Fluorescent`, `Flash`, `Custom`.
- `Color Space`: `Blackmagic Design` (default), `Rec. 709`, `Rec. 2020`, `DCI-P3 D65`, `DCI-P3 Theater`, `CIE 1931 XYZ D65`, `CIE 1931 XYZ D50 (PCS)`.
- `Gamma`: `Blackmagic Design Film` (default), `Blackmagic Design Video`, `Blackmagic Design Extended Video`, `Blackmagic Design Custom`, `Linear`, `Rec. 2100 HLG`, `Rec. 2100 ST2084 (PQ)`.
- `ISO`: camera metadata by default, or a chosen ISO step.
- `Exposure`: -5.0 to +5.0 stops, default 0.0.
- `Color Temp`: 2000 to 50000 K, default 5500 K.
- `Tint`: -150 to +150, default 0.0.
- Project Settings provides a `Use Camera Metadata` checkbox for `Exposure`, `Color Temp` and `Tint`.
- `Highlight Recovery`, `Gamut Compression`, `Apply LUT` (`Sidecar` or `Embedded`): off by default.
- `Blackmagic Design Custom` gamma adds:
  - `Saturation` (0 to 4, default 1.0), `Contrast` (0 to 2, default 1.0), `Midpoint` (0 to 1, default 0.38).
  - `Highlight Rolloff` (0 to 2, default 1.0), `Shadow Rolloff` (0 to 2, default 1.0).
  - `White Level` (0 to 2, default 1.0), `Black Level` (-1 to 1, default 0.0), `Use Video Black Level` (default off).
- Sidecar files (`.sidecar` beside `.braw`) override embedded metadata on load. `Update Sidecar` writes current settings back, and `Reload Sidecar` reads them again.
