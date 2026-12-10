# AGENTS.md

## Judgment calls

1. **Resolve is the behavioral model.** Match DaVinci Resolve by default. Ask the owner before adding a deviation.
2. **Keep one float pipeline.** Fix a faulty stage instead of special-casing a failing input.
3. **Every GUI action uses a `Request`.** Keep CLI, IPC, MCP, and GUI on one vocabulary with full undo and redo.
4. **Preserve OTIO interchange.** Round-trip timelines with minimal loss.
5. **Unit tests check one behavior.** Write fixed expected outputs without re-implementing production logic. Avoid windows, real media, and timing.
6. **GPU first when correct.** Keep GPU decoding and encoding on where results match. Record hardware exceptions in `GpuDecoder::why_not`.
7. **Pass encoder settings as given.** Ask before converting a user preference, and report any conversion in the UI and export report.
8. **Short GUI controls.** Use Title Case labels and `gui/dialog.rs` layouts without intro paragraphs. Add tooltips only when labels clip.
9. **No backwards compatibility.** Read and write only the current format without migrations or legacy fallbacks.
10. **Bounded caches.** Store recomputable values in `vidcut_core::lru::Lru` (`ByBytes` or `Uncapped`) with a named limit.
