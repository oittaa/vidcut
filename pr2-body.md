## What changed

Move-only PR organizing every file in `crates/vidcut-window/src/` into the four Step 26 layers (`frame/`, `pages/`, `panels/<panel>/`, `controls/`), with only `lib.rs` and `bridge.rs` remaining at root, and adding the Step 26 layer-boundary checks to `scripts/check.sh`.

- **Root:** `lib.rs`, `bridge.rs`
- **`controls/` (9 files):** `dialog.rs`, `folders.rs`, `kept.rs`, `number.rs`, `reach.rs`, `row.rs`, `theme.rs`, `tiles.rs`, `video.rs`
- **`frame/` (13 files):** `app.rs`, `desk.rs`, `keyboard.rs`, `shortcuts.rs`, `window.rs`, `workspace.rs`, `dialogs/` (`mod.rs`, `cache_manager.rs`, `help.rs`, `history.rs`, `key_sets.rs`, `preferences.rs`, `project.rs`)
- **`pages/` (14 files):** `mod.rs`, `audio_page.rs`, `bar.rs`, `color_page/` (`mod.rs`, `graph.rs`, `model.rs`, `nodes.rs`, `palettes.rs`, `qualifiers.rs`, `tests.rs`, `wheels.rs`), `edit_page.rs`, `effects_page.rs`, `layouts.rs`, `palette.rs`, `screens.rs`
- **`panels/` (14 panel folders):**
  1. `color/` (grade curves, keys, windows, magic mask, registers, tracker graph/paths, versions, window overlay/tracker)
  2. `color_groups/`
  3. `export/` (`mod.rs`, `export_page.rs`, `thumbnail_timeline.rs`)
  4. `gallery/`
  5. `inspector/`
  6. `keyframe_editor/`
  7. `library/`
  8. `node_editor/`
  9. `pool/`
  10. `scopes/`
  11. `sound/`
  12. `text/`
  13. `timeline/` (including `board/` shaders)
  14. `viewer/`
- **`scripts/check.sh`:**
  - Updated the Resolve exception path (`panels/inspector/effects.rs`) and `window panels` file paths.
  - Temporarily noted `pages/effects_page.rs:EffectsPage` as `pub(crate)` during Step 26 while split color panels decouple from `EffectsPage`.
  - Added `window four layers (step 26)` failing on files outside `frame/`, `pages/`, `panels/`, `controls/`, upward layer refs, cross-panel refs, and `impl Workspace` in `panels/`, with an explicit **370-entry allowlist** (`127 upward`, `142 cross`, `101 impl_workspace`) to shrink to zero across the remaining Step 26 PRs.

## What I decided myself

- Kept `pages/bar.rs`, `pages/layouts.rs`, `pages/palette.rs`, and `pages/screens.rs` in `pages/` and `panels/export/export_page.rs` in `panels/export/` because they directly access private fields of `PagesUi` and `ExportUi` respectively; they move cleanly once decoupled in later Step 26 PRs.
- Split `color/` into `panels/color`, `panels/color_groups`, `panels/gallery`, `panels/node_editor`, `panels/scopes`, `pages/color_page`, and `pages/effects_page`.
- Did not change behavior, control signatures, or test assertions.

## What I did not try

- Did not open the vidcut GUI window (pure move + import/visibility adjustments).

## Answers that changed

None (engine untouched).

## Check results

- `scripts/check.sh fast`: **OK** (all architecture checks including the new `window four layers (step 26)` check, `docs: names and links`, `rustfmt`, `clippy -D warnings`, and all unit tests including 365 `vidcut-window` tests passed).

## To try in the window

- Smoke-open every page (Cut, Edit, Effects, Color, Audio, Export) and confirm panels, timeline shaders (`board/*.wgsl`), dialogs, and menus render identically to before.
