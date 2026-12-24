# Keyboard shortcuts

## 11. Keyboard shortcuts

- The table gives the keys of vidcut's Cut page. They come from the Cut chapters (pages in §4–§10). Edit-page keys fill the gaps (†; D13).
- D13 names the keys that do another thing on the Edit page.
- The manual's Mac keys have their Linux and Windows names here: Command is Ctrl, and Option is Alt.
- macOS keeps the keys of the manual.
- Shortcuts do nothing while a text field has focus, or while a modal question shows.
- Esc dismisses the question and does nothing (Cancel, or Keep Running when quitting).
- The table gives the default keys. The Keyboard Customization window (p. 121), `keys.set`, `keys.reset` and `keys.use` change them.
- File > Keyboard Customization… opens that window.
  - An action can have several keys, or no key.
  - A key belongs to one action. vidcut refuses a key that another action uses, and names that action (X22).
  - A key file can give one key to two actions of one level. The import keeps the key on both, as Resolve does.
    - The row of each such action has a warning mark (p. 125). Its tooltip names the other actions.
    - A click on the mark selects that key on the on-screen keyboard. The Active Key list then shows all its actions (p. 125).
    - `keys.list` gives these keys in `conflicts`.
    - A press of such a key does none of these actions.
    - The manual tells of a warning dialog on such a press (p. 126). Resolve opens no dialog.
    - At the application level, vidcut names the key and its actions in the status line.
    - vidcut: at a panel level, such a key does its application action, as a key with no action there does.
    - For one pair, Resolve does Add Marker and not Mark In. vidcut does neither ([todo](../todo/shortcuts.md)).
  - A key works at one level: the application, or a panel (pp. 123–124). The keys of the panel that has the focus go first. A key with no action there does its application action.
  - The Media Pool has no level of its own. Its Remove Clips command is the Delete command of the application, with the same keys.
  - A click in the Media tab gives the Media Pool the focus, and a click in another place takes the focus away.
  - While the Media Pool has the focus, a line in the accent color is at the top of the tab.
  - With the focus in the Media Pool, Delete and Lift remove the selected media, as Remove in [§3](media-pool.md#3-media-pool-ch-34-pp-653675) tells. Select all and Select nothing act on the media that it shows.
  - This occurs only while the Media tab is on the screen. The Effects page and the Export page do not show it.
  - The Transcription window has its own level. There, X selects the sentence, and a key of that level can also have an action in the main window.
  - The Color page has its own level too. There, its keys go first.
  - The keyframe views have their own level too. Their Copy, Cut, Paste and Delete keys bind apart from the main window.
  - On the Color page, Ctrl+[, Alt+] and the Mark menu act on the keyframes of the grade ([§8.22](color-nodes.md#822-color-page-keyframes-pp-34533465)).
  - The manual: on the Edit page, a key of a node action and of another action does the other action. The node actions do not apply there (p. 125).
- The on-screen keyboard is under the dropdown of the key sets (p. 122):
  - A click on a modifier key turns it on or off. A click on another key selects it.
  - The Active Key list under the keyboard shows the actions of that key with these modifiers, at each level (p. 122). `keys.list` with `key` gives the same list.
  - The picture on p. 122 shows a diagonal and a number on a key that has an action with the modifiers that are on. vidcut gives such a key a lighter color.
- Key sets (pp. 122, 124):
  - A key set gives keys to actions. vidcut's own set is the table.
  - The table gives the keys of the built-in DaVinci Resolve preset. This applies to the actions that have a command of Resolve. The keypad keys are not in it ([todo](../todo/egui-keypad-keys.md)).
  - The keys in force come from one set. The dropdown at the top right of the window selects the set, and `keys.use` does the same.
  - The changes of keys and the picks of a set in the window make a draft. The keys in force change only at Save.
  - The dropdown shows "*" after the name of the set when the keys of the window differ from that set.
  - A changed key has a button that puts back the key of the set.
  - With changes, a pick of another set asks "Discard Changes?", with Cancel and Discard. Cancel has the focus.
  - vidcut: with a draft, the bottom of the window has Cancel and Save. Without a draft, it has Close.
  - With a draft, Cancel and a close of the window ask "Discard Changes?", with Cancel and Discard. Cancel has the focus. Discard closes the window.
  - When the window opens again, it shows the keys in force.
  - vidcut: in the window, Undo and Redo go back and forward through the changes of the draft.
  - `keys.set`, `keys.reset` and `keys.use` change the keys in force at once, with no draft. Then the dropdown shows "*" too, and Save writes those keys.
  - The Option menu at the right of the dropdown has Save As New Set…, Import Set…, Export Set and Delete Set, in this order (p. 124).
  - Export Set lists all the sets. Delete Set lists the user's sets, and it is gray when the user has no set.
  - The trash button deletes the set in force (p. 124).
  - Each delete asks first, for example 'Delete "My Keys"?', with Cancel and Delete. Cancel has the focus.
  - Save As New Set… (`keys.save`) asks for a name. The field holds the name of the set in force.
  - It saves the keys of the window under that name. That set is then in force.
  - A user's set keeps the built-in set that it changes, its base. A new set gets the base of the set in the window.
  - Save puts the keys of the window in force. With changed keys of a user's set, it writes them into that set first.
  - vidcut: Save without changed keys puts the picked set in force. After Save, the window stays open.
  - On a changed built-in set, Save asks for a name, as Save As New Set… does. A built-in set does not change.
  - Export Set (`keys.export`) writes a set to a key file. The file name that it offers is the name of the set and " Keys.txt".
  - Import Set… (`keys.import`) adds the set of a key file, with the name of the file. The imported set is then in force.
    - The import asks no question.
  - A key file is a text file:
    - The first line names the base of the set, for example `import "Adobe Premiere Pro"`. An empty line follows.
    - In this line, vidcut's own set is "DaVinci Resolve".
    - Then each command whose keys differ from the base has a line like `editUndo := Ctrl+Z`. The names are the command names of Resolve.
    - A line gives all the keys of its command, with " | " between them. It replaces all the keys of that command.
    - `editUndo :=` gives the command no key.
    - A line that starts with `#` is a comment.
    - Del, PgUp, PgDown and Return are Delete, Page Up, Page Down and Enter. "Copy", "Cut" and "Paste" are Ctrl+C, Ctrl+X and Ctrl+V.
    - On macOS, Ctrl is Command and Meta is Control.
    - Resolve writes CR CR LF line ends ([gotchas](../gotchas.md#resolves-key-files)). vidcut writes LF line ends. It reads LF, CR LF and CR CR LF.
  - vidcut writes a line for each command whose keys differ from the base. Keys in another order are not a difference.
    - A built-in set gives only the import line. In Resolve, that file gives the keys of that preset.
    - Split has two commands: Ctrl+B is `editBladeRazor` and Ctrl+\ is `editM2SplitClip`. Another key goes to the first command.
    - `editDelete` (Shift+Backspace and Delete) is Delete. `editBackspace` (Backspace) is Delete Selected.
    - vidcut writes Esc for Escape and Ins for Insert. Resolve reads these names.
  - vidcut: an action that has no command of Resolve gets a comment line, like `#vidcut ducking := Alt+D`. vidcut reads its own files back with all their keys.
    - Resolve reads this line as a comment, with no error.
    - Its keys have the same names as in the command lines, for example `#vidcut lift := Alt+Del`.
  - An import starts from the set that the import line names. The new set gets the base of that set.
    - An action that gets the keys of the table, in any order, keeps the table.
  - A file without an import line lists all commands. A command that it leaves out has no key, as in a built-in preset.
    - An import of such a file does the same. The keys of the Fusion page stay.
    - The base of the new set is vidcut's own set.
  - An action that has a command of Resolve and no line keeps the keys of the set that the import line names.
    - It also keeps a key that a line gives to another command.
    - `keys.import` lists each such key in `conflicts`, with its level and its actions. The import asks no question.
  - An import leaves out these lines and keys. `keys.import` names them in its answer.
    - The commands that vidcut does not have.
    - The keypad keys, which vidcut can't tell apart ([todo](../todo/egui-keypad-keys.md)).
    - Meta outside macOS, where vidcut has no such modifier.
  - vidcut: an import drops the draft without a question.
  - A delete of the set in force puts vidcut's own set in force, with its keys.
  - Reset puts back the keys of the set in force.
  - The built-in sets are vidcut's own set and the sets of other editors (p. 122): Adobe Premiere Pro, Apple Final Cut Pro X, Avid Media Composer and Pro Tools.
  - A set of another editor gives the keys of the Resolve preset of the same name. This applies to the actions that have a command of Resolve.
  - The presets of Adobe Premiere Pro, Apple Final Cut Pro X and Avid Media Composer leave out 20 of these commands. The Pro Tools preset leaves out 3.
  - A command that a preset leaves out has no key in that preset.
  - The sets do not have the keypad keys of the presets ([todo](../todo/egui-keypad-keys.md)).
  - The Apple Final Cut Pro X preset gives Meta+M to Delete Marker. On macOS, Meta is Control.
    - On macOS, the set gives Delete Marker Control+M. On the other systems, it gives Delete Marker no key.
  - The Avid Media Composer preset gives V to Insert and to Select Nearest Edit Point, with a warning mark on both.
    - Its file writes `v` for the second. Resolve shows it as V.
    - The set gives V to Smart Insert and to Nearest Cut.
  - The actions that have no command of Resolve keep their keys from the table.
  - A set lists only the actions whose keys are different from the table. The other actions have their keys from the table, less the keys that a listed action has.
    - A set also lists each action that has a key of another listed action of its level.
- These keys and gestures do not change:
  - The wheel, click and drag gestures. They have no key.
  - The number keys of the Sync Bin, Multi Source and the Transcription window. The number is on the screen.
  - Esc, other than the key that leaves the full screen. It closes or cancels the thing that is open.
  - Enter and Esc in a text field or a dialog.
  - Up, Down, Enter and Esc in the History window. They move in its list.
  - The editing keys of a text field.

| Key | Action |
|---|---|
| Space | Play / stop |
| J / K / L | Shuttle back / stop / forward |
| K held + J/L held, or a tap of J/L† | Half-speed play / single-frame step (D54) |
| ← / → (Shift: 1 s)† | Step a frame |
| Up / Down | Previous / next edit |
| Ctrl+Alt+; / Ctrl+Alt+' | Previous / next gap (§8.4) |
| Shift+Up / Shift+Down | Previous / next marker |
| Home / End† | Timeline start / end |
| Ctrl+/ | Loop playback |
| I / O | Mark In / Out |
| X | Mark Clip (§8.4); while Ripple Delete Silence is open, keep or cut the stripe at the playhead |
| Shift+I / Shift+O† | Go to In / Out |
| Alt+X | Clear In and Out |
| Alt+Shift+I / Alt+Shift+O | Mark Video In / Out (Edit page, §4.4) |
| Ctrl+Alt+I / Ctrl+Alt+O | Mark Audio In / Out (Edit page, §4.4) |
| Alt+Shift+X / Ctrl+Alt+X | Clear the Video / Audio In and Out (Edit page, §4.4) |
| = / + / − | Go to timecode / relative jump |
| Q | Viewer: Timeline ↔ last source mode |
| F9† | Smart Insert |
| F10 | Overwrite |
| Shift+F10† | Ripple Overwrite |
| F12† | Place On Top |
| Shift+F12† | Append |
| Ctrl+\ or Ctrl+B | Split at playhead: the selected clips and subtitles there, or with nothing selected, every clip there |
| Ctrl+T | Dissolve (§8.11) |
| Delete / Shift+Backspace | Delete (ripples, §8.4); a selected dissolve; selected subtitles; selected volume keyframes (D85) |
| Backspace | Delete Selected: as Delete; on the Edit page, it lifts the selected clips and leaves their gap (§8.4) |
| [ / ] | Previous / next volume keyframe of the selected clips (D85) |
| Alt+click on the volume line | Add a volume keyframe (§9) |
| Alt+drag on the volume line | Add a volume keyframe and move it (§9) |
| 1 to 9 | In Multicam mode, Cut to Angle 1 to 9 (§3) |
| Alt+click on an angle of the multicam grid | Switch the part at the playhead to that angle, with no cut (§3) |
| Alt+Shift+Left / Alt+Shift+Right | Previous / next page of angles in the multicam grid (§3) |
| Alt+Delete | Lift the selection (D9) |
| Ctrl+C / Ctrl+X / Ctrl+V | Copy, cut or paste clips and timeline volume keyframes (§9). Keyframe views have their own Copy, Cut, Paste and Delete keys (§2). |
| Alt+V | Paste Attributes (§8.26) |
| Alt+A | Voice Isolation of the selected clips on or off (§9) |
| Alt+Shift+D / Alt+Shift+G | Fade In / Fade Out to Playhead on the selected clips (§9) |
| Ctrl+Alt+= / Ctrl+Alt+−† | Increase / Decrease Audio Level 1dB of the selected clips (§9) |
| Alt+Shift+= / Alt+Shift+−† | Increase / Decrease Audio Level 3dB of the selected clips (§9) |
| Ctrl+[ / Alt+] | Add / delete a keyframe on the selected rows of the Keyframes tab or the keyframe tray (§2) |
| Ctrl+] | Color page: add a Static keyframe to the grade ([§8.22](color-nodes.md#822-color-page-keyframes-pp-34533465)) |
| Alt+Shift+C | Color page: Auto Color on the current node ([§8.25](color-correction.md#825-auto-color-pp-117-771-31283129)) |
| Ctrl+Alt+G | Color page: Grab Still ([§8.31](color-grades.md#831-gallery-and-apply-grade-pp-3050-33323348-33613366-3400-3405)) |
| Alt+1 to Alt+8 | Color page: Save Memory A to H ([§8.31](color-grades.md#831-gallery-and-apply-grade-pp-3050-33323348-33613366-3400-3405)) |
| = / − | Color page: Apply Grade From One Clip Prior / Two Clips Prior ([§8.32](color-grades.md#832-copying-grades-between-clips-pp-33613364-3464)) |
| Ctrl+B / Ctrl+N / Ctrl+Y / Ctrl+U | Color page: previous, next, new and default grade version ([§8.36](color-grades.md#836-grade-versions-pp-157158-3054-31103111-33513360)) |
| Ctrl+T / Alt+T / Ctrl+Alt+T | Color page: Track Forward / Track Reverse / Track Stop of the current window ([§8.23](color-windows.md#823-windows-pp-32653279)) |
| Alt+Right / Alt+Left | Color page: track the current window one frame forward / in reverse ([§8.23](color-windows.md#823-windows-pp-32653279)) |
| Ctrl+A / Ctrl+Shift+A | Select all / deselect all |
| Alt+Shift+V | Select clips under the playhead |
| Shift+V† | Select one clip under the playhead (§8.1) |
| Ctrl+Left / Ctrl+Right / Ctrl+Up / Ctrl+Down | Select the previous / next clip, or a clip above / below (§8.1) |
| V / U | Select nearest edit / cycle edit side |
| , / . (Shift: 5 frames)† | Trim the selected edits a frame; on the Cut page, else move the selected clips (D20) |
| D | Disable / enable clip video |
| Alt+D | Ducking of the selected clip's track on or off (X11) |
| Ctrl+D | Change clip or dissolve duration |
| A / T / B (Edit page) | Selection / Trim / Blade tool; hold to spring-back (§8.6) |
| R† | Tap: Change speed (D48); hold-drag clip edge: Rate Stretch |
| Ctrl+Alt+drag / Shift+Ctrl+Alt+drag | Select or add timeline frame ranges (Edit page) |
| Shift+T | Crop handles on the selected clip, on or off (§8.15) |
| Shift+` | The handles of the viewer's tool, off or on (§8.16) |
| F4 | Audio page: the Automation button on or off ([§9.4](audio-page.md#94-automation-pp-3896-39733979-39893991-3994)) |
| Alt+click / Ctrl+Alt+click on an automation line | Add a point / remove the point ([§9.4](audio-page.md#94-automation-pp-3896-39733979-39893991-3994)) |
| Wheel / Alt+wheel over the picture, with the Transform handles | Zoom / turn it (§8.15) |
| Enter | Edit the selected subtitle (§8.12); on the Edit page, else open the selected clip in the Source Viewer (§8.1) |
| N | Snapping on/off |
| M / Alt+M | Add or edit / delete marker |
| Alt+B | Create a subclip of the clip in the Source Clip viewer |
| Click an edit | Trim Editor (D52) |
| W | Dynamic Trim on/off |
| E (Edit page) | Extend Edit (§8.6) |
| Shift+[ / Shift+] (Edit page) | Trim Start / Trim End (§8.6) |
| Ctrl+Shift+[ / Ctrl+Shift+] (Edit page) | Ripple Start / Ripple End (§8.6) |
| Alt+F1 to Alt+F9 (Edit page) | Auto Select V1 to V8, or all video tracks (§5) |
| Ctrl+Alt+F1 to Ctrl+Alt+F9 (Edit page) | Auto Select A1 to A8, or all audio tracks (§5) |
| Alt+Shift+1 to Alt+Shift+9 | Lock or unlock V1 to V8, or all video tracks (§5) |
| Alt+Shift+F1 to Alt+Shift+F9 | Lock or unlock A1 to A8, or all audio tracks (§5) |
| Shift+S | Audio scrubbing on/off |
| Alt+wheel | Zoom the lower timeline |
| Ctrl+wheel | Move along the timeline |
| Wheel over the lower timeline's tracks | Scroll them, when they do not fit (X8) |
| Ctrl+Z or ` / Ctrl+Shift+Z | Undo / redo |
| Ctrl+I | Import media |
| Shift+Ctrl+N | New bin |
| Ctrl+Shift+P | Command palette (`command_palette`) |
| Alt+F / Shift+F / Esc† | Enhanced viewer / full screen / exit |

## Decisions

- **D13. Keys.**
  - **Cut page:** keys that the Cut chapters do not give come from the Edit page. §11 marks them with †.
    - These keys do their command of the application level:
      - End, Shift+I, Shift+O, Left, Right, Shift+Left and Shift+Right.
      - F9, Shift+F10, F12 and Shift+F12. F9 is Smart Insert there, not the Insert of the Edit page.
      - Shift+V and Ctrl with the arrows ([§8.1](editing.md#81-selection-pp-719720)).
    - Home on the Cut page is not Timeline Start. The viewer shows an earlier frame and plays to the frame where Home was pressed.
      - vidcut: Home goes to the timeline start.
      - Playback > Go To > Timeline Start goes to the start on the Cut page. On the Edit page, Home goes to the start.
    - R with a clip selected opens the Speed tool under the viewer, not a window. With nothing selected, R does nothing.
      - On the Edit page, R opens the Change Clip Speed window.
      - vidcut does the same. On the Cut page, R also shows the Tools row.
    - With nothing selected, `,` and `.` change nothing, also with Shift. [ and ] with no keyframes do not move the playhead.
    - In the Keyboard Customization window of Resolve, only Ctrl with the arrows, Delete, Backspace and Shift+Backspace have a command of the Cut Timeline level.
    - Delete, Backspace and Shift+Backspace do the same thing ([§8.4](editing.md#84-delete-pp-721-724725)).
    - Alt+Delete has no command at any level, and it does nothing on both pages. vidcut gives it its own Lift (D9).
    - Q goes from the timeline to the source mode used last, as the manual says (p. 696).
      - After Source Tape, Q goes to Source Tape. After Source Clip, Q goes to Source Clip.
      - A double-click on a clip in the Media Pool changes the viewer to Source Clip.
    - T and A do nothing on the Cut page. They do not change the tool of the Edit page.
      - vidcut does the same. A, T and B do nothing on the Cut page. The Transform button of the viewer's Tools row stays.
    - In the Trim menu, Normal Edit Mode, Trim Mode, Range Selection Mode, Focus Mode and Blade Edit Mode are gray.
      - Dynamic Trim Mode, Toggle Slip/Slide Mode and Trim Editor are on.
  - **Edit page:** the keys of the Edit chapters (pp. 795, 889–890, 967–968, 1069–1070). Some keys of §11 do another thing there:
    - F9 is Insert at the playhead, not Smart Insert (pp. 889, 982).
    - Shift+F11 is Fit to Fill (p. 987). vidcut: Shift+F11 does nothing on the Cut page.
    - F11 is Replace (p. 984). vidcut: F11 does nothing on the Cut page.
    - A, T and B choose the Selection, Trim and Blade tools (pp. 950, 1069).
      - vidcut: Transform has no key. The Transform button of the viewer's Tools row and the clip menu show its handles.
    - Q goes between the Source Viewer and the Timeline Viewer (p. 795).
    - The manual says that V selects the nearest edit on the lowest track with its Source Track Selector on (p. 902). On the Edit page, V skips tracks with Auto Select off (p. 906, D36).
    - The Delete key of a Mac lifts, and Forward Delete ripples (p. 909). On Windows, Backspace lifts, and Delete and Shift+Backspace ripple all tracks (§8.4).
      - On a selected gap, the Delete key of a Mac closes the gap (p. 912). On Windows, Backspace closes it too.
    - Shift with `,` or `.` moves by a fast nudge, 5 frames at first (pp. 945, 1069–1070). The Cut page does the same (D20).
- **D85. Keyframe keys** (§11; pp. 1113, 1251).
  - In the manual, [ and ] go from keyframe to keyframe (p. 1251). Backspace deletes the selected keyframes (p. 1113).
  - vidcut: on the Edit page and the Audio page, [ and ] go to the previous and the next volume keyframe of the selected clips. Only keyframes inside the clips count.
  - The Cut page has no volume line (§9). There, [ and ] go to no volume keyframe.
  - While Ripple Delete Silence is open, [ and ] go to its stripes (§9).
  - Delete and Backspace remove the selected keyframes, and nothing else.
