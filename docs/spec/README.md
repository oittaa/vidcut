# Behavior spec

vidcut copies the behavior of DaVinci Resolve by default. This document describes that behavior.

It gives the page numbers of the *DaVinci Resolve 21.1 Reference Manual*. The printed page numbers are equal to the PDF page numbers.

[deviations.md](../deviations.md) lists where vidcut is different. §12 decides the points that the manual leaves open. §13 gives the order in which a picture is processed.

**Legend:**
- **(later)** is not built yet, and comes after the work in progress.
- A page number, for example (p. 774), tells where the manual gives the rule.
- A line that starts with "vidcut:" tells what vidcut does.
- [todo/gaps.md](../todo/gaps.md) lists the Resolve behavior that vidcut does not have.

**Sources:**
- The manual is the default source. A measurement in Resolve checks only a case that the manual leaves unclear, or where two sources conflict.
- The commit message and the PR description hold the measurement, with the version of Resolve.
- The spec holds only the fact. Example: "THE THING: 0.0 to 100.0, step 0.1, default 50.0".
- Do not copy the text of the manual into the repository.

## Files

- [Layout](layout.md): §2
- [Media Pool](media-pool.md): §3
- [Viewer](viewer.md): §4
- [Timeline and tracks](timeline.md): §5, §6
- [Edit functions and Sync Bin](edit-functions.md): §7
- [Timeline editing](editing.md): §8.1–8.10
- [Dissolves](dissolves.md): §8.11
- [Subtitles](subtitles.md): §8.12
- [Text-based editing](text-editing.md): §8.13
- [Titles](titles.md): §8.14
- [Transform and Crop](transform.md): §8.15
- [Effects](effects.md): §8.16
- [Generators](generators.md): §8.17
- [Compound clips, take selectors and nested timelines](compound-clips.md): §8.18, §8.37, §8.38
- [Compositions](compositions.md): §8.19, part 1
- [Compositions: the tools](compositions-tools.md): §8.19, part 2
- [Compositions: the Effects page](compositions-page.md): §8.19, part 3
- [Primaries, Auto Color and Curves](color-correction.md): §8.20, §8.25, §8.34
- [Color page nodes and keyframes](color-nodes.md): §8.21, §8.22
- [Windows and Qualifier](color-windows.md): §8.23, §8.28
- [Magic Mask](magic-mask.md): §8.29
- [Adjustment clips and grades](color-grades.md): §8.24, §8.26, §8.31, §8.32, §8.33, §8.36
- [Stabilization, Smart Reframe and Input Sizing](framing.md): §8.27, §8.30, §8.35
- [Camera Raw](camera-raw.md): §8.39
- [Audio](audio.md): §9
- [Audio page, buses and VCAs](audio-page.md): §9.1–9.6
- [Export](export.md): §10
- [Keyboard shortcuts](keys.md): §11
- [Order of operations and LUTs](order-of-operations.md): §13
- [Timeline interchange](interchange.md): D40

## 1. Scope

