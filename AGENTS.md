# AGENTS.md

## Judgment calls

1. **Use Resolve as a baseline, not a ceiling.** Default to DaVinci Resolve on ambiguous NLE mechanics, prefer better UX, and preserve OTIO round-trip where possible.
2. **Keep one float pipeline.** Fix a faulty stage instead of special-casing a failing input.
3. **Every GUI action uses a `Request`.** Keep CLI, IPC, MCP, and GUI on one vocabulary with full undo and redo.
4. **Unit tests check one behavior.** Write fixed expected outputs without re-implementing production logic. Avoid windows, real media, and timing.
5. **GPU first when correct.** Keep GPU decoding and encoding on where results match. Record hardware exceptions in `GpuDecoder::why_not`.
6. **Pass encoder settings as given.** Ask before converting a user preference, and report any conversion in the UI and export report.
7. **Short GUI controls.** Use Title Case labels and `vidcut-window/src/controls/dialog.rs` layouts without intro paragraphs. Add tooltips only when labels clip.
8. **No backwards compatibility.** Read and write only the current format without migrations or legacy fallbacks.
9. **Bounded caches.** Store recomputable values in `vidcut_base::lru::Lru` (`ByBytes` or `Uncapped`) with a named limit.
10. **Follow the architecture plan.** Read the parts and rules in `docs/architecture-plan.md` before changing code. Do not add what a later step removes, such as JSON inside the app. Leave large moves to their own step.
