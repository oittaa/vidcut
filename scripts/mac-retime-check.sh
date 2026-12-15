#!/usr/bin/env bash
# Exports a clip at half speed with the frame rate conversion of macOS.
# It passes when the export ends and the conversion made frames between.
# Run it from the repo. Paste what it prints.

set -u
echo "building vidcut"
cargo build --release -p vidcut || exit 1
dir=$(mktemp -d)
export VIDCUT_PROJECT="$dir/retime.vidcut"

vidcut() {
    cargo run --release -q -p vidcut -- "$@"
}

echo "making a test clip"
clip=$(cargo run --release -q -p vidcut-media --example make_fixture -- h264 mp4 1280x720 30 15 no-audio 2>/dev/null) || exit 1
echo "making a project: 15 frames at half speed, with the macOS retime"
vidcut project create "$VIDCUT_PROJECT" --fps 30 --width 1280 --height 720 >/dev/null || exit 1
vidcut media add "$clip" >/dev/null || exit 1
vidcut edit append m1 --range 0f..15f >/dev/null || exit 1
vidcut clip set c1 --retime macos >/dev/null || exit 1
vidcut edit change-speed c1 --speed 0.5 >/dev/null || exit 1
echo "exporting"
if XDG_STATE_HOME="$dir/state" VIDCUT_LOG="debug,ffmpeg=info" vidcut export start "$dir/retime.mp4" >/dev/null 2>"$dir/stderr.txt"; then
    cat "$dir"/state/vidcut/logs/*.log >"$dir/debug.txt"
    made=$(grep -c "AI (macOS frame rate conversion): .* at " "$dir/debug.txt")
    grep -m 1 "vidcut_ai::interpolate::macos::imp: macOS: [0-9]*x[0-9]*, " "$dir/debug.txt"
    if [ "$made" -gt 0 ]; then
        echo "PASS: the export made $made frames with the macOS retime"
    else
        echo "FAIL: the export made no frames with the macOS retime"
    fi
else
    tail -5 "$dir/stderr.txt"
    echo "FAIL: the export stopped"
fi