**In scope:**
- media pool, viewer, dual timeline
- editing and trimming, speed changes and speed keyframes (D48)
- transitions: Cross Dissolve, Dip to Color, Edge Wipe, Smooth Cut, Push and Slide, fades to and from black, audio cross fades (§8.11)
- clip/track audio levels and waveforms
- the Equalizer of a clip, and the Dialogue Leveler of a clip or a track (§9)
- volume keyframes of a clip (§9, D81)
- keyframes of Transform, Crop and Composite (§8.15, D75)
- Voice Isolation, on a clip or a track (§9)
- ducking, the Ducker Track FX (§9)
- subtitle tracks: cues, subtitle files in and out, Create Subtitles from Audio (§8.12)
- titles: Text, the three lower thirds and Scroll (§8.14)
- a clip's Transform, Crop, Dynamic Zoom, composite mode and opacity (§8.15)
- Auto Color, with neural network by default and Use Legacy Auto Color preference (§8.25)
- the Magic Mask of a corrector: a mask of a person or a thing from clicks on one frame (§8.29)
- stabilization of a clip of a file or of a compound clip (§8.27)
- Smart Reframe of a clip of a video file (§8.30)
- video effects: the four groups of the Effects tab, with keyframes of their values (§8.16)
- generators: the twelve kinds of the Generators section (§8.17)
- compound clips (§8.18)
- take selectors (§8.37)
- nested timelines (§8.38)
- adjustment clips (§8.24)
- compositions of nodes on the Effects page: Blur, the six effects, and Ellipse, Rectangle and Polygon masks (§8.19)
- the input LUT of a media item and of the project, and the output LUT, from a `.cube`, `.vlt` or CLF file ([§13](order-of-operations.md#the-lut-tables))
- the Video Monitor LUT, the Color Viewer LUT and the Scopes LUT ([§13](order-of-operations.md#the-lut-tables))
- Camera Raw decoding and settings for CinemaDNG and Blackmagic RAW ([§8.39](camera-raw.md#839-camera-raw-ch-7-pp-165177-ch-130-pp-31353140))
- Lens Correction with Distortion, keyframes and Analyze (§8.15)
- Quick Export (§10) and the Export page (§10.1)
- the Audio page: the rows of the audio tracks, their headers, the meters and the Mixer (§9.1)

**Later (later):**
- other effects, other transitions, other titles, other generators
- keyframes other than Transform, Crop, Lens Correction, Composite, speed, the clip volume, effect values and the Position, Zoom, Rotation and Opacity of a title
- the Fusion tools that §8.19 does not have
- LUT files other than `.cube`, `.vlt` and CLF ([todo](../todo/luts.md))
- angle switches ([todo](../todo/sync-bin.md)), Live Overwrite
- Replay, voiceover
- AI tools other than Create Subtitles from Audio and Voice Isolation: the other voice and dialogue tools
- Mixer FX other than the Ducker and the Dialogue Leveler, guides
- interchange formats: DRT, AAF, XML

### 1.1 The Cut page and the Edit page

- Resolve has two editing pages. They show the same timelines (p. 643).
  - The Cut page is for fast edits (Ch. 33–39, pp. 635–790). It has one viewer, an upper and a lower timeline, and the smart edit buttons.
  - The Edit page has the precise tools (Ch. 40–53, pp. 792–1141). It has a source viewer, a timeline viewer and one timeline with full track headers.
  - The chapters on effects, transitions, titles, speed, subtitles and keyframes are for both pages (Ch. 54–60, pp. 1143–1269).
- vidcut has both pages ([§2.1](layout.md#21-the-edit-page-pp-794795-810815-822823-1258-1260)). The [todo](../todo/edit-page.md) lists the parts of the Edit page that are still to do.
- A rule with its pages in pp. 635–790 is for the Cut page. A rule from other pages names its page where the two pages differ.
- The table sorts the editing features of vidcut by page. "Not named" means that the chapters of that page do not name the feature.
- The vidcut column tells where vidcut has the feature now.
  - The Edit page of vidcut shows the lower timeline of the Cut page.
  - "Moves" marks a feature of the Edit page only.
  - "Keep asked" marks a feature of the Edit page that can stay on the Cut page too, if the owner agrees.

| Feature | Cut page | Edit page | Spec | vidcut |
|---|---|---|---|---|
| Viewer | one viewer: Source Clip, Source Tape, Timeline (pp. 679–681) | a Source Viewer and a Timeline Viewer (pp. 810–820); Source Tape in the Source Viewer (p. 876) | §4.1 | both pages |
| Multi Source | yes (pp. 679, 682) | the Multicam mode of the Source Viewer (pp. 815, 1035–1048) | §4.1 | both pages |
| Transport, J/K/L, marks, timecode | yes (pp. 640, 687–693, 696, 716) | yes (pp. 816, 864, 869–872) | §4.2–§4.4 | both pages |
| Safe areas, Fast Review, full screen | yes (pp. 640, 682–688) | yes (pp. 817–819) | §4.5 | both pages |
| Timelines | an upper and a lower timeline (pp. 643–644) | one timeline (pp. 822–828) | §5 | both pages |
| Fixed playhead | yes, on at first (pp. 689, 716) | an option of the view (pp. 824, 846–848) | D1 | Cut page |
| Track headers | one header for each video and sound pair: Enlarge, Lock, Solo, Mute, Disable (pp. 647, 678–679, 717) | color, Source Track Selector, Lock, Sync Lock, Solo, Enable or Mute, type, name, number of clips (pp. 823–824, 849) | §5 | both pages |
| Solo in a track header | the Solo of the sound track of the pair | yes (p. 824) | §5 | both pages |
| Track 1 as the main story | yes (pp. 647, 649, 716, 721, 727) | no; the Trim tool and Sync Lock ripple (pp. 1061, 1074–1076) | §6, D21–D25 | Cut page |
| Track types | no; the header menu has only Add Video Track, or Add Audio Track on a sound-only pair, and Delete Track | yes (pp. 808, 848, 850, 954, 1099–1100) | §6 | Edit page and Audio page |
| Links, Link Clips, Linked Selection | no control; Linked Selection is on, and no out-of-sync box shows | yes (pp. 913–917) | §6 | Edit page and Audio page; the Cut page acts with Linked Selection on |
| Resync Clip | yes (pp. 646, 711) | not named | §6 | Cut page; [open cases](../todo/gaps.md) |
| Smart Indicator, Smart Insert | yes (pp. 696–697) | no; Insert edits at the playhead (pp. 889, 982) | §7.1, §7.2 | Cut page |
| Append | a button (pp. 696–697) | Append at End, Shift+F12 (pp. 820, 890) | §7.2 | Cut page; the edit overlay of the Edit page |
| Ripple Overwrite | a button (pp. 696, 698) | the edit overlay, Shift+F10 (pp. 819–820, 890) | §7.2 | Cut page; the edit overlay of the Edit page |
| Overwrite | F10 (p. 701) | the edit overlay, F10 (pp. 819–820, 889) | §7.2 | Cut page; the edit overlay of the Edit page |
| Place On Top | a button (pp. 696, 699–700) | the edit overlay, F12 (pp. 819–820, 890) | §7.2 | Cut page; the edit overlay of the Edit page |
| Close Up | yes (pp. 698–699) | not named | §7.2 | Cut page |
| Source Overwrite | yes (pp. 700–701) | Insert Selected Clips Using Timecode (pp. 895, 991) | §7.2 | Cut page |
| Replace | no | yes (pp. 820, 983–986) | §7.2 | Edit page |
| Fit to Fill | no | the edit overlay, Shift+F11 (pp. 820, 986–988) | §7.2 | Edit page |
| Drag and drop from the pool | its own rules (pp. 694–695) | other rules (pp. 890–896) | §7.3 | Cut page and Edit page |
| Video Only, Audio Only | yes (p. 694) | Alt-drag, Shift-drag and the overlays of the Source Viewer (pp. 893–894) | §2, §7.3 | Cut page; Alt-drag and Shift-drag on the Edit page |
| Sync Bin, Sync Clips window | yes (pp. 706–711) | not named | §7.4, §7.5 | Cut page |
| Source controls, Automatically Create Tracks on Edit | not named | the Source Track Selector (pp. 896–897, 968–970) | §7.6 | Cut page; [moves](../todo/edit-page.md) |
| Select clips, Alt+Shift+V | yes (p. 719) | yes (pp. 899–900) | §8.1 | Cut page |
| Shift+V, Ctrl and the arrow keys | not named | yes (p. 900) | §8.1 | Cut page; [moves](../todo/edit-page.md) |
| Select edits, V and U | yes (p. 720) | yes (pp. 900–902) | §8.1 | Cut page |
| Several selected edits | Ctrl+click selects them (p. 720); a trim rolls them all | yes (pp. 1078–1082) | §8.1 | both pages, with the trim of several |
| Move clips | the rules of Track 1 (pp. 720–723) | the Selection tool overwrites (pp. 943–945) | §8.2 | Cut page |
| Copy, cut, paste | yes (p. 723) | yes, with other rules for the track (pp. 953–954) | §8.3 | Cut page |
| Ripple Cut, Paste Insert | not named | yes (p. 953) | §8.3 | Edit page |
| Match Frame | not named | yes (pp. 947, 1031–1032, 1058) | §4.4 | Edit page |
| Delete | ripples on Track 1, up to the clips over the gap (p. 725) | on a Mac, Delete lifts and Forward Delete ripples (p. 909); on Windows, Backspace lifts, and Delete and Shift+Backspace ripple | §8.4, D9 | both pages |
| Split | the Split button, Ctrl+\ (pp. 646, 723) | the Blade tool, Ctrl+\ (p. 950) | §8.5, §8.6, D2 | both pages |
| Join Match Edit Clips | yes (p. 646); Delete on a through edit | Delete on a through edit (p. 951) | D49 | both pages |
| Resize, roll, slip with the pointer | yes (pp. 726–727) | yes (pp. 943–944, 1063–1066) | §8.6 | both pages |
| Slide with the pointer | no; slide only in Dynamic Trim (p. 731) | the Trim tool (p. 1064) | §8.6 | the Trim tool on the Edit page; on the Cut page in Dynamic Trim only |
| Trim Editor | in the viewer (pp. 729–730) | in the place of the Source Viewer (pp. 1067–1068) | §8.6, D52 | both pages |
| Two or four frames during a trim drag | not named | Multiview Edit Preview (pp. 1063–1067) | §8.6 | Edit page |
| Safe Edit, Trim to Audio | yes (pp. 718, 732) | not named | §8.6 | Cut page |
| Trim Start and End to Playhead | Edit Actions (p. 729) | the Trim menu (pp. 1086–1088) | §8.6, D4 | Cut page |
| Roll Start and End to Playhead | the Trim menu | the Trim menu (p. 1088) | §8.6 | both pages |
| Change Clip Duration | yes, with Extend Beyond Clip Length (p. 693) | yes (p. 946) | §8.6 | Cut page |
| Change Clip Speed | the Inspector and the Speed tool (pp. 737, 769) | the Inspector and the speed controls (pp. 922, 1216–1218) | §8.6, D48 | Cut page |
| Dynamic Trim | yes (pp. 730–732) | yes (pp. 1085–1086) | §8.6, D32 | Cut page |
| Trim with `,` and `.` | not named; the keys act | yes (pp. 945, 1069–1070) | D20 | both pages |
| J/L cuts | in the band of a main track (p. 728) | Alt-click selects one part of a linked edit (p. 914) | §8.7 | Cut page |
| Snapping | yes (pp. 716–717) | yes (p. 852) | §8.8 | Cut page |
| Markers | yes (p. 718) | yes, and flags (pp. 1012–1025) | §8.9 | Cut page, and the flags of the Edit page |
| Undo and History | yes (pp. 651–652) | yes (pp. 834–835) | §8.10 | Cut page |
| Transitions | the Cut, Dissolve and Smooth Cut buttons (p. 758) | the Effects Library (pp. 802–804, 1157–1174) | §8.11 | Cut page |
| Subtitles | yes (p. 702) | yes (pp. 1227–1248) | §8.12 | Cut page |
| Text-based editing | yes (p. 714) | yes (pp. 994–1009) | §8.13 | Cut page |
| Titles, generators, effects | yes (pp. 762–766) | yes (pp. 1143–1156, 1175–1197) | §8.14, §8.16, §8.17 | Cut page |
| Compound clips | New Compound Clip only; Open in Timeline and Decompose in Place are gray | yes (pp. 1051–1055) | §8.18 | New Compound Clip: both pages; Open in Timeline and Decompose in Place: Edit page and Audio page |
| Take selectors | not in the manual | yes (pp. 1050–1051, 4342) | §8.37 | Edit page |
| Nested timelines | not in the manual | yes (pp. 1055–1058) | §8.38 | Edit page |
| The Inspector | yes (pp. 733–755) | yes (pp. 918–940) | §8.15 | both pages |
| The Tools of the viewer | yes (pp. 766–771) | the overlay menu of the Timeline Viewer (p. 815) | §8.15, §8.16 | both pages |
| The Keyframes tab | yes (pp. 636, 1255) | yes, also in a window of its own (pp. 795, 1255, 1260) | §2, §2.1 | both pages; the window on the Edit page |
| The keyframe tray | yes (p. 1259) | yes (pp. 827, 1259) | §2 | both pages |
| Mark > Add Audio Keyframe | off | yes | §2 | both pages; [moves](../todo/edit-page.md) |
| The volume line on clips, its keyframes | no | yes (pp. 1109, 1112–1113) | §9, D77, D81 | Edit page and Audio page |
| Fade handles on clips | no | yes (pp. 1113–1114) | §9 | the Edit page and the Audio page |
| The Mixer | yes (pp. 649–650) | yes (pp. 1125–1126) | §9 | both pages |
| Ripple Delete Silence, Detect Scene Cuts | yes (pp. 690, 773) | yes (pp. 963, 1124) | §5, D29 | Cut page |
| Boring Detector | yes (p. 690) | not named | §5 | Cut page |
| Paste Attributes | yes (p. 702) | yes (pp. 1155–1156) | §8.26 | Cut page |
| Keys with † in §11 | not named | yes (pp. 864, 870–871, 889–890, 1069–1070) | §11, D13 | Cut page; F9 to F12 and the transport keys: [keep asked](../todo/edit-page.md); the others: [moves](../todo/edit-page.md) |

## 12. Decisions on gaps and contradictions

Each decision applies until the manual or a test shows that Resolve behaves differently. Then the decision and the code change.

Each decision is in the file of its area, under Decisions:

- [Layout](layout.md#decisions): D72
- [Media Pool](media-pool.md#decisions): D33, D37, D38, D39, D41, D53, D59, D99
- [Viewer](viewer.md#decisions): D16, D17, D42, D47, D51, D54, D60, D74, D90, D91, D98
- [Timeline and tracks](timeline.md#decisions): D1, D21, D22, D27, D30, D31, D43
- [Edit functions and Sync Bin](edit-functions.md#decisions): D3, D5, D6, D7, D8, D10, D11, D15, D18, D23, D24, D26
- [Timeline editing](editing.md#decisions): D2, D4, D9, D14, D19, D20, D25, D32, D36, D48, D49, D52, D55, D68
- [Dissolves](dissolves.md#decisions): D50
- [Subtitles](subtitles.md#decisions): D56, D57, D58, D61, D62, D64, D69, D70, D71, D78, D79
- [Text-based editing](text-editing.md#decisions): D63, D73
- [Titles](titles.md#decisions): D65, D66, D67
- [Transform and Crop](transform.md#decisions): D75, D92, D93
- [Audio](audio.md#decisions): D12, D28, D29, D76, D77, D80, D81, D82, D83, D84
- [Export](export.md#decisions): D44, D45, D46
- [Keyboard shortcuts](keys.md#decisions): D13, D85
- [Order of operations and LUTs](order-of-operations.md#decisions): D34, D35
- [Timeline interchange](interchange.md#decisions): D40
