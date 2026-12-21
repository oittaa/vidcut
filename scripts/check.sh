#!/usr/bin/env bash
# Quality gates for vidcut.
#
#   scripts/check.sh          fast: lints + docs + fmt + clippy + unit tests (before every commit)
#   scripts/check.sh full     fast + examples + benches + dev-tools + doc tests (after bigger changes)
set -euo pipefail
cd "$(dirname "$0")/.."

mode="${1:-fast}"
shift || true

step() { printf '\n\033[1;34m==> %s\033[0m\n' "$*"; }

# Fails with WHAT when STRUCT in FILE has a field whose name matches NAMES
# and, if TYPE is given, whose type starts with TYPE.
no_field() { # WHAT FILE STRUCT NAMES [TYPE]
  local found
  found=$(awk -v s="$3" -v names="$4" -v ty="${5:-}" '
    $0 ~ ("^pub struct " s "(<.*>)? \\{") { t = 1; seen = 1; next }
    t && /^\}/ { t = 0 }
    t && match($0, "^ *(pub(\\([a-z]+\\))? )?(" names "): *") {
      field = substr($0, 1, RLENGTH)
      sub(/^ *(pub(\([a-z]+\))? )?/, "", field)
      sub(/: *$/, "", field)
      if (ty == "" || substr($0, RLENGTH + 1) ~ ("^" ty)) {
        printf "%s:%d: %s has a field %s\n", FILENAME, FNR, s, field
      }
    }
    END { if (!seen) printf "%s: no struct %s\n", FILENAME, s }
  ' "$2")
  if [[ -n "$found" ]]; then
    echo "$1:" >&2
    printf '%s\n' "$found" | sed 's/^/  /' >&2
    exit 1
  fi
}

# --quiet hides "Compiling …" until the command exits. Locally that keeps the
# pre-commit hook short. GitHub Actions sets CI=true; there the log is the
# only progress, so print Cargo's normal status lines.
cargo_quiet=(--quiet)
if [[ -n "${CI:-}" ]]; then
  cargo_quiet=()
fi

# Windows (Git Bash): FFmpeg is the folder FFMPEG_DIR names, and the tests
# load its DLLs from its bin folder.
case "$(uname -s)" in
  MINGW* | MSYS* | CYGWIN*)
    if [[ -z "${FFMPEG_DIR:-}" ]]; then
      echo "set FFMPEG_DIR to an FFmpeg build with include, lib and bin folders (README.md)" >&2
      exit 2
    fi
    PATH="$(cygpath -u "$FFMPEG_DIR")/bin:$PATH"
    ;;
esac

tmp_check=$(mktemp -d)
trap 'rm -rf "$tmp_check"' EXIT
comm -23 <(git ls-files -co --exclude-standard | sort -u) <(git ls-files -d | sort -u) > "$tmp_check/all_files"
grep -E '^crates/.*\.rs$' "$tmp_check/all_files" > "$tmp_check/rs_files" || true
grep -E '^crates/.*\.(rs|wgsl)$' "$tmp_check/all_files" > "$tmp_check/code_files" || true

step "no binary files"
# Media and test data live in $VIDCUT_TEST_DATA, never in git.
empty_tree=$(git hash-object -t tree /dev/null)
binary=$(git diff --cached --numstat "$empty_tree" | awk -F'\t' '$1 == "-" && $3 != "crates/vidcut-draw/src/auto_color.safetensors" { print $3 }')
if [[ -n "$binary" ]]; then
  echo "binary files can't go in git (test data belongs in \$VIDCUT_TEST_DATA):" >&2
  printf '%s\n' "$binary" | sed 's/^/  /' >&2
  exit 1
fi

step "no comments in crates/"
# Only schema doc comments in the protocol and model modules, one-line
# `// SAFETY:` comments, and on a public unsafe fn a `/// # Safety` heading
# with one doc line beneath it.
comments=$(
  LC_ALL=C xargs awk '
    {
      t = $0
      is_lead = (t ~ /^[ \t]*(\/\/([^!]|!([ \t]|$)|$)|\/\*)/)
      is_trail = (t ~ /[;,{}()][ \t]*\/\/([ \t]|$)/)
      if (!is_lead && !is_trail) next
      f = FILENAME; n = FNR
      if (t ~ /^[ \t]*\/\/ SAFETY: [^ \t]/) next
      if (f ~ /^crates\/vidcut-base\/src\/error[.]rs$|^crates\/vidcut-settings\/src\/(dynamics|layouts|looks|preferences|presets)[.]rs$|^crates\/vidcut-project\/src\/(analysis|automation|camera_raw|composition|duck|export|fades|grade|lookup\/index|nesting|pace|playback|render_cache|scopes|sound_sets|speech|tape|model(\/[a-z_]+)?)[.]rs$|^crates\/vidcut-plan\/src\/render(\/[a-z_]+)?[.]rs$|^crates\/vidcut-commands\/src\/(protocol|(area|types)\/[a-z_]+)[.]rs$/ && f !~ /test/ && t ~ /^[ \t]*\/\/\/( |$)/) next
      if (t ~ /^[ \t]*\/\/\/ # Safety$/) { sf = f; sn = n; next }
      if (f == sf && n == sn + 1 && t ~ /^[ \t]*\/\/\/ /) next
      printf "%s:%d:%s\n", f, n, t
    }' < "$tmp_check/code_files"
)
if [[ -n "$comments" ]]; then
  echo "comments in crates/ (only schema doc comments, // SAFETY:, and /// # Safety + 1 line are allowed):" >&2
  printf '%s\n' "$comments" | sed 's/^/  /' >&2
  exit 1
fi

step "no Resolve or manual page refs in crates/"
# Only file-format interop keys (otio, key_file) and published color-space /
# tone-mapping names (DaVinci Wide Gamut, DaVinci Intermediate, TransformToneMapping::DaVinci)
# are permitted in crates/.
resolve_refs=$(
  LC_ALL=C xargs awk '
    {
      f = FILENAME; n = FNR; line = $0
      if (f ~ /^crates\/vidcut-interop\/src\/(otio(\/.*)?|otio_json)\.rs$/ || f == "crates/vidcut-settings/src/key_file.rs") next
      low = tolower(line)
      if (line ~ /(^|[^A-Za-z0-9_])Resolve([^A-Za-z0-9_]|$)/) {
        printf "%s:%d: forbidden editor name: %s\n", f, n, line
        next
      }
      if (low ~ /davinci/) {
        s = low
        gsub(/davinci[_ ]?wide[_ ]?gamut/, "", s)
        gsub(/davinci[_ ]?intermediate/, "", s)
        if (f ~ /^crates\/(vidcut-(project|plan|edit)\/src\/(model\/effects|ops\/picture|place\/effects|place\/tests\/effects)|vidcut-draw\/src\/screen\/blur\/effects|vidcut-window\/src\/panels\/inspector\/effects)\.rs$/) {
          gsub(/davinci/, "", s)
        }
        if (s ~ /davinci/) {
          printf "%s:%d: forbidden editor name: %s\n", f, n, line
          next
        }
      }
      if (line ~ /(\(|[ \t])pp?\.[ \t]+[0-9][0-9]+/) {
        printf "%s:%d: manual page reference in code: %s\n", f, n, line
      }
    }' < "$tmp_check/code_files"
)
if [[ -n "$resolve_refs" ]]; then
  echo "other editor names or manual page refs in crates/:" >&2
  printf '%s\n' "$resolve_refs" | sed 's/^/  /' >&2
  exit 1
fi

step "no ffmpeg or ffprobe subprocesses"
subprocs=$(
  LC_ALL=C xargs awk '
    /Command::new[ \t]*\([ \t]*"(ffmpeg|ffprobe)(\.exe)?"/ || /\.arg[ \t]*\([ \t]*"(ffmpeg|ffprobe)(\.exe)?"\)/ {
      printf "%s:%d:%s\n", FILENAME, FNR, $0
    }' < "$tmp_check/rs_files"
)
if [[ -n "$subprocs" ]]; then
  echo "ffmpeg/ffprobe subprocesses are forbidden (link FFmpeg via vidcut-media):" >&2
  printf '%s\n' "$subprocs" | sed 's/^/  /' >&2
  exit 1
fi

step "MIT license and workspace lints"
manifest_err=$(
  LC_ALL=C awk '
    BEGIN {
      root_mit = 0; root_unsafe = 0
      while ((getline l < "Cargo.toml") > 0) {
        if (l ~ /^license[ \t]*=[ \t]*"MIT"/) root_mit = 1
        if (l ~ /^unsafe_op_in_unsafe_fn[ \t]*=[ \t]*"deny"/) root_unsafe = 1
      }
      close("Cargo.toml")
      if (!root_mit) print "Cargo.toml: missing workspace license = \"MIT\""
      if (!root_unsafe) print "Cargo.toml: missing unsafe_op_in_unsafe_fn = \"deny\""
    }
    FNR == 1 {
      if (prev != "") check(prev, mit, in_lints, ws_lints)
      prev = FILENAME; mit = 0; in_lints = 0; ws_lints = 0
    }
    /^license\.workspace[ \t]*=[ \t]*true/ || /^license[ \t]*=[ \t]*"MIT"/ { mit = 1 }
    /^\[lints\]/ { in_lints = 1; next }
    /^\[/ { in_lints = 0 }
    in_lints && /^workspace[ \t]*=[ \t]*true/ { ws_lints = 1 }
    END { if (prev != "") check(prev, mit, in_lints, ws_lints) }
    function check(f, m, il, wl) {
      if (!m) printf "%s: must declare license = \"MIT\" or license.workspace = true\n", f
      if (!wl) printf "%s: must inherit [lints] workspace = true\n", f
    }' crates/*/Cargo.toml
)
if [[ -n "$manifest_err" ]]; then
  echo "workspace manifest policy violation:" >&2
  printf '%s\n' "$manifest_err" | sed 's/^/  /' >&2
  exit 1
fi

step "no pre-8.0 FFmpeg code"
old_ffmpeg=$(
  LC_ALL=C xargs awk '
    /ffmpeg_[4567][^0-9]/ || /LIBAVCODEC_VERSION_MAJOR[ \t]*<[ \t]*6[012][^0-9]/ {
      printf "%s:%d:%s\n", FILENAME, FNR, $0
    }' < "$tmp_check/rs_files"
)
if [[ -n "$old_ffmpeg" ]]; then
  echo "FFmpeg < 8.0 compatibility code is forbidden:" >&2
  printf '%s\n' "$old_ffmpeg" | sed 's/^/  /' >&2
  exit 1
fi

step "crate dependency boundaries"
# Who may use whom, so that a small change compiles little. `vidcut` joins the
# window and the engine and may use all of them. The window's tests also use
# the engine.
dep_err=$(
  LC_ALL=C awk '
    BEGIN {
      may["vidcut-log"] = ""
      may["vidcut-base"] = ""
      may["vidcut-system"] = "base|log"
      may["vidcut-project"] = "base|log"
      may["vidcut-settings"] = "base|log|project"
      may["vidcut-plan"] = "base|log|project"
      may["vidcut-commands"] = "base|log|project|settings"
      may["vidcut-edit"] = "base|log|project|settings|commands"
      may["vidcut-interop"] = "base|log|system|project"
      may["vidcut-bridge"] = "base|log|project|settings|commands"
      may["vidcut-storage"] = "base|log|system|project|settings|commands"
      may["vidcut-media"] = "base|log|system|project"
      may["vidcut-plugins"] = "base|log|system|project"
      may["vidcut-ai"] = "base|log|system|project|media"
      may["vidcut-draw"] = "base|log|system|project|plan|media"
      may["vidcut-render"] = "base|log|system|project|plan|media|plugins|ai|draw"
      may["vidcut-play"] = "base|log|system|project|plan|media|render"
      may["vidcut-export"] = "base|log|system|project|plan|media|render"
      may["vidcut-analysis"] = "base|log|system|project|plan|media|ai|render"
      may["vidcut-window"] = "base|log|project|settings|commands|bridge"
      may["vidcut-engine"] = "base|log|system|project|settings|plan|commands|edit|bridge|storage|interop|media|plugins|ai|render|play|export|analysis"
      no["vidcut-media"] = no["vidcut-ai"] = no["vidcut-draw"] = no["vidcut-play"] = no["vidcut-engine"] = "eframe|egui|clap|toml"
      no["vidcut-export"] = no["vidcut-analysis"] = "eframe|egui|clap|toml|cpal"
      no["vidcut-plugins"] = "ffmpeg-next|wgpu|eframe|egui|cpal|toml|clap"
      no["vidcut-render"] = "eframe|egui|clap|toml|cpal|ffmpeg-next"
      no["vidcut-bridge"] = "eframe|egui|clap|ffmpeg-next|cpal|toml"
      no["vidcut-window"] = "clap|ffmpeg-next|cpal|toml"
      no["vidcut-settings"] = "ffmpeg-next|wgpu|eframe|egui|cpal"
      no["vidcut-interop"] = "ffmpeg-next|wgpu|eframe|egui|cpal|toml|clap"
      no["vidcut-storage"] = "ffmpeg-next|wgpu|eframe|egui|cpal|toml|clap"
    }
    FNR == 1 { split(FILENAME, path, "/"); part = path[2]; dev = 0 }
    /^\[/ { dev = ($0 ~ /dev-dependencies/) }
    dev || !/^[a-z]/ || part !~ /^vidcut-/ { next }
    {
      uses = $0
      sub(/[ \t.=].*/, "", uses)
      others = (part in no) ? no[part] : "ffmpeg-next|wgpu|eframe|egui|cpal|toml"
      if (uses ~ /^vidcut(-|$)/ ? uses !~ ("^vidcut-(" may[part] ")$") : uses ~ ("^(" others ")$"))
        printf "%s:%d: %s must not depend on %s\n", FILENAME, FNR, part, uses
    }' crates/*/Cargo.toml
)
if [[ -n "$dep_err" ]]; then
  echo "crate dependency boundary violation:" >&2
  printf '%s\n' "$dep_err" | sed 's/^/  /' >&2
  exit 1
fi

step "only vidcut-storage uses rusqlite"
sqlite_err=$(
  LC_ALL=C awk '
    FILENAME == "crates/vidcut-storage/Cargo.toml" { next }
    /^[ \t]*rusqlite[ \t.=]/ { printf "%s:%d: %s\n", FILENAME, FNR, $0 }
  ' crates/*/Cargo.toml
)
if [[ -n "$sqlite_err" ]]; then
  echo "rusqlite must only be used in vidcut-storage:" >&2
  printf '%s\n' "$sqlite_err" | sed 's/^/  /' >&2
  exit 1
fi

step "only vidcut-render uses vidcut-draw"
draw_err=$(
  LC_ALL=C awk '
    FILENAME == "crates/vidcut-render/Cargo.toml" { next }
    /^[ \t]*vidcut-draw[ \t.=]/ { printf "%s:%d: %s\n", FILENAME, FNR, $0 }
  ' crates/*/Cargo.toml
)
if [[ -n "$draw_err" ]]; then
  echo "vidcut-draw must only be used in vidcut-render:" >&2
  printf '%s\n' "$draw_err" | sed 's/^/  /' >&2
  exit 1
fi

step "each command reaches its area"
# The function Request::parsed in area.rs picks the area by the first word of
# a command name. Each word must lead to the file that has the command.
lost=$(
  LC_ALL=C awk '
    FILENAME ~ /src\/area[.]rs$/ {
      if (/fn parsed\(/) inside = 1
      if (/^    }$/) inside = arms = 0
      if (inside && /match word /) arms = 1
      if (!arms) next
      line = $0
      while (match(line, /"[a-z0-9_]+"/)) {
        words = words " " substr(line, RSTART + 1, RLENGTH - 2)
        line = substr(line, RSTART + RLENGTH)
      }
      if (match($0, /Self::[A-Z][a-z]+\(/)) {
        area = tolower(substr($0, RSTART + 6, RLENGTH - 7))
        count = split(words, list, " ")
        for (i = 1; i <= count; i++) leads[list[i]] = area
        words = ""
      }
      next
    }
    /^    #\[serde\(rename = "/ {
      split($0, part, "\"")
      split(part[2], word, ".")
      file = FILENAME
      sub(/.*\//, "", file)
      sub(/[.]rs$/, "", file)
      area = (word[1] in leads) ? leads[word[1]] : "project"
      if (area != file) printf "  %s is in %s.rs, but \"%s\" leads to %s\n", part[2], file, word[1], area
    }
  ' crates/vidcut-commands/src/area.rs crates/vidcut-commands/src/area/*.rs
)
if [[ -n "$lost" ]]; then
  echo "A command is not where its first word leads (crates/vidcut-commands/src/area.rs):" >&2
  printf '%s\n' "$lost" >&2
  exit 1
fi

step "printing only in the command line"
# Other parts write to the log of vidcut.
print_err=$(
  LC_ALL=C xargs awk '
    FNR == 1 { tests = 0 }
    /^#\[cfg\(test\)\]/ { tests = 1 }
    tests { next }
    FILENAME ~ /^crates\/(vidcut\/src|vidcut-log)\// || FILENAME ~ /\/(examples|tests|benches)\// { next }
    FILENAME ~ /(^|\/)(build|tests|[a-z0-9_]+_tests)\.rs$/ { next }
    /(^|[^A-Za-z0-9_])(e?print(ln)?|dbg)!/ {
      printf "%s:%d: write to the log instead: %s\n", FILENAME, FNR, $0
    }' < "$tmp_check/rs_files"
)
if [[ -n "$print_err" ]]; then
  echo "printing outside the command line:" >&2
  printf '%s\n' "$print_err" | sed 's/^/  /' >&2
  exit 1
fi

step "clip ids are numbers"
# The project file and the data model keep a clip id as a number.
clip_id_err=$(
  awk '
    /^CREATE TABLE clips \(/ { t = 1; seen = 1; next }
    t && /^\);/ { t = 0 }
    t && /^ *id / && !/^ *id INTEGER / { printf "%s:%d: the id column of clips is not INTEGER\n", FILENAME, FNR }
    END { if (!seen) printf "%s: no clips table\n", FILENAME }
  ' crates/vidcut-storage/src/store.rs
)
if [[ -n "$clip_id_err" ]]; then
  echo "clip ids that are not numbers:" >&2
  printf '%s\n' "$clip_id_err" | sed 's/^/  /' >&2
  exit 1
fi
no_field "clip ids that are not numbers" crates/vidcut-project/src/model/clip.rs Clip id '(std::string::)?String'

step "other ids are numbers"
# Media, timelines, compound clips, render jobs, color groups, sync groups,
# albums, stills, markers, transitions and subtitle cues keep their ids as
# numbers, and so does the list of what an edit changed.
text='(std::string::)?String'
no_field "render job ids that are not numbers" crates/vidcut-project/src/model/project.rs RenderJob id "$text"
no_field "color group ids that are not numbers" crates/vidcut-project/src/model/gallery.rs ColorGroup id "$text"
no_field "color group ids that are not numbers" crates/vidcut-project/src/model/clip.rs Clip color_group "Option<$text>"
no_field "sync group ids that are not numbers" crates/vidcut-project/src/model/media.rs SyncGroup id "$text"
no_field "album ids that are not numbers" crates/vidcut-project/src/model/gallery.rs Album id "$text"
no_field "still ids that are not numbers" crates/vidcut-project/src/model/gallery.rs Still 'id|album' "$text"
no_field "marker ids that are not numbers" crates/vidcut-project/src/model/track.rs Marker id "$text"
no_field "transition ids that are not numbers" crates/vidcut-project/src/model/transitions.rs Transition id "$text"
no_field "cue ids that are not numbers" crates/vidcut-project/src/model/subtitles.rs Cue id "$text"
no_field "media ids that are not numbers" crates/vidcut-project/src/model/media.rs Media id "$text"
no_field "media ids that are not numbers" crates/vidcut-project/src/model/media.rs Matte of "Option<$text>"
no_field "media ids that are not numbers" crates/vidcut-project/src/model/media.rs GroupClip media "$text"
no_field "media ids that are not numbers" crates/vidcut-project/src/model/clip.rs TakeSource media "(Option<)?$text"
no_field "media ids that are not numbers" crates/vidcut-project/src/model/project.rs OfflineRef media "$text"
no_field "media ids that are not numbers" crates/vidcut-project/src/model/project.rs Assigned media "$text"
no_field "media ids that are not numbers" crates/vidcut-project/src/model/track.rs TapeMarks order "Vec<$text>"
no_field "media ids that are not numbers" crates/vidcut-project/src/model/grade.rs MatteNode media "(Option<)?$text"
no_field "timeline ids that are not numbers" crates/vidcut-project/src/model/project.rs Timeline id "$text"
no_field "timeline ids that are not numbers" crates/vidcut-project/src/model/track.rs Compound id "$text"
no_field "timeline ids that are not numbers" crates/vidcut-project/src/model/track.rs OpenCompound compound "$text"
no_field "timeline ids that are not numbers" crates/vidcut-project/src/model/project.rs Project recent "Vec<$text>"
no_field "timeline ids that are not numbers" crates/vidcut-project/src/model/project.rs ProjectFile recent "Vec<$text>"
no_field "change lists that are not numbers" crates/vidcut-commands/src/protocol.rs Changes 'created|modified|deleted' "Vec<$text>"
timeline_id_err=$(
  awk '
    /^pub enum SheetId \{/ { e = 1; seen_sheet = 1; next }
    e && /^\}/ { e = 0 }
    e && /\((std::string::)?String\)/ { printf "%s:%d: SheetId holds a String\n", FILENAME, FNR }
    END { if (!seen_sheet) printf "%s: no enum SheetId\n", FILENAME }
  ' crates/vidcut-project/src/model/project.rs
  awk '
    /^CREATE TABLE (timelines|compounds) \(/ { t = $3; seen[t] = 1; next }
    t != "" && /^\);/ { t = "" }
    t != "" && /^ *id / && !/^ *id INTEGER / { printf "%s:%d: the id column of %s is not INTEGER\n", FILENAME, FNR, t }
    END {
      if (!("timelines" in seen)) printf "%s: no timelines table\n", FILENAME
      if (!("compounds" in seen)) printf "%s: no compounds table\n", FILENAME
    }
  ' crates/vidcut-storage/src/store.rs
)
if [[ -n "$timeline_id_err" ]]; then
  echo "timeline ids that are not numbers:" >&2
  printf '%s\n' "$timeline_id_err" | sed 's/^/  /' >&2
  exit 1
fi

step "a track keeps one id for life"
# Ducking, dynamics and the monitor point to a video or audio track by its
# number.
no_field "track ids that are not numbers" crates/vidcut-project/src/model/track.rs Track id "$text"
no_field "subtitle track ids that are not numbers" crates/vidcut-project/src/model/subtitles.rs SubtitleTrack id "$text"

step "the open timeline stays in its place"
# Tracks are not moved out of a timeline or a compound clip when it opens.
# A clip that plays a timeline reads it there, not from a copy.
no_field "tracks kept outside their timeline" crates/vidcut-project/src/model/project.rs Project 'tracks|nested'

step "timelines and compound clips share one sheet"
# Their tracks, marks, markers, frame rate and start timecode are in Sheet.
sheet_fields='tracks|marks|markers|fps|drop_frame|start_tc'
no_field "fields that belong in Sheet" crates/vidcut-project/src/model/project.rs Timeline "$sheet_fields"
no_field "fields that belong in Sheet" crates/vidcut-project/src/model/track.rs Compound "$sheet_fields"

step "code that reads tracks names its timeline"
# The project hands out tracks, marks, markers and subtitles only for a SheetId.
sheet_err=$(
  awk '
    FNR == 1 { t = 0; sig = "" }
    /^impl Project \{/ { t = 1; seen = 1; next }
    t && /^\}/ { t = 0 }
    t && sig == "" && /fn (tracks|tracks_mut|marks|marks_mut|markers|markers_mut|subtitles|subtitles_mut|contents)(<[^>]*>)?\(/ { sig = " "; at = FNR }
    sig != "" { sig = sig $0 }
    sig != "" && /(\{|;) *$/ {
      if (sig ~ /SheetId/) { named++ } else { printf "%s:%d: %s\n", FILENAME, at, sig }
      sig = ""
    }
    END {
      if (!seen) print "crates/vidcut-project/src/model: no impl Project"
      if (!named) print "crates/vidcut-project/src/model: no track accessor that takes a SheetId"
    }
  ' crates/vidcut-project/src/model/*.rs
)
if [[ -n "$sheet_err" ]]; then
  echo "tracks read from the open timeline without naming it:" >&2
  printf '%s\n' "$sheet_err" | sed 's/^/  /' >&2
  exit 1
fi

step "a clip plays one source"
# Media, a timeline, a title, a generator or an adjustment is one ClipSource.
no_field "fields that belong in ClipSource" crates/vidcut-project/src/model/clip.rs Clip 'media|compound|title|generator|adjustment|angle'

step "a clip's start is kept once"
# Only the track's list of placed clips keeps a clip's start.
no_field "clip starts kept twice" crates/vidcut-project/src/model/clip.rs Clip start

step "thread spawn and vidcut- naming"
thread_err=$(
  LC_ALL=C xargs awk '
    FNR == 1 { tests = 0; in_builder = 0 }
    /^#\[cfg\(test\)\]/ { tests = 1 }
    tests { next }
    FILENAME ~ /\/examples\// { next }
    FILENAME !~ /^crates\/vidcut-(media|ai|draw|play|export|analysis|plugins|render|commands)\// && FILENAME != "crates/vidcut-system/src/threads.rs" {
      if ($0 ~ /thread::(spawn|Builder::new)([^A-Za-z0-9_]|$)/) {
        printf "%s:%d: must spawn threads via threads::spawn or threads::scoped: %s\n", FILENAME, FNR, $0
      }
    }
    /thread::Builder::new\(\)/ { in_builder = 4 }
    in_builder > 0 {
      if (match($0, /\.name\("([^"]*)"/)) {
        nm = substr($0, RSTART + 7, RLENGTH - 8)
        if (nm !~ /^vidcut-/) {
          printf "%s:%d: thread name \"%s\" must start with \"vidcut-\"\n", FILENAME, FNR, nm
        }
        in_builder = 0
      } else {
        in_builder--
      }
    }' < "$tmp_check/rs_files"
)
if [[ -n "$thread_err" ]]; then
  echo "thread naming or spawn policy violation:" >&2
  printf '%s\n' "$thread_err" | sed 's/^/  /' >&2
  exit 1
fi

step "no unbounded static map caches"
static_cache_err=$(
  LC_ALL=C xargs awk '
    FNR == 1 { tests = 0; buf = ""; start = 0 }
    /^#\[cfg\(test\)\]/ { tests = 1 }
    tests { next }
    /^[ \t]*(pub(\([^)]*\))?[ \t]+)?static[ \t]+[A-Z0-9_]+[ \t]*:/ {
      buf = $0; start = FNR
      if ($0 ~ /=/) check_buf()
      next
    }
    buf != "" {
      buf = buf " " $0
      if ($0 ~ /=/ || FNR - start > 4) check_buf()
    }
    function check_buf() {
      if (buf ~ /(Mutex|RwLock)/ && buf ~ /(HashMap|BTreeMap)</) {
        printf "%s:%d: static mutable map forbidden (use vidcut_base::lru::Lru or ByBytes): %s\n", FILENAME, start, buf
      }
      buf = ""
    }' < "$tmp_check/rs_files"
)
if [[ -n "$static_cache_err" ]]; then
  echo "unbounded static map cache violation:" >&2
  printf '%s\n' "$static_cache_err" | sed 's/^/  /' >&2
  exit 1
fi

step "no backwards-compat serde aliases"
alias_err=$(
  LC_ALL=C xargs awk '
    FILENAME == "crates/vidcut-commands/src/types/gui.rs" { next }
    /#\[serde\(([^]]*[^A-Za-z0-9_])?alias[ \t]*=/ {
      printf "%s:%d: serde(alias) backwards-compat shim forbidden: %s\n", FILENAME, FNR, $0
    }' < "$tmp_check/rs_files"
)
if [[ -n "$alias_err" ]]; then
  echo "backwards-compatibility serde alias violation:" >&2
  printf '%s\n' "$alias_err" | sed 's/^/  /' >&2
  exit 1
fi

step "float intermediate formats in screen/"
# Intermediate GPU passes in screen/ must stay in 32-bit float (MIXING/MATTE).
# Non-f32 TextureFormats belong only in out.rs, the viewer TARGET constant, and
# 8-bit title upload. Decoded pictures have theirs in card/ of vidcut-media.
non_float_fmt=$(
  grep -E '^crates/vidcut-draw/src/screen/.*\.rs$' "$tmp_check/all_files" \
    | grep -v -E '^crates/vidcut-draw/src/screen/(tests/|out\.rs$)' \
    | LC_ALL=C xargs awk '
      {
        line = $0
        if (FILENAME == "crates/vidcut-draw/src/screen/mod.rs" && line ~ /^const TARGET: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;$/) next
        if (FILENAME == "crates/vidcut-draw/src/screen/mix.rs" && line ~ /^[ \t]*\(wgpu::TextureFormat::Rgba8Unorm, 4\)$/) next
        if (line ~ /(^|[^A-Za-z0-9_])(R8|Rg8|Rgba8|Bgra8|R16|Rg16|Rgba16|Rgb10a2|Rg11b10)[A-Za-z0-9_]*/) {
          printf "%s:%d:%s\n", FILENAME, FNR, line
        }
      }'
)
if [[ -n "$non_float_fmt" ]]; then
  echo "non-32-bit-float TextureFormat in screen/ intermediate pipeline (use MIXING or MATTE):" >&2
  printf '%s\n' "$non_float_fmt" | sed 's/^/  /' >&2
  exit 1
fi

step "unit tests <= 100 lines"
long_tests=$(
  LC_ALL=C xargs awk '
    FNR == 1 { wait_fn = 0; in_fn = 0; depth = 0; started = 0 }
    /^[ \t]*#\[test\]/ { wait_fn = 1; next }
    wait_fn && /^[ \t]*#\[/ { next }
    wait_fn && /^[ \t]*(async[ \t]+)?fn[ \t]+[A-Za-z0-9_]+/ {
      wait_fn = 0; in_fn = 1; fn_start = FNR; depth = 0; started = 0
      s = $0; sub(/^[ \t]*(async[ \t]+)?fn[ \t]+/, "", s); sub(/[^A-Za-z0-9_].*/, "", s); fn_name = s
    }
    in_fn {
      line = $0
      gsub(/\047([^\\\047]|\\.)*\047/, "", line)
      gsub(/"([^"\\]|\\.)*"/, "", line)
      o = gsub(/\{/, "{", line)
      c = gsub(/\}/, "}", line)
      if (o > 0) started = 1
      depth += o - c
      if (started && depth <= 0) {
        len = FNR - fn_start + 1
        if (len > 100) {
          printf "%s:%d: test %s is %d lines (100 at most)\n", FILENAME, fn_start, fn_name, len
        }
        in_fn = 0
      }
    }' < "$tmp_check/rs_files"
)
if [[ -n "$long_tests" ]]; then
  echo "unit test exceeds 100 lines:" >&2
  printf '%s\n' "$long_tests" | sed 's/^/  /' >&2
  exit 1
fi

step "short GUI text"
# A string in the GUI has 12 words at most. Strings are read across lines as
# bytes (in a UTF-8 locale gawk 5.0 misreads pool.rs); a char literal '"'
# is dropped first, and a file'\''s tests are skipped.
long=$(
  grep -E '^crates/vidcut-window/src/.*\.rs$' "$tmp_check/all_files" \
    | while IFS= read -r f; do
      LC_ALL=C awk '
        /^#\[cfg\(test\)\]/ { tests = 1 }
        tests { next }
        {
          line = $0
          gsub(/\047\\?"\047/, "", line)
          sub(/\\$/, "", line)
          text = text line "\n"
        }
        END {
          rest = text; n = 1
          while (match(rest, /"([^"\\]|\\.)*"/)) {
            before = substr(rest, 1, RSTART - 1); n += gsub(/\n/, "", before)
            s = substr(rest, RSTART + 1, RLENGTH - 2); rest = substr(rest, RSTART + RLENGTH)
            gsub(/\\n/, " ", s)
            k = 0; m = split(s, w, /[ \t\n]+/)
            for (i = 1; i <= m; i++) if (w[i] != "") k++
            flat = s; lines = gsub(/\n/, " ", flat); gsub(/  +/, " ", flat)
            if (k > 12) printf "%s:%d: %d words: %s\n", FILENAME, n, k, flat
            n += lines
          }
        }' "$f"
    done
)
if [[ -n "$long" ]]; then
  echo "GUI text over 12 words:" >&2
  printf '%s\n' "$long" | sed 's/^/  /' >&2
  exit 1
fi

step "window panels"
# Each panel of the window has its own folder and keeps its values private. In a
# file beside the folders, such as viewer.rs, pub(super) is open to all panels.
window=crates/vidcut-window/src
open_values=$(
  while IFS=: read -r f name; do
    case $f in */*) beside=0 ;; *) beside=1 ;; esac
    awk -v start="struct $name {" -v beside="$beside" '
      index($0, start) { inside = 1; found = 1; next }
      inside && /^}/ { inside = 0 }
      inside && (/^ *pub(\(crate\))? / || (beside && /^ *pub/)) { printf "%s:%d: %s\n", FILENAME, FNR, $0 }
      END { if (!found) printf "%s: %s is gone\n", FILENAME, start }' "$window/$f"
  done <<'PANELS'
panels/timeline/mod.rs:TimelineView
panels/viewer/mod.rs:ViewerUi
panels/pool/mod.rs:PoolUi
panels/library/mod.rs:LibraryUi
panels/inspector/controls.rs:Inspector
panels/text/mod.rs:TextUi
panels/keyframe_editor/model.rs:Editor
panels/sound/mod.rs:SoundUi
panels/export/mod.rs:ExportUi
pages/mod.rs:PagesUi
frame/dialogs/mod.rs:DialogsUi
PANELS
# pages/effects_page.rs:EffectsPage is temporarily pub(crate) during step 26 while color panels decouple
)
if [[ -n "$open_values" ]]; then
  echo "a panel's value is open to the others:" >&2
  printf '%s\n' "$open_values" | sed 's/^/  /' >&2
  exit 1
fi

step "no std::thread or vidcut-system in vidcut-window"
win_sys_err=$(
  grep -E '^crates/vidcut-window/(Cargo\.toml|src/.*\.rs)$' "$tmp_check/all_files" \
    | LC_ALL=C xargs awk '
      /std::thread|vidcut_system|vidcut-system/ {
        printf "%s:%d: %s\n", FILENAME, FNR, $0
      }'
)
if [[ -n "$win_sys_err" ]]; then
  echo "vidcut-window must not use std::thread or vidcut-system:" >&2
  printf '%s\n' "$win_sys_err" | sed 's/^/  /' >&2
  exit 1
fi

step "window four layers (step 26)"
win_root_err=$(
  find crates/vidcut-window/src -mindepth 1 -maxdepth 1 \
    ! -name lib.rs ! -name bridge.rs \
    ! -name frame ! -name pages ! -name panels ! -name controls \
    | sort
)
if [[ -n "$win_root_err" ]]; then
  echo "files outside frame/, pages/, panels/, controls/ in vidcut-window/src:" >&2
  printf '%s\n' "$win_root_err" | sed 's/^/  /' >&2
  exit 1
fi
cat > "$tmp_check/step26_allow" <<'STEP26_ALLOW'
controls/dialog.rs upward
controls/kept.rs upward
controls/row.rs upward
controls/tiles.rs upward
controls/video.rs upward
pages/audio_page.rs upward
pages/bar.rs upward
pages/color_page/nodes.rs upward
pages/color_page/palettes.rs upward
pages/edit_page.rs upward
pages/effects_page.rs upward
pages/layouts.rs upward
pages/mod.rs upward
pages/palette.rs upward
pages/screens.rs upward
panels/color/grade_keys.rs cross:keyframe_editor
panels/color/grade_keys.rs impl_workspace
panels/color/grade_keys.rs upward
panels/color/magic_mask.rs cross:export
panels/color/magic_mask.rs cross:timeline
panels/color/magic_mask.rs impl_workspace
panels/color/magic_mask.rs upward
panels/color/registers.rs impl_workspace
panels/color/registers.rs upward
panels/color/tracker_graph.rs cross:keyframe_editor
panels/color/tracker_graph.rs impl_workspace
panels/color/tracker_graph.rs upward
panels/color/tracker_paths.rs impl_workspace
panels/color/tracker_paths.rs upward
panels/color/versions.rs impl_workspace
panels/color/versions.rs upward
panels/color/window_overlay.rs impl_workspace
panels/color/window_overlay.rs upward
panels/color/window_tracker.rs impl_workspace
panels/color/window_tracker.rs upward
panels/color_groups/mod.rs impl_workspace
panels/color_groups/mod.rs upward
panels/export/export_page.rs impl_workspace
panels/export/export_page.rs upward
panels/export/mod.rs cross:inspector
panels/export/mod.rs cross:text
panels/export/mod.rs cross:timeline
panels/export/mod.rs impl_workspace
panels/export/mod.rs upward
panels/export/thumbnail_timeline.rs cross:color
panels/export/thumbnail_timeline.rs cross:color_groups
panels/export/thumbnail_timeline.rs impl_workspace
panels/export/thumbnail_timeline.rs upward
panels/gallery/mod.rs cross:export
panels/gallery/mod.rs cross:viewer
panels/gallery/mod.rs impl_workspace
panels/gallery/mod.rs upward
panels/inspector/actions.rs cross:keyframe_editor
panels/inspector/actions.rs cross:timeline
panels/inspector/actions.rs cross:viewer
panels/inspector/actions.rs impl_workspace
panels/inspector/actions.rs upward
panels/inspector/controls.rs cross:export
panels/inspector/controls.rs cross:viewer
panels/inspector/effects.rs cross:keyframe_editor
panels/inspector/effects.rs cross:timeline
panels/inspector/effects.rs cross:viewer
panels/inspector/effects.rs upward
panels/inspector/fields.rs cross:timeline
panels/inspector/isolation.rs cross:text
panels/inspector/isolation.rs impl_workspace
panels/inspector/isolation.rs upward
panels/inspector/leveler.rs impl_workspace
panels/inspector/leveler.rs upward
panels/inspector/looks.rs cross:export
panels/inspector/looks.rs cross:text
panels/inspector/looks.rs impl_workspace
panels/inspector/looks.rs upward
panels/inspector/node_panel.rs impl_workspace
panels/inspector/node_panel.rs upward
panels/inspector/nodes.rs cross:export
panels/inspector/nodes.rs cross:text
panels/inspector/nodes.rs upward
panels/inspector/noise.rs cross:sound
panels/inspector/noise.rs impl_workspace
panels/inspector/noise.rs upward
panels/inspector/path_settings.rs cross:sound
panels/inspector/path_settings.rs cross:timeline
panels/inspector/path_settings.rs impl_workspace
panels/inspector/path_settings.rs upward
panels/inspector/reverb.rs cross:sound
panels/inspector/reverb.rs impl_workspace
panels/inspector/reverb.rs upward
panels/inspector/sections.rs cross:keyframe_editor
panels/inspector/sections.rs cross:library
panels/inspector/sections.rs cross:pool
panels/inspector/sections.rs cross:sound
panels/inspector/sections.rs cross:text
panels/inspector/sections.rs cross:timeline
panels/inspector/sections.rs cross:viewer
panels/inspector/sections.rs impl_workspace
panels/inspector/sections.rs upward
panels/inspector/stabilize.rs impl_workspace
panels/inspector/stabilize.rs upward
panels/inspector/text_modifiers.rs cross:text
panels/inspector/text_plus_text.rs cross:viewer
panels/inspector/text_plus_text.rs impl_workspace
panels/inspector/text_plus_text.rs upward
panels/inspector/titles.rs cross:export
panels/inspector/titles.rs cross:text
panels/inspector/titles.rs impl_workspace
panels/inspector/titles.rs upward
panels/inspector/upscale.rs cross:text
panels/inspector/upscale.rs impl_workspace
panels/inspector/upscale.rs upward
panels/keyframe_editor/bar.rs cross:inspector
panels/keyframe_editor/bar.rs cross:viewer
panels/keyframe_editor/bar.rs impl_workspace
panels/keyframe_editor/bar.rs upward
panels/keyframe_editor/curves.rs cross:inspector
panels/keyframe_editor/curves.rs cross:viewer
panels/keyframe_editor/curves.rs upward
panels/keyframe_editor/model.rs cross:inspector
panels/keyframe_editor/model.rs cross:timeline
panels/keyframe_editor/model.rs upward
panels/keyframe_editor/panel.rs cross:inspector
panels/keyframe_editor/panel.rs cross:library
panels/keyframe_editor/panel.rs impl_workspace
panels/keyframe_editor/panel.rs upward
panels/keyframe_editor/rows.rs cross:inspector
panels/keyframe_editor/rows.rs impl_workspace
panels/keyframe_editor/rows.rs upward
panels/keyframe_editor/tray.rs impl_workspace
panels/keyframe_editor/tray.rs upward
panels/library/effect_browser.rs impl_workspace
panels/library/effect_browser.rs upward
panels/library/effects_search.rs cross:timeline
panels/library/effects_search.rs impl_workspace
panels/library/effects_search.rs upward
panels/library/generator_browser.rs impl_workspace
panels/library/generator_browser.rs upward
panels/library/look_tiles.rs cross:text
panels/library/luts.rs impl_workspace
panels/library/luts.rs upward
panels/library/mod.rs impl_workspace
panels/library/mod.rs upward
panels/library/title_browser.rs cross:export
panels/library/title_browser.rs cross:text
panels/library/title_browser.rs impl_workspace
panels/library/title_browser.rs upward
panels/library/transition_browser.rs impl_workspace
panels/library/transition_browser.rs upward
panels/node_editor/mod.rs cross:gallery
panels/node_editor/mod.rs cross:viewer
panels/node_editor/mod.rs upward
panels/pool/clip_filter.rs cross:timeline
panels/pool/clip_info.rs cross:export
panels/pool/clip_info.rs cross:inspector
panels/pool/clip_info.rs cross:text
panels/pool/clip_info.rs impl_workspace
panels/pool/clip_info.rs upward
panels/pool/compound.rs cross:export
panels/pool/compound.rs impl_workspace
panels/pool/compound.rs upward
panels/pool/import.rs cross:export
panels/pool/import.rs impl_workspace
panels/pool/import.rs upward
panels/pool/marks.rs cross:timeline
panels/pool/marks.rs impl_workspace
panels/pool/marks.rs upward
panels/pool/mod.rs cross:export
panels/pool/mod.rs cross:inspector
panels/pool/mod.rs cross:library
panels/pool/mod.rs cross:text
panels/pool/mod.rs cross:timeline
panels/pool/mod.rs impl_workspace
panels/pool/mod.rs upward
panels/pool/relink.rs cross:export
panels/pool/relink.rs impl_workspace
panels/pool/relink.rs upward
panels/pool/subclip.rs cross:viewer
panels/pool/subclip.rs impl_workspace
panels/pool/subclip.rs upward
panels/pool/sync_bin.rs cross:export
panels/pool/sync_bin.rs cross:library
panels/pool/sync_bin.rs cross:timeline
panels/pool/sync_bin.rs cross:viewer
panels/pool/sync_bin.rs impl_workspace
panels/pool/sync_bin.rs upward
panels/pool/sync_clips.rs cross:export
panels/pool/sync_clips.rs cross:viewer
panels/pool/sync_clips.rs impl_workspace
panels/pool/sync_clips.rs upward
panels/pool/timelines.rs cross:timeline
panels/pool/timelines.rs cross:viewer
panels/pool/timelines.rs impl_workspace
panels/pool/timelines.rs upward
panels/scopes/mod.rs impl_workspace
panels/scopes/mod.rs upward
panels/sound/bus_assign.rs impl_workspace
panels/sound/bus_assign.rs upward
panels/sound/bus_format.rs impl_workspace
panels/sound/bus_format.rs upward
panels/sound/bus_sends.rs impl_workspace
panels/sound/bus_sends.rs upward
panels/sound/compressor.rs impl_workspace
panels/sound/compressor.rs upward
panels/sound/ducking.rs cross:export
panels/sound/ducking.rs cross:text
panels/sound/ducking.rs impl_workspace
panels/sound/ducking.rs upward
panels/sound/equalizer.rs cross:inspector
panels/sound/equalizer.rs cross:timeline
panels/sound/equalizer.rs impl_workspace
panels/sound/equalizer.rs upward
panels/sound/inserts.rs impl_workspace
panels/sound/inserts.rs upward
panels/sound/loudness.rs impl_workspace
panels/sound/loudness.rs upward
panels/sound/mixer.rs cross:inspector
panels/sound/mixer.rs impl_workspace
panels/sound/mixer.rs upward
panels/sound/plugin_window.rs cross:export
panels/sound/plugin_window.rs impl_workspace
panels/sound/plugin_window.rs upward
panels/sound/recording.rs impl_workspace
panels/sound/recording.rs upward
panels/sound/track_dynamics.rs cross:export
panels/sound/track_dynamics.rs cross:timeline
panels/sound/track_dynamics.rs impl_workspace
panels/sound/track_dynamics.rs upward
panels/sound/track_equalizer.rs cross:timeline
panels/sound/track_equalizer.rs impl_workspace
panels/sound/track_equalizer.rs upward
panels/sound/track_leveler.rs cross:inspector
panels/sound/track_leveler.rs impl_workspace
panels/sound/track_leveler.rs upward
panels/sound/track_pan.rs impl_workspace
panels/sound/track_pan.rs upward
panels/sound/vca_assign.rs impl_workspace
panels/sound/vca_assign.rs upward
panels/text/fillers.rs upward
panels/text/mod.rs cross:export
panels/text/speech.rs cross:library
panels/text/speech.rs impl_workspace
panels/text/speech.rs upward
panels/text/subtitles.rs cross:export
panels/text/subtitles.rs cross:inspector
panels/text/subtitles.rs cross:viewer
panels/text/subtitles.rs impl_workspace
panels/text/subtitles.rs upward
panels/text/transcription.rs cross:export
panels/text/transcription.rs cross:pool
panels/text/transcription.rs cross:timeline
panels/text/transcription.rs impl_workspace
panels/text/transcription.rs upward
panels/text/voices.rs cross:export
panels/text/voices.rs impl_workspace
panels/text/voices.rs upward
panels/timeline/actions.rs impl_workspace
panels/timeline/actions.rs upward
panels/timeline/attributes.rs impl_workspace
panels/timeline/attributes.rs upward
panels/timeline/automation.rs cross:sound
panels/timeline/automation.rs impl_workspace
panels/timeline/automation.rs upward
panels/timeline/batch_fades.rs cross:export
panels/timeline/batch_fades.rs impl_workspace
panels/timeline/batch_fades.rs upward
panels/timeline/board/marks.rs cross:pool
panels/timeline/clipboard.rs impl_workspace
panels/timeline/clipboard.rs upward
panels/timeline/cues.rs cross:export
panels/timeline/cues.rs cross:text
panels/timeline/cues.rs impl_workspace
panels/timeline/cues.rs upward
panels/timeline/dialogs.rs cross:viewer
panels/timeline/dialogs.rs impl_workspace
panels/timeline/dialogs.rs upward
panels/timeline/drag.rs cross:pool
panels/timeline/drag.rs cross:viewer
panels/timeline/drag.rs impl_workspace
panels/timeline/drag.rs upward
panels/timeline/edit_index.rs cross:export
panels/timeline/edit_index.rs cross:pool
panels/timeline/edit_index.rs impl_workspace
panels/timeline/edit_index.rs upward
panels/timeline/edits.rs upward
panels/timeline/fades.rs cross:inspector
panels/timeline/fades.rs cross:library
panels/timeline/fades.rs impl_workspace
panels/timeline/fades.rs upward
panels/timeline/flags.rs impl_workspace
panels/timeline/flags.rs upward
panels/timeline/gesture.rs cross:library
panels/timeline/gesture.rs cross:pool
panels/timeline/headers.rs cross:library
panels/timeline/headers.rs cross:pool
panels/timeline/headers.rs cross:sound
panels/timeline/headers.rs impl_workspace
panels/timeline/headers.rs upward
panels/timeline/menus.rs cross:inspector
panels/timeline/menus.rs cross:keyframe_editor
panels/timeline/menus.rs cross:library
panels/timeline/menus.rs cross:pool
panels/timeline/menus.rs cross:viewer
panels/timeline/menus.rs impl_workspace
panels/timeline/menus.rs upward
panels/timeline/mod.rs cross:library
panels/timeline/mod.rs upward
panels/timeline/multicam.rs cross:pool
panels/timeline/multicam.rs cross:viewer
panels/timeline/multicam.rs impl_workspace
panels/timeline/multicam.rs upward
panels/timeline/normalize.rs cross:export
panels/timeline/normalize.rs impl_workspace
panels/timeline/normalize.rs upward
panels/timeline/paint.rs cross:library
panels/timeline/paint.rs upward
panels/timeline/pane.rs cross:pool
panels/timeline/pane.rs impl_workspace
panels/timeline/pane.rs upward
panels/timeline/retime.rs cross:export
panels/timeline/retime.rs cross:text
panels/timeline/retime.rs impl_workspace
panels/timeline/retime.rs upward
panels/timeline/retime_process.rs impl_workspace
panels/timeline/retime_process.rs upward
panels/timeline/scrollbar.rs impl_workspace
panels/timeline/scrollbar.rs upward
panels/timeline/stacked.rs impl_workspace
panels/timeline/stacked.rs upward
panels/timeline/takes.rs impl_workspace
panels/timeline/takes.rs upward
panels/timeline/tools.rs cross:export
panels/timeline/tools.rs cross:viewer
panels/timeline/tools.rs impl_workspace
panels/timeline/tools.rs upward
panels/timeline/trim_strips.rs impl_workspace
panels/timeline/trim_strips.rs upward
panels/timeline/vca_tracks.rs cross:sound
panels/timeline/vca_tracks.rs impl_workspace
panels/timeline/vca_tracks.rs upward
panels/timeline/view.rs impl_workspace
panels/timeline/view.rs upward
panels/viewer/audio_track.rs cross:timeline
panels/viewer/audio_track.rs impl_workspace
panels/viewer/audio_track.rs upward
panels/viewer/edit_viewers.rs cross:timeline
panels/viewer/edit_viewers.rs impl_workspace
panels/viewer/edit_viewers.rs upward
panels/viewer/effect_overlay.rs cross:timeline
panels/viewer/effect_overlay.rs impl_workspace
panels/viewer/effect_overlay.rs upward
panels/viewer/mod.rs cross:gallery
panels/viewer/mod.rs cross:pool
panels/viewer/mod.rs cross:timeline
panels/viewer/mod.rs impl_workspace
panels/viewer/mod.rs upward
panels/viewer/offline_ref.rs impl_workspace
panels/viewer/offline_ref.rs upward
panels/viewer/onscreen.rs cross:inspector
panels/viewer/onscreen.rs cross:timeline
panels/viewer/onscreen.rs impl_workspace
panels/viewer/onscreen.rs upward
panels/viewer/placing.rs cross:color
panels/viewer/placing.rs cross:timeline
panels/viewer/placing.rs impl_workspace
panels/viewer/placing.rs upward
panels/viewer/reframe.rs cross:inspector
panels/viewer/reframe.rs impl_workspace
panels/viewer/reframe.rs upward
panels/viewer/shuttle.rs impl_workspace
panels/viewer/shuttle.rs upward
panels/viewer/trim_views.rs cross:timeline
panels/viewer/trim_views.rs impl_workspace
panels/viewer/trim_views.rs upward
STEP26_ALLOW
win_layer_err=$(
  py=$(command -v python3 || command -v python); "$py" - "$tmp_check/step26_allow" <<'PY'
import re, sys
from pathlib import Path

def strip_cfg_test(s: str) -> str:
    out = []
    i, n = 0, len(s)
    pat = re.compile(r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]")
    while i < n:
        m = pat.search(s, i)
        if not m:
            out.append(s[i:])
            break
        out.append(s[i:m.start()])
        j = m.end()
        while j < n:
            while j < n and s[j].isspace():
                j += 1
            if j < n and s[j] == "#":
                j += 1
                while j < n and s[j].isspace():
                    j += 1
                if j < n and s[j] == "[":
                    b = 1
                    j += 1
                    while j < n and b > 0:
                        if s[j] == "[":
                            b += 1
                        elif s[j] == "]":
                            b -= 1
                        j += 1
                    continue
            break
        depth = 0
        opened = False
        while j < n:
            c = s[j]
            if c == '"':
                j += 1
                while j < n and s[j] != '"':
                    if s[j] == "\\":
                        j += 1
                    j += 1
                j += 1
                continue
            if c == "{":
                depth += 1
                opened = True
            elif c == "}":
                if opened:
                    depth -= 1
                    if depth == 0:
                        j += 1
                        break
                else:
                    break
            elif not opened and c in ";,":
                j += 1
                break
            j += 1
        i = j
    return "".join(out)

allow = {l.strip() for l in Path(sys.argv[1]).read_text().splitlines() if l.strip()}
root = Path("crates/vidcut-window/src")
found = set()
for f in sorted(root.rglob("*.rs")):
    rel = f.relative_to(root).as_posix()
    text = strip_cfg_test(f.read_text(encoding="utf-8"))
    parts = rel.split("/")
    layer = parts[0]
    if layer == "controls":
        if re.search(r"crate::(panels|pages|frame)::", text):
            found.add(f"{rel} upward")
    elif layer == "panels":
        panel = parts[1]
        if re.search(r"crate::(pages|frame)::", text):
            found.add(f"{rel} upward")
        for mm in re.finditer(r"crate::panels::([a-z0-9_]+)", text):
            if mm.group(1) != panel:
                found.add(f"{rel} cross:{mm.group(1)}")
        if re.search(r"\bimpl\s+(?:[A-Za-z0-9_]+::)*Workspace\b", text):
            found.add(f"{rel} impl_workspace")
    elif layer == "pages":
        if re.search(r"crate::frame::", text):
            found.add(f"{rel} upward")
extra = sorted(found - allow)
stale = sorted(allow - found)
for e in extra:
    print(f"new violation: {e}")
for s in stale:
    print(f"stale allowlist entry (remove it): {s}")
PY
)
if [[ -n "$win_layer_err" ]]; then
  echo "vidcut-window layer boundary violation (step 26):" >&2
  printf '%s\n' "$win_layer_err" | sed 's/^/  /' >&2
  exit 1
fi

step "Request::method uses no serde_json"
method_json=$(
  LC_ALL=C awk '
    /^impl Request \{/ { in_impl = 1; next }
    in_impl && /^\}/ { in_impl = 0 }
    in_impl && /^    pub fn method\(/ { in_fn = 1; seen = 1 }
    in_fn && /serde_json/ { printf "%s:%d:%s\n", FILENAME, FNR, $0 }
    in_fn && /^    \}/ { in_fn = 0 }
    END { if (!seen) printf "%s: missing Request::method\n", FILENAME }
  ' crates/vidcut-commands/src/protocol.rs
)
if [[ -n "$method_json" ]]; then
  echo "Request::method must not use serde_json:" >&2
  printf '%s\n' "$method_json" | sed 's/^/  /' >&2
  exit 1
fi

step "command method names match serde renames"
method_names_err=$(
  LC_ALL=C awk '
    FNR == 1 { pending = ""; in_method = 0; arm = "" }
    /^    #\[serde\(rename = "/ {
      split($0, p, "\"")
      pending = p[2]
      next
    }
    pending != "" && /^    [A-Z][A-Za-z0-9_]*/ {
      v = $0
      sub(/^    /, "", v)
      sub(/[^A-Za-z0-9_].*/, "", v)
      renames[FILENAME ":" v] = pending
      pending = ""
      next
    }
    pending != "" && !/^    #/ { pending = "" }
    /^    fn method\(&self\) -> &\047static str \{/ { in_method = 1; seen++; next }
    in_method && /^    \}/ { in_method = 0; arm = ""; next }
    in_method {
      arm = arm " " $0
      if (arm ~ /=>[ \t]*"[^"]+"/ && match(arm, /Self::[A-Za-z0-9_]+/)) {
        v = substr(arm, RSTART + 6, RLENGTH - 6)
        m = arm
        sub(/.*=>[ \t]*"/, "", m)
        sub(/".*/, "", m)
        methods[FILENAME ":" v] = m
        arm = ""
      }
    }
    END {
      count = 0
      for (k in renames) {
        count++
        if (!(k in methods)) printf "%s: missing method() arm for %s\n", k, renames[k]
        else if (methods[k] != renames[k]) printf "%s: rename=%s method=%s\n", k, renames[k], methods[k]
      }
      for (k in methods) {
        if (!(k in renames)) printf "%s: extra method() arm %s\n", k, methods[k]
      }
      if (count == 0 || seen == 0) printf "no area method() implementations checked\n"
    }
  ' crates/vidcut-commands/src/area/*.rs
)
if [[ -n "$method_names_err" ]]; then
  echo "Area::method() mismatch with #[serde(rename)]:" >&2
  printf '%s\n' "$method_names_err" | sed 's/^/  /' >&2
  exit 1
fi

step "IPC server reads commands without serde_json::Value"
ipc_value=$(
  LC_ALL=C awk '
    FILENAME ~ /server[.]rs$/ {
      if (/^fn answer[<(]/) { in_answer = 1; seen_answer = 1 }
      if (in_answer && /^\}/) { in_answer = 0 }
      if (/(^|[^A-Za-z0-9_])(from_json|serde_json::from_[a-z_]+|from_str|from_slice|from_reader)[ \t]*\(|(^|[^A-Za-z0-9_])json!/) {
        printf "%s:%d:%s\n", FILENAME, FNR, $0
        next
      }
      if (in_answer && /(^|[^A-Za-z0-9_])Value([^A-Za-z0-9_]|$)/ && !/Option<(serde_json::)?Value>/) {
        printf "%s:%d:%s\n", FILENAME, FNR, $0
      }
      next
    }
    /^    pub fn (from_ipc_line|from_rpc|from_str_parts)\(/ || /^    fn (from_raw_parts|from_parsed_params|from_str)\(/ || /^fn (batch|batched)\(/ {
      in_reader = $0
      if ($0 ~ /from_ipc_line/) seen_ipc = 1
      if ($0 ~ /from_rpc/) seen_rpc = 1
    }
    in_reader != "" && (/^    \}$/ || /^\}$/) { in_reader = "" }
    in_reader != "" && /(^|[^A-Za-z0-9_])(Value|from_json|from_value)([^A-Za-z0-9_]|$)/ {
      printf "%s:%d:%s\n", FILENAME, FNR, $0
    }
    END {
      if (!seen_answer) printf "crates/vidcut-engine/src/ipc/server.rs: missing fn answer\n"
      if (!seen_ipc) printf "crates/vidcut-commands/src/protocol.rs: missing from_ipc_line\n"
      if (!seen_rpc) printf "crates/vidcut-commands/src/protocol.rs: missing from_rpc\n"
    }
  ' crates/vidcut-engine/src/ipc/server.rs crates/vidcut-commands/src/protocol.rs
)
if [[ -n "$ipc_value" ]]; then
  echo "IPC server must not read commands into serde_json::Value:" >&2
  printf '%s\n' "$ipc_value" | sed 's/^/  /' >&2
  exit 1
fi

step "bridge sends commands without serde_json::Value"
bridge_json=$(
  LC_ALL=C awk '
    FNR == 1 { sig = ""; at = 0 }
    /^pub trait Engine([:< ]|$)/ { in_engine = 1 }
    in_engine && /^\}/ { in_engine = 0 }
    /^[ \t]*fn (request|send)[a-z_]*\(/ { sig = " "; at = FNR }
    sig != "" { sig = sig $0 }
    sig != "" && /\)[^{;]*[;{][ \t]*$/ {
      if (sig ~ /(^|[^A-Za-z0-9_])Value([^A-Za-z0-9_]|$)/ || sig ~ /fn request[a-z_]*\(/) {
        printf "%s:%d:%s\n", FILENAME, at, sig
      }
      sig = ""
    }
    in_engine && /^[ \t]*fn send\(/ { seen_send = 1 }
    END {
      if (!seen_send) printf "crates/vidcut-bridge/src/lib.rs: missing Engine::send\n"
    }
  ' crates/vidcut-bridge/src/*.rs crates/vidcut-engine/src/live/handle.rs
)
if [[ -n "$bridge_json" ]]; then
  echo "bridge request/send must not take serde_json::Value:" >&2
  printf '%s\n' "$bridge_json" | sed 's/^/  /' >&2
  exit 1
fi

step "Response.result is typed"
no_field "Response.result must be typed Answer, not Value" crates/vidcut-commands/src/protocol.rs Response result '(serde_json::)?Value'
answer_json=$(
  awk '/^[ \t]*(Json|Value)\(/ { printf "%s:%d: %s\n", FILENAME, FNR, $0 }' crates/vidcut-commands/src/answer.rs
)
if [[ -n "$answer_json" ]]; then
  echo "Answer must not hold untyped JSON:" >&2
  printf '%s\n' "$answer_json" | sed 's/^/  /' >&2
  exit 1
fi

step "no serde_json in vidcut-bridge"
bridge_serde_json=$(
  grep -E '^crates/vidcut-bridge/(Cargo\.toml|src/.*\.rs)$' "$tmp_check/all_files" \
    | LC_ALL=C xargs awk '/serde_json/ { printf "%s:%d: %s\n", FILENAME, FNR, $0 }'
)
if [[ -n "$bridge_serde_json" ]]; then
  echo "vidcut-bridge must not use serde_json:" >&2
  printf '%s\n' "$bridge_serde_json" | sed 's/^/  /' >&2
  exit 1
fi

step "undo steps use no serde_json"
undo_serde_json=$(
  grep -E '^(crates/vidcut-commands/src/(history\.rs|history/.*\.rs|steps\.rs)|crates/vidcut-storage/src/history\.rs)$' "$tmp_check/rs_files" \
    | LC_ALL=C xargs awk '/serde_json|json!/ { printf "%s:%d: %s\n", FILENAME, FNR, $0 }'
)
if [[ -n "$undo_serde_json" ]]; then
  echo "undo steps must not use serde_json or json!:" >&2
  printf '%s\n' "$undo_serde_json" | sed 's/^/  /' >&2
  exit 1
fi

step "no serde_json in vidcut-storage"
storage_serde_json=$(
  grep -E '^crates/vidcut-storage/(Cargo\.toml|src/.*\.rs)$' "$tmp_check/all_files" \
    | LC_ALL=C xargs awk '/serde_json|json!/ { printf "%s:%d: %s\n", FILENAME, FNR, $0 }'
)
if [[ -n "$storage_serde_json" ]]; then
  echo "vidcut-storage must not use serde_json or json!:" >&2
  printf '%s\n' "$storage_serde_json" | sed 's/^/  /' >&2
  exit 1
fi

step "no data TEXT columns in storage tables"
storage_data_text=$(
  grep -E '^crates/vidcut-storage/src/.*\.rs$' "$tmp_check/rs_files" \
    | LC_ALL=C xargs awk 'tolower($0) ~ /data[ \t]+text/ { printf "%s:%d: %s\n", FILENAME, FNR, $0 }'
)
if [[ -n "$storage_data_text" ]]; then
  echo "storage tables must not use data TEXT columns:" >&2
  printf '%s\n' "$storage_data_text" | sed 's/^/  /' >&2
  exit 1
fi

step "window commands name existing tracks by id"
track_names=$(
  grep -E '^crates/vidcut-window/src/.*\.rs$' "$tmp_check/rs_files" \
    | LC_ALL=C xargs awk '
      /(^|[^A-Za-z0-9_])(TrackRef|SubtitleTrackRef|AnyTrackRef|TrackOrBusRef|TrackOrVcaRef|StripRef|TimelineRef|SlotRef)::Name([^A-Za-z0-9_]|$)/ {
        printf "%s:%d:%s\n", FILENAME, FNR, $0
      }'
)
if [[ -n "$track_names" ]]; then
  echo "window commands must name existing tracks and timelines by id, not text:" >&2
  printf '%s\n' "$track_names" | sed 's/^/  /' >&2
  exit 1
fi

step "drawing uses no std::fs"
draw_fs=$(
  grep -E '^crates/vidcut-draw/src/.*\.rs$' "$tmp_check/rs_files" \
    | grep -v -E '^crates/vidcut-draw/src/(.*/)?tests(/|\.rs$)|_tests\.rs$' \
    | LC_ALL=C xargs awk '
      FNR == 1 { pending = 0; in_test = 0; depth = 0; started = 0; in_std_use = 0; line = "" }
      function clean(s) {
        gsub(/\047([^\\\047]|\\.)*\047/, "", s)
        gsub(/"([^"\\]|\\.)*"/, "", s)
        return s
      }
      /^[ \t]*#\[cfg\(test\)\]/ {
        line = $0
        sub(/^[ \t]*#\[cfg\(test\)\][ \t]*/, "", line)
        if (line == "") { pending = 1; next }
        pending = 1
      }
      pending {
        line = (line != "") ? line : $0
        if (line ~ /^[ \t]*#\[/) { line = ""; next }
        s = clean(line); line = ""
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) {
          started = 1; in_test = 1; pending = 0; depth = o - c
          if (depth <= 0) { in_test = 0; started = 0 }
        } else if (s ~ /;[ \t]*$/) {
          pending = 0
        }
        next
      }
      in_test {
        s = clean($0)
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) started = 1
        depth += o - c
        if (started && depth <= 0) { in_test = 0; started = 0 }
        next
      }
      {
        s = clean($0)
        if (s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?use[ \t]+std::/) in_std_use = 1
        if (s ~ /(^|[^A-Za-z0-9_])std::fs([^A-Za-z0-9_]|$)/ || (in_std_use && s ~ /(^|[^A-Za-z0-9_])fs([^A-Za-z0-9_]|$)/)) {
          printf "%s:%d:%s\n", FILENAME, FNR, $0
        }
        if (in_std_use && s ~ /;/) in_std_use = 0
      }'
)
if [[ -n "$draw_fs" ]]; then
  echo "drawing must not use std::fs:" >&2
  printf '%s\n' "$draw_fs" | sed 's/^/  /' >&2
  exit 1
fi
draw_reads=$(
  grep -E '^crates/vidcut-draw/src/.*\.rs$' "$tmp_check/rs_files" \
    | grep -v -E '^crates/vidcut-draw/src/(.*/)?tests(/|\.rs$)|_tests\.rs$' \
    | LC_ALL=C xargs awk '
      FNR == 1 { pending = 0; in_test = 0; depth = 0; started = 0; line = "" }
      function clean(s) {
        gsub(/\047([^\\\047]|\\.)*\047/, "", s)
        gsub(/"([^"\\]|\\.)*"/, "", s)
        return s
      }
      /^[ \t]*#\[cfg\(test\)\]/ {
        line = $0
        sub(/^[ \t]*#\[cfg\(test\)\][ \t]*/, "", line)
        if (line == "") { pending = 1; next }
        pending = 1
      }
      pending {
        line = (line != "") ? line : $0
        if (line ~ /^[ \t]*#\[/) { line = ""; next }
        s = clean(line); line = ""
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) {
          started = 1; in_test = 1; pending = 0; depth = o - c
          if (depth <= 0) { in_test = 0; started = 0 }
        } else if (s ~ /;[ \t]*$/) {
          pending = 0
        }
        next
      }
      in_test {
        s = clean($0)
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) started = 1
        depth += o - c
        if (started && depth <= 0) { in_test = 0; started = 0 }
        next
      }
      {
        s = clean($0)
        if (s ~ /vidcut_media::files::(read_lut|read_font|read_fonts)([^A-Za-z0-9_]|$)/) {
          printf "%s:%d:%s\n", FILENAME, FNR, $0
        }
      }'
)
if [[ -n "$draw_reads" ]]; then
  echo "drawing must get LUT and font contents from callers, not read them:" >&2
  printf '%s\n' "$draw_reads" | sed 's/^/  /' >&2
  exit 1
fi

step "vidcut-project uses no files, threads or clock"
project_io=$(
  grep -E '^crates/vidcut-project/src/.*\.rs$' "$tmp_check/rs_files" \
    | grep -v -E '^crates/vidcut-project/src/(.*/)?tests(/|\.rs$)|_tests\.rs$' \
    | LC_ALL=C xargs awk '
      FNR == 1 { pending = 0; in_test = 0; depth = 0; started = 0; in_std_use = 0; line = "" }
      function clean(s) {
        gsub(/\047([^\\\047]|\\.)*\047/, "", s)
        gsub(/"([^"\\]|\\.)*"/, "", s)
        return s
      }
      /^[ \t]*#\[cfg\(test\)\]/ {
        line = $0
        sub(/^[ \t]*#\[cfg\(test\)\][ \t]*/, "", line)
        if (line == "") { pending = 1; next }
        pending = 1
      }
      pending {
        line = (line != "") ? line : $0
        if (line ~ /^[ \t]*#\[/) { line = ""; next }
        s = clean(line); line = ""
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) {
          started = 1; in_test = 1; pending = 0; depth = o - c
          if (depth <= 0) { in_test = 0; started = 0 }
        } else if (s ~ /;[ \t]*$/) {
          pending = 0
        }
        next
      }
      in_test {
        s = clean($0)
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) started = 1
        depth += o - c
        if (started && depth <= 0) { in_test = 0; started = 0 }
        next
      }
      {
        s = clean($0)
        if (s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?use[ \t]+std::/) in_std_use = 1
        if (s ~ /(^|[^A-Za-z0-9_])(std::fs|std::thread|SystemTime|Instant|vidcut_system)([^A-Za-z0-9_]|$)/ ||
            (in_std_use && s ~ /(^|[^A-Za-z0-9_])(fs|thread)([^A-Za-z0-9_]|$)/) ||
            s ~ /\.(is_file|is_dir|exists|metadata|read_dir|canonicalize)\(/) {
          printf "%s:%d:%s\n", FILENAME, FNR, $0
        }
        if (in_std_use && s ~ /;/) in_std_use = 0
      }'
)
if [[ -n "$project_io" ]]; then
  echo "vidcut-project must not use files, threads, clock, or vidcut_system:" >&2
  printf '%s\n' "$project_io" | sed 's/^/  /' >&2
  exit 1
fi

step "vidcut-edit uses no files, threads or clock"
edit_io=$(
  grep -E '^crates/vidcut-edit/src/.*\.rs$' "$tmp_check/rs_files" \
    | grep -v -E '^crates/vidcut-edit/src/(.*/)?tests(/|\.rs$)|_tests\.rs$' \
    | LC_ALL=C xargs awk '
      FNR == 1 { pending = 0; in_test = 0; depth = 0; started = 0; in_std_use = 0; line = "" }
      function clean(s) {
        gsub(/\047([^\\\047]|\\.)*\047/, "", s)
        gsub(/"([^"\\]|\\.)*"/, "", s)
        return s
      }
      /^[ \t]*#\[cfg\(test\)\]/ {
        line = $0
        sub(/^[ \t]*#\[cfg\(test\)\][ \t]*/, "", line)
        pending = 1
        if (line == "") next
      }
      pending {
        line = (line != "") ? line : $0
        if (line ~ /^[ \t]*#\[/) { line = ""; next }
        s = clean(line); line = ""
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) {
          started = 1; in_test = 1; pending = 0; depth = o - c
          if (depth <= 0) { in_test = 0; started = 0 }
        } else if (s ~ /;[ \t]*$/) {
          pending = 0
        }
        next
      }
      in_test {
        s = clean($0)
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) started = 1
        depth += o - c
        if (started && depth <= 0) { in_test = 0; started = 0 }
        next
      }
      {
        s = clean($0)
        t = s
        gsub(/(^|[^A-Za-z0-9_])calc\.(is_file|is_dir|exists)\(/, "", t)
        if (s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?use[ \t]+std::/) in_std_use = 1
        if (s ~ /(^|[^A-Za-z0-9_])(std::fs|std::thread|SystemTime|Instant::now|vidcut_system)([^A-Za-z0-9_]|$)/ ||
            (in_std_use && s ~ /(^|[^A-Za-z0-9_])(fs|thread)([^A-Za-z0-9_]|$)/) ||
            t ~ /\.(is_file|is_dir|exists|metadata|read_dir|canonicalize)\(/) {
          printf "%s:%d:%s\n", FILENAME, FNR, $0
        }
        if (in_std_use && s ~ /;/) in_std_use = 0
      }'
)
if [[ -n "$edit_io" ]]; then
  echo "vidcut-edit must not use files, threads, clock, or vidcut_system:" >&2
  printf '%s\n' "$edit_io" | sed 's/^/  /' >&2
  exit 1
fi

step "only storage and startup call dirs::config or dirs::state"
config_state_calls=$(
  grep -E '^crates/.*\.rs$' "$tmp_check/rs_files" \
    | grep -v -E '^crates/vidcut-storage/|^crates/vidcut-system/src/dirs\.rs$|^crates/vidcut/src/main\.rs$' \
    | LC_ALL=C xargs awk '
      FNR == 1 { in_sys_use = 0; dirs_brace = 0; n_alias = 0; delete aliases }
      function clean(s) {
        gsub(/\047([^\\\047]|\\([nrt0\047"\\]|x[0-9A-Fa-f][0-9A-Fa-f]|u\{[0-9A-Fa-f_]+\}))\047/, "", s)
        gsub(/"([^"\\]|\\.)*"/, "", s)
        return s
      }
      function check_line(s, raw, fn, ln,   i, k, rest, o, c, tmp) {
        if (s ~ /(^|[^A-Za-z0-9_])dirs::(config|state|\*)([^A-Za-z0-9_]|$)/) {
          printf "%s:%d:%s\n", fn, ln, raw
          return 1
        }
        for (i = 1; i <= n_alias; i++) {
          if (s ~ ("(^|[^A-Za-z0-9_])" aliases[i] "::(config|state|\\*)([^A-Za-z0-9_]|$)")) {
            printf "%s:%d:%s\n", fn, ln, raw
            return 1
          }
        }
        if (s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?use[ \t]+/ && s ~ /(^|[^A-Za-z0-9_])(vidcut_system|dirs)([^A-Za-z0-9_]|$)/) {
          in_sys_use = 1
        }
        if (in_sys_use) {
          if (s ~ /(^|[^A-Za-z0-9_])dirs[ \t]+as[ \t]+[A-Za-z_][A-Za-z0-9_]*/) {
            tmp = s
            while (match(tmp, /(^|[^A-Za-z0-9_])dirs[ \t]+as[ \t]+[A-Za-z_][A-Za-z0-9_]*/)) {
              rest = substr(tmp, RSTART, RLENGTH)
              sub(/^.*as[ \t]+/, "", rest)
              aliases[++n_alias] = rest
              tmp = substr(tmp, RSTART + RLENGTH)
            }
          }
          if (s ~ /(^|[^A-Za-z0-9_])dirs::\{/) {
            tmp = s
            sub(/^.*dirs::/, "", tmp)
            if (tmp ~ /(^|[^A-Za-z0-9_])(config|state|\*)([^A-Za-z0-9_]|$)/) {
              printf "%s:%d:%s\n", fn, ln, raw
              if (s ~ /;/) { in_sys_use = 0; dirs_brace = 0 }
              return 1
            }
            o = gsub(/\{/, "{", tmp)
            c = gsub(/\}/, "}", tmp)
            dirs_brace = o - c
            if (dirs_brace < 0) dirs_brace = 0
          } else if (dirs_brace > 0) {
            if (s ~ /(^|[^A-Za-z0-9_])(config|state|\*)([^A-Za-z0-9_]|$)/) {
              printf "%s:%d:%s\n", fn, ln, raw
              if (s ~ /;/) { in_sys_use = 0; dirs_brace = 0 }
              return 1
            }
            tmp = s
            o = gsub(/\{/, "{", tmp)
            c = gsub(/\}/, "}", tmp)
            dirs_brace += o - c
            if (dirs_brace < 0) dirs_brace = 0
          }
          if (s ~ /;/) {
            in_sys_use = 0
            dirs_brace = 0
          }
        }
        return 0
      }
      {
        check_line(clean($0), $0, FILENAME, FNR)
      }'
)
if [[ -n "$config_state_calls" ]]; then
  echo "only vidcut-storage, vidcut-system/src/dirs.rs, and vidcut/src/main.rs may use dirs::config or dirs::state:" >&2
  printf '%s\n' "$config_state_calls" | sed 's/^/  /' >&2
  exit 1
fi

step "only storage calls dirs::cache, dirs::models, or uses disk_cache"
cache_models_calls=$(
  grep -E '^crates/.*\.rs$' "$tmp_check/rs_files" \
    | grep -v -E '^crates/vidcut-storage/|^crates/vidcut-system/src/dirs\.rs$' \
    | LC_ALL=C xargs awk '
      FNR == 1 { in_sys_use = 0; dirs_brace = 0; n_alias = 0; delete aliases }
      function clean(s) {
        gsub(/\047([^\\\047]|\\([nrt0\047"\\]|x[0-9A-Fa-f][0-9A-Fa-f]|u\{[0-9A-Fa-f_]+\}))\047/, "", s)
        gsub(/"([^"\\]|\\.)*"/, "", s)
        return s
      }
      function check_line(s, raw, fn, ln,   i, rest, o, c, tmp) {
        if (s ~ /(^|[^A-Za-z0-9_])dirs::(cache|models|\*)([^A-Za-z0-9_]|$)/) {
          printf "%s:%d:%s\n", fn, ln, raw
          return 1
        }
        if (s ~ /(^|[^A-Za-z0-9_.])disk_cache::/) {
          printf "%s:%d:%s\n", fn, ln, raw
          return 1
        }
        for (i = 1; i <= n_alias; i++) {
          if (s ~ ("(^|[^A-Za-z0-9_])" aliases[i] "::(cache|models|\\*)([^A-Za-z0-9_]|$)")) {
            printf "%s:%d:%s\n", fn, ln, raw
            return 1
          }
        }
        if (s ~ /^[ \t]*(#\[[^]]*\][ \t]*)*(pub(\([^)]*\))?[ \t]+)?use[ \t]+/ && s ~ /(^|[^A-Za-z0-9_])(vidcut_system|vidcut_storage|dirs|disk_cache)([^A-Za-z0-9_]|$)/) {
          in_sys_use = 1
        }
        if (in_sys_use) {
          if (s ~ /(^|[^A-Za-z0-9_])disk_cache([^A-Za-z0-9_]|$)/) {
            printf "%s:%d:%s\n", fn, ln, raw
            if (s ~ /;/) { in_sys_use = 0; dirs_brace = 0 }
            return 1
          }
          if (s ~ /(^|[^A-Za-z0-9_])dirs[ \t]+as[ \t]+[A-Za-z_][A-Za-z0-9_]*/) {
            tmp = s
            while (match(tmp, /(^|[^A-Za-z0-9_])dirs[ \t]+as[ \t]+[A-Za-z_][A-Za-z0-9_]*/)) {
              rest = substr(tmp, RSTART, RLENGTH)
              sub(/^.*as[ \t]+/, "", rest)
              aliases[++n_alias] = rest
              tmp = substr(tmp, RSTART + RLENGTH)
            }
          }
          if (s ~ /(^|[^A-Za-z0-9_])dirs::\{/) {
            tmp = s
            sub(/^.*dirs::/, "", tmp)
            if (tmp ~ /(^|[^A-Za-z0-9_])(cache|models|\*)([^A-Za-z0-9_]|$)/) {
              printf "%s:%d:%s\n", fn, ln, raw
              if (s ~ /;/) { in_sys_use = 0; dirs_brace = 0 }
              return 1
            }
            o = gsub(/\{/, "{", tmp)
            c = gsub(/\}/, "}", tmp)
            dirs_brace = o - c
            if (dirs_brace < 0) dirs_brace = 0
          } else if (dirs_brace > 0) {
            if (s ~ /(^|[^A-Za-z0-9_])(cache|models|\*)([^A-Za-z0-9_]|$)/) {
              printf "%s:%d:%s\n", fn, ln, raw
              if (s ~ /;/) { in_sys_use = 0; dirs_brace = 0 }
              return 1
            }
            tmp = s
            o = gsub(/\{/, "{", tmp)
            c = gsub(/\}/, "}", tmp)
            dirs_brace += o - c
            if (dirs_brace < 0) dirs_brace = 0
          }
          if (s ~ /;/) {
            in_sys_use = 0
            dirs_brace = 0
          }
        }
        return 0
      }
      {
        check_line(clean($0), $0, FILENAME, FNR)
      }'
)
if [[ -n "$cache_models_calls" ]]; then
  echo "only vidcut-storage and vidcut-system/src/dirs.rs may call dirs::cache, dirs::models, or use disk_cache:" >&2
  printf '%s\n' "$cache_models_calls" | sed 's/^/  /' >&2
  exit 1
fi

step "vidcut-settings uses no files, threads or clock"
settings_io=$(
  grep -E '^crates/vidcut-settings/src/.*\.rs$' "$tmp_check/rs_files" \
    | grep -v -E '^crates/vidcut-settings/src/(.*/)?tests(/|\.rs$)|_tests\.rs$' \
    | LC_ALL=C xargs awk '
      FNR == 1 { pending = 0; in_test = 0; depth = 0; started = 0; in_std_use = 0; line = "" }
      function clean(s) {
        gsub(/\047([^\\\047]|\\([nrt0\047"\\]|x[0-9A-Fa-f][0-9A-Fa-f]|u\{[0-9A-Fa-f_]+\}))\047/, "", s)
        gsub(/"([^"\\]|\\.)*"/, "", s)
        return s
      }
      /^[ \t]*#\[cfg\(test\)\]/ {
        line = $0
        sub(/^[ \t]*#\[cfg\(test\)\][ \t]*/, "", line)
        pending = 1
        if (line == "") next
      }
      pending {
        line = (line != "") ? line : $0
        if (line ~ /^[ \t]*#\[/) { line = ""; next }
        s = clean(line); line = ""
        if (s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?(use|mod)[ \t]+.*;[ \t]*$/) {
          pending = 0
          next
        }
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) {
          started = 1; in_test = 1; pending = 0; depth = o - c
          if (depth <= 0) { in_test = 0; started = 0 }
        } else if (s ~ /;[ \t]*$/) {
          pending = 0
        }
        next
      }
      in_test {
        s = clean($0)
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) started = 1
        depth += o - c
        if (started && depth <= 0) { in_test = 0; started = 0 }
        next
      }
      {
        s = clean($0)
        if (s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?use[ \t]+std::/) in_std_use = 1
        if (s ~ /(^|[^A-Za-z0-9_])(std::fs|std::thread|SystemTime|Instant::now|vidcut_system)([^A-Za-z0-9_]|$)/ ||
            (in_std_use && s ~ /(^|[^A-Za-z0-9_])(fs|thread)([^A-Za-z0-9_]|$)/) ||
            s ~ /\.(is_file|is_dir|exists|try_exists|metadata|symlink_metadata|is_symlink|read_dir|read_link|canonicalize)\(/ ||
            s ~ /(^|[^A-Za-z0-9_])Path::(exists|try_exists|is_file|is_dir|metadata|symlink_metadata|is_symlink|read_dir|read_link|canonicalize)\(/) {
          printf "%s:%d:%s\n", FILENAME, FNR, $0
        }
        if (in_std_use && s ~ /;/) in_std_use = 0
      }'
)
if [[ -n "$settings_io" ]]; then
  echo "vidcut-settings must not use files, threads, clock, or vidcut_system:" >&2
  printf '%s\n' "$settings_io" | sed 's/^/  /' >&2
  exit 1
fi

step "only owning parts create, write, move or delete files"
# Allowlisted owners and remaining exceptions:
#   developer .npy dumps: vidcut-media/src/npy.rs (whole file), plus line-scoped
#     std::fs::create_dir_all dump lines in vidcut-ai/src/{interpolate,subjects,upscale/flashvsr}.rs
#     and vidcut-analysis/src/mask.rs
file_writes=$(
  grep -E '^crates/.*\.rs$' "$tmp_check/rs_files" \
    | grep -v -E '/(examples|tests|benches)/|/(build|tests|[a-z0-9_]+_tests)\.rs$' \
    | grep -v -E '^crates/(vidcut-storage|vidcut-interop|vidcut-export|vidcut-log|vidcut-system)/' \
    | grep -v -E '^crates/vidcut-engine/src/ipc/' \
    | grep -v -E '^crates/vidcut-media/src/decode/braw\.rs$' \
    | grep -v -E '^crates/vidcut-media/src/npy\.rs$' \
    | LC_ALL=C xargs awk '
      FNR == 1 {
        pending = 0; in_test = 0; depth = 0; started = 0; line = ""
        in_std_use = 0; in_fs_use = 0; fs_brace = 0; in_sys_use = 0
        n_fs = 0; delete fs_alias
        n_temp = 0; delete temp_alias
        n_oo = 0; delete oo_alias
        oo_stmt = 0
      }
      function clean(s) {
        gsub(/\047([^\\\047]|\\([nrt0\047"\\]|x[0-9A-Fa-f][0-9A-Fa-f]|u\{[0-9A-Fa-f_]+\}))\047/, "", s)
        gsub(/"([^"\\]|\\.)*"/, "", s)
        return s
      }
      function record_aliases(s, target, arr,   tmp, rest, cnt) {
        cnt = 0
        tmp = s
        while (match(tmp, "(^|[^A-Za-z0-9_])" target "[ \t]+as[ \t]+[A-Za-z_][A-Za-z0-9_]*")) {
          rest = substr(tmp, RSTART, RLENGTH)
          sub(/^.*as[ \t]+/, "", rest)
          if (target == "fs") { fs_alias[++n_fs] = rest }
          else if (target == "temp") { temp_alias[++n_temp] = rest }
          else if (target == "OpenOptions") { oo_alias[++n_oo] = rest }
          tmp = substr(tmp, RSTART + RLENGTH)
          cnt++
        }
        return cnt
      }
      /^[ \t]*#\[cfg\(test\)\]/ {
        line = $0
        sub(/^[ \t]*#\[cfg\(test\)\][ \t]*/, "", line)
        pending = 1
        if (line == "") next
      }
      pending {
        line = (line != "") ? line : $0
        if (line ~ /^[ \t]*#\[/) { line = ""; next }
        s = clean(line); line = ""
        if (s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?(use|mod)[ \t]+.*;[ \t]*$/) {
          pending = 0
          next
        }
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) {
          started = 1; in_test = 1; pending = 0; depth = o - c
          if (depth <= 0) { in_test = 0; started = 0 }
        } else if (s ~ /;[ \t]*$/) {
          pending = 0
        }
        next
      }
      in_test {
        s = clean($0)
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) started = 1
        depth += o - c
        if (started && depth <= 0) { in_test = 0; started = 0 }
        next
      }
      (FILENAME == "crates/vidcut-ai/src/interpolate.rs" ||
       FILENAME == "crates/vidcut-ai/src/subjects.rs" ||
       FILENAME == "crates/vidcut-analysis/src/mask.rs") &&
        $0 ~ /^[ \t]*std::fs::create_dir_all\(&dir\)\?;[ \t]*$/ { next }
      FILENAME == "crates/vidcut-ai/src/upscale/flashvsr.rs" &&
        $0 ~ /^[ \t]*std::fs::create_dir_all\(dir\)\?;[ \t]*$/ { next }
      {
        s = clean($0)
        if (s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?use[ \t]+/) {
          if (s ~ /(^|[^A-Za-z0-9_])std::/) in_std_use = 1
          if (s ~ /(^|[^A-Za-z0-9_])(std::fs|fs::)/) in_fs_use = 1
          if (s ~ /(^|[^A-Za-z0-9_])vidcut_system::/) in_sys_use = 1
        }
        bad = 0
        mut = "(write|remove_file|remove_dir|remove_dir_all|rename|copy|create_dir|create_dir_all|hard_link|soft_link|set_permissions|DirBuilder)"
        if (s ~ ("(^|[^A-Za-z0-9_])(std::)?fs::" mut "([^A-Za-z0-9_]|$)") ||
            s ~ /(^|[^A-Za-z0-9_])(std::fs::)?(File::create|File::create_new)([^A-Za-z0-9_]|$)/ ||
            s ~ /(^|[^A-Za-z0-9_])(DirBuilder|symlink|symlink_file|symlink_dir)([^A-Za-z0-9_]|$)/ ||
            s ~ /(^|[^A-Za-z0-9_])vidcut_system::temp([^A-Za-z0-9_]|$)/ ||
            s ~ /(^|[^A-Za-z0-9_])(std::fs::\*|vidcut_system::\*)/) {
          bad = 1
        }
        for (i = 1; i <= n_fs; i++) {
          if (s ~ ("(^|[^A-Za-z0-9_])" fs_alias[i] "::" mut "([^A-Za-z0-9_]|$)") ||
              s ~ ("(^|[^A-Za-z0-9_])" fs_alias[i] "::(File::create|File::create_new|\\*)([^A-Za-z0-9_]|$)")) bad = 1
        }
        for (i = 1; i <= n_temp; i++) {
          if (s ~ ("(^|[^A-Za-z0-9_])" temp_alias[i] "::")) bad = 1
        }
        if (s ~ /(^|[^A-Za-z0-9_])(OpenOptions::new|File::options)\(/) oo_stmt = 1
        for (i = 1; i <= n_fs; i++) {
          if (s ~ ("(^|[^A-Za-z0-9_])" fs_alias[i] "::File::options\\(")) oo_stmt = 1
        }
        for (i = 1; i <= n_oo; i++) {
          if (s ~ ("(^|[^A-Za-z0-9_])" oo_alias[i] "::new\\(")) oo_stmt = 1
        }
        if (oo_stmt) {
          if (s ~ /\.(write|append|create|create_new|truncate)\(/) bad = 1
          if (s ~ /;/) oo_stmt = 0
        }
        if (in_std_use || in_fs_use || in_sys_use) {
          if (in_std_use) {
            record_aliases(s, "fs", fs_alias)
            record_aliases(s, "OpenOptions", oo_alias)
            if (s ~ /(^|[^A-Za-z0-9_])fs::\{/) {
              tmp = s; sub(/^.*fs::/, "", tmp)
              if (tmp ~ ("(^|[^A-Za-z0-9_])(" mut "|\\*)([^A-Za-z0-9_]|$)")) bad = 1
              o = gsub(/\{/, "{", tmp); c = gsub(/\}/, "}", tmp)
              fs_brace = o - c; if (fs_brace < 0) fs_brace = 0
            } else if (fs_brace > 0) {
              if (s ~ ("(^|[^A-Za-z0-9_])(" mut "|\\*)([^A-Za-z0-9_]|$)")) bad = 1
              tmp = s; o = gsub(/\{/, "{", tmp); c = gsub(/\}/, "}", tmp)
              fs_brace += o - c; if (fs_brace < 0) fs_brace = 0
            }
          }
          if (in_fs_use) {
            record_aliases(s, "OpenOptions", oo_alias)
            if (s ~ ("(^|[^A-Za-z0-9_])" mut "([^A-Za-z0-9_]|$)") ||
                s ~ /(^|[^A-Za-z0-9_])fs::\*/) {
              bad = 1
            }
          }
          if (in_sys_use) {
            record_aliases(s, "temp", temp_alias)
            if (s ~ /(^|[^A-Za-z0-9_])(temp|\*)([^A-Za-z0-9_]|$)/) bad = 1
          }
          if (s ~ /;/) {
            in_std_use = 0; in_fs_use = 0; fs_brace = 0; in_sys_use = 0
          }
        }
        if (bad) printf "%s:%d:%s\n", FILENAME, FNR, $0
      }'
)
if [[ -n "$file_writes" ]]; then
  echo "only owning parts may create, write, move or delete files:" >&2
  printf '%s\n' "$file_writes" | sed 's/^/  /' >&2
  exit 1
fi

step "vidcut-base, vidcut-commands and vidcut-plan use no files, threads or clock"
# Line-scoped exception:
#   crates/vidcut-commands/src/protocol.rs schema thread (# step 28)
pure_io=$(
  grep -E '^crates/(vidcut-base|vidcut-commands|vidcut-plan)/src/.*\.rs$' "$tmp_check/rs_files" \
    | grep -v -E '^crates/[^/]+/src/(.*/)?tests(/|\.rs$)|_tests\.rs$' \
    | LC_ALL=C xargs awk '
      FNR == 1 { pending = 0; in_test = 0; depth = 0; started = 0; in_std_use = 0; line = "" }
      function clean(s) {
        gsub(/\047([^\\\047]|\\([nrt0\047"\\]|x[0-9A-Fa-f][0-9A-Fa-f]|u\{[0-9A-Fa-f_]+\}))\047/, "", s)
        gsub(/"([^"\\]|\\.)*"/, "", s)
        return s
      }
      /^[ \t]*#\[cfg\(test\)\]/ {
        line = $0
        sub(/^[ \t]*#\[cfg\(test\)\][ \t]*/, "", line)
        pending = 1
        if (line == "") next
      }
      pending {
        line = (line != "") ? line : $0
        if (line ~ /^[ \t]*#\[/) { line = ""; next }
        s = clean(line); line = ""
        if (s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?(use|mod)[ \t]+.*;[ \t]*$/) {
          pending = 0
          next
        }
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) {
          started = 1; in_test = 1; pending = 0; depth = o - c
          if (depth <= 0) { in_test = 0; started = 0 }
        } else if (s ~ /;[ \t]*$/) {
          pending = 0
        }
        next
      }
      in_test {
        s = clean($0)
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) started = 1
        depth += o - c
        if (started && depth <= 0) { in_test = 0; started = 0 }
        next
      }
      FILENAME == "crates/vidcut-commands/src/protocol.rs" && $0 ~ /^[ \t]*std::thread::Builder::new\(\)[ \t]*$/ { next }
      {
        s = clean($0)
        if (s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?use[ \t]+std::/) in_std_use = 1
        if (s ~ /(^|[^A-Za-z0-9_])(std::fs|std::thread|SystemTime|Instant::now|vidcut_system)([^A-Za-z0-9_]|$)/ ||
            (in_std_use && s ~ /(^|[^A-Za-z0-9_])(fs|thread)([^A-Za-z0-9_]|$)/) ||
            s ~ /\.(is_file|is_dir|exists|try_exists|metadata|symlink_metadata|is_symlink|read_dir|read_link|canonicalize)\(/ ||
            s ~ /(^|[^A-Za-z0-9_])Path::(exists|try_exists|is_file|is_dir|metadata|symlink_metadata|is_symlink|read_dir|read_link|canonicalize)\(/) {
          printf "%s:%d:%s\n", FILENAME, FNR, $0
        }
        if (in_std_use && s ~ /;/) in_std_use = 0
      }'
)
if [[ -n "$pure_io" ]]; then
  echo "vidcut-base, vidcut-commands and vidcut-plan must not use files, threads, clock, or vidcut_system:" >&2
  printf '%s\n' "$pure_io" | sed 's/^/  /' >&2
  exit 1
fi

step "no engine state owner uses another owner"
owner_err=$(
  grep -E '^crates/vidcut-engine/src/live/owners/.+\.rs$' "$tmp_check/rs_files" \
    | grep -v '^crates/vidcut-engine/src/live/owners/mod\.rs$' \
    | LC_ALL=C xargs awk '
      BEGIN {
        owners_list = "messages settings jobs media_facts workspace playback project"
        n_all = split(owners_list, all_owners, " ")
        struct_of["messages"] = "MessagesOwner"
        struct_of["settings"] = "SettingsOwner"
        struct_of["jobs"] = "JobsOwner"
        struct_of["media_facts"] = "MediaFactsOwner"
        struct_of["workspace"] = "WorkspaceOwner"
        struct_of["playback"] = "PlaybackOwner"
        struct_of["project"] = "ProjectOwner"
      }
      function clean(s) {
        gsub(/\047([^\\\047]|\\([nrt0\047"\\]|x[0-9A-Fa-f][0-9A-Fa-f]|u\{[0-9A-Fa-f_]+\}))\047/, "", s)
        gsub(/"([^"\\]|\\.)*"/, "", s)
        return s
      }
      function super_prefix(up,    p, k) {
        p = "super"
        for (k = 1; k < up; k++) p = p "::super"
        return p
      }
      function record_owner_aliases(buf, prefix,    rest, re, alias_s, after, d, i, ch, seg, m, toks, tok) {
        re = "(^|[^A-Za-z0-9_])" prefix "[ \t]+as[ \t]+([A-Za-z_][A-Za-z0-9_]*)"
        rest = buf
        while (match(rest, re)) {
          alias_s = substr(rest, RSTART, RLENGTH)
          sub(/^.*as[ \t]+/, "", alias_s)
          bad_ns[alias_s] = 1
          rest = substr(rest, RSTART + RLENGTH)
        }
        re = "(^|[^A-Za-z0-9_])" prefix "::\\{"
        rest = buf
        while (match(rest, re)) {
          after = substr(rest, RSTART + RLENGTH - 1)
          rest = substr(rest, RSTART + RLENGTH)
          d = 0; seg = ""
          for (i = 1; i <= length(after); i++) {
            ch = substr(after, i, 1)
            if (ch == "{") { d++; if (d == 1) continue }
            else if (ch == "}") { d--; if (d == 0) break }
            if (d == 1) seg = seg ch
          }
          m = split(seg, toks, ",")
          for (i = 1; i <= m; i++) {
            tok = toks[i]
            if (match(tok, /(^|[^A-Za-z0-9_])self[ \t]+as[ \t]+[A-Za-z_][A-Za-z0-9_]*/)) {
              alias_s = substr(tok, RSTART, RLENGTH)
              sub(/^.*as[ \t]+/, "", alias_s)
              bad_ns[alias_s] = 1
            }
          }
        }
      }
      function check_prefix_use(buf, prefix, start_line,    rest, re, after, d, i, ch, seg, tok, m, toks, head) {
        re = "(^|[^A-Za-z0-9_])" prefix "::"
        rest = buf
        while (match(rest, re)) {
          after = substr(rest, RSTART + RLENGTH)
          rest = after
          if (substr(after, 1, 1) == "{") {
            d = 0; seg = ""
            for (i = 1; i <= length(after); i++) {
              ch = substr(after, i, 1)
              if (ch == "{") { d++; if (d == 1) continue }
              else if (ch == "}") { d--; if (d == 0) break }
              if (d == 1) seg = seg ch
            }
            if (seg ~ /(^|[^A-Za-z0-9_])\*([^A-Za-z0-9_]|$)/) {
              printf "%s:%d: imports all sibling owners: %s\n", FILENAME, start_line, buf
              return 1
            }
            m = split(seg, toks, ",")
            for (i = 1; i <= m; i++) {
              tok = toks[i]
              sub(/^[ \t]+/, "", tok)
              if (match(tok, /^[A-Za-z_][A-Za-z0-9_]*/)) {
                head = substr(tok, RSTART, RLENGTH)
                if (head in other_mods) {
                  printf "%s:%d: uses another owner (%s): %s\n", FILENAME, start_line, head, buf
                  return 1
                }
              }
            }
          } else {
            if (substr(after, 1, 1) == "*") {
              printf "%s:%d: imports all sibling owners: %s\n", FILENAME, start_line, buf
              return 1
            }
            if (match(after, /^[A-Za-z_][A-Za-z0-9_]*/)) {
              head = substr(after, RSTART, RLENGTH)
              if (head in other_mods) {
                printf "%s:%d: uses another owner (%s): %s\n", FILENAME, start_line, head, buf
                return 1
              }
            }
          }
        }
        return 0
      }
      function check_prefixes_in_line(s, ln, is_use,    up, sp, p, a, re, k, n_p, pfx) {
        if (s ~ other_struct_re) {
          printf "%s:%d: names another owner struct: %s\n", FILENAME, ln, s
          return 1
        }
        up = base_depth + rel_depth + 1
        sp = super_prefix(up)
        n_p = split("owners live::owners crate::live::owners " sp, pfx, " ")
        for (k = 1; k <= n_p; k++) {
          p = pfx[k]
          if (is_use) {
            record_owner_aliases(s, p)
            if (check_prefix_use(s, p, ln)) return 1
          } else {
            re = "(^|[^A-Za-z0-9_])" p "::(" other_mod_re ")([^A-Za-z0-9_]|$)"
            if (s ~ re) {
              printf "%s:%d: uses another owner: %s\n", FILENAME, ln, s
              return 1
            }
          }
        }
        for (a in bad_ns) {
          if (is_use) {
            if (check_prefix_use(s, a, ln)) return 1
          } else {
            re = "(^|[^A-Za-z0-9_])" a "::(" other_mod_re ")([^A-Za-z0-9_]|$)"
            if (s ~ re) {
              printf "%s:%d: uses another owner via alias %s: %s\n", FILENAME, ln, a, s
              return 1
            }
          }
        }
        return 0
      }
      FNR == 1 {
        delete other_mods; delete bad_ns; delete mod_stack
        brace = 0; rel_depth = 0; pending_mod = 0
        in_use = 0; use_buf = ""; use_line = 0
        rel = FILENAME
        sub(/^crates\/vidcut-engine\/src\/live\/owners\//, "", rel)
        owner = rel; sub(/(\/|[.]rs$).*$/, "", owner)
        base_depth = (rel ~ /\// && rel !~ /^[^\/]+\/mod[.]rs$/) ? 1 : 0
        other_mod_re = ""; other_struct_re = ""
        for (i = 1; i <= n_all; i++) {
          nm = all_owners[i]
          if (nm != owner) {
            other_mods[nm] = 1
            other_mod_re = (other_mod_re == "" ? nm : other_mod_re "|" nm)
            st = struct_of[nm]
            other_struct_re = (other_struct_re == "" ? st : other_struct_re "|" st)
          }
        }
        other_struct_re = "(^|[^A-Za-z0-9_])(" other_struct_re ")([^A-Za-z0-9_]|$)"
      }
      {
        s = clean($0)
        if (!in_use && s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?use[ \t]+/) {
          in_use = 1; use_buf = s; use_line = FNR
        } else if (in_use) {
          use_buf = use_buf " " s
        }
        if (in_use) {
          if (s ~ /;/) {
            gsub(/[ \t]+/, " ", use_buf)
            sub(/^ /, "", use_buf)
            check_prefixes_in_line(use_buf, use_line, 1)
            in_use = 0; use_buf = ""
          }
        } else {
          check_prefixes_in_line(s, FNR, 0)
        }
        if (s ~ /(^|[^A-Za-z0-9_])mod[ \t]+[A-Za-z_][A-Za-z0-9_]*/ && s !~ /;/) {
          pending_mod = 1
        }
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (pending_mod && o > 0) {
          rel_depth++
          mod_stack[rel_depth] = brace
          pending_mod = 0
        }
        brace += o - c
        while (rel_depth > 0 && brace <= mod_stack[rel_depth]) {
          delete mod_stack[rel_depth]
          rel_depth--
        }
      }'
)
if [[ -n "$owner_err" ]]; then
  echo "engine state owner references another owner:" >&2
  printf '%s\n' "$owner_err" | sed 's/^/  /' >&2
  exit 1
fi

step "vidcut-engine does not call project_diff::compare outside tests"
engine_diff_err=$(
  grep -E '^crates/vidcut-engine/src/.*\.rs$' "$tmp_check/rs_files" \
    | grep -v -E '^crates/vidcut-engine/src/(.*/)?tests(/|\.rs$)|_tests\.rs$' \
    | LC_ALL=C xargs awk '
      FNR == 1 { pending = 0; in_test = 0; depth = 0; started = 0; line = "" }
      function clean(s) {
        gsub(/\047([^\\\047]|\\([nrt0\047"\\]|x[0-9A-Fa-f][0-9A-Fa-f]|u\{[0-9A-Fa-f_]+\}))\047/, "", s)
        gsub(/"([^"\\]|\\.)*"/, "", s)
        return s
      }
      /^[ \t]*#\[cfg\(test\)\]/ {
        line = $0
        sub(/^[ \t]*#\[cfg\(test\)\][ \t]*/, "", line)
        pending = 1
        if (line == "") next
      }
      pending {
        line = (line != "") ? line : $0
        if (line ~ /^[ \t]*#\[/) { line = ""; next }
        s = clean(line); line = ""
        if (s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?(use|mod)[ \t]+.*;[ \t]*$/) {
          pending = 0
          next
        }
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) {
          started = 1; in_test = 1; pending = 0; depth = o - c
          if (depth <= 0) { in_test = 0; started = 0 }
        } else if (s ~ /;[ \t]*$/) {
          pending = 0
        }
        next
      }
      in_test {
        s = clean($0)
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) started = 1
        depth += o - c
        if (started && depth <= 0) { in_test = 0; started = 0 }
        next
      }
      {
        s = clean($0)
        if (s ~ /(^|[^A-Za-z0-9_])project_diff::compare([^A-Za-z0-9_]|$)/) {
          printf "%s:%d:%s\n", FILENAME, FNR, $0
        }
      }'
)
if [[ -n "$engine_diff_err" ]]; then
  echo "vidcut-engine must not call project_diff::compare outside tests:" >&2
  printf '%s\n' "$engine_diff_err" | sed 's/^/  /' >&2
  exit 1
fi

step "each command has one file in vidcut-engine"
missing_area_files=""
for area in color edit export media picture project sound subtitles timeline window; do
  f="crates/vidcut-engine/src/live/areas/${area}.rs"
  if [[ ! -f "$f" ]]; then
    missing_area_files="${missing_area_files}${f}"$'\n'
  fi
done
if [[ -n "$missing_area_files" ]]; then
  echo "missing engine area file(s):" >&2
  printf '%s' "$missing_area_files" | sed 's/^/  /' >&2
  exit 1
fi
engine_cmd_err=$(
  grep -E '^crates/vidcut-engine/src/.*\.rs$' "$tmp_check/rs_files" \
    | grep -v -E '^crates/vidcut-engine/src/(.*/)?tests(/|\.rs$)|_tests\.rs$' \
    | LC_ALL=C xargs awk '
      BEGIN {
        n_areas = split("Color Edit Export Media Picture Project Sound Subtitles Timeline Window", areas, " ")
      }
      FNR == 1 { pending = 0; in_test = 0; depth = 0; started = 0; line = "" }
      function clean(s) {
        gsub(/\047([^\\\047]|\\([nrt0\047"\\]|x[0-9A-Fa-f][0-9A-Fa-f]|u\{[0-9A-Fa-f_]+\}))\047/, "", s)
        gsub(/"([^"\\]|\\.)*"/, "", s)
        return s
      }
      /^[ \t]*#\[cfg\(test\)\]/ {
        line = $0
        sub(/^[ \t]*#\[cfg\(test\)\][ \t]*/, "", line)
        pending = 1
        if (line == "") next
      }
      pending {
        line = (line != "") ? line : $0
        if (line ~ /^[ \t]*#\[/) { line = ""; next }
        s = clean(line); line = ""
        if (s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?(use|mod)[ \t]+.*;[ \t]*$/) {
          pending = 0
          next
        }
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) {
          started = 1; in_test = 1; pending = 0; depth = o - c
          if (depth <= 0) { in_test = 0; started = 0 }
        } else if (s ~ /;[ \t]*$/) {
          pending = 0
        }
        next
      }
      in_test {
        s = clean($0)
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) started = 1
        depth += o - c
        if (started && depth <= 0) { in_test = 0; started = 0 }
        next
      }
      {
        s = clean($0)
        for (i = 1; i <= n_areas; i++) {
          a = areas[i]
          lower = tolower(a)
          expected = "crates/vidcut-engine/src/live/areas/" lower ".rs"
          cmd_re = "(^|[^A-Za-z0-9_])" a "Command([^A-Za-z0-9_]|$)"
          if (s ~ cmd_re && FILENAME != expected) {
            printf "%s:%d: references %sCommand outside %s: %s\n", FILENAME, FNR, a, expected, $0
          }
          req_re = "(^|[^A-Za-z0-9_])Request::" a "([^A-Za-z0-9_]|$)"
          if (s ~ req_re && FILENAME != expected && FILENAME != "crates/vidcut-engine/src/live/areas/mod.rs") {
            printf "%s:%d: matches Request::%s outside %s: %s\n", FILENAME, FNR, a, expected, $0
          }
        }
        if (s ~ /(^|[^A-Za-z0-9_])vidcut_commands(::[A-Za-z0-9_]+)*::\*/) {
          printf "%s:%d: wildcard import from vidcut_commands: %s\n", FILENAME, FNR, $0
        }
      }'
)
if [[ -n "$engine_cmd_err" ]]; then
  echo "engine command referenced outside its area file:" >&2
  printf '%s\n' "$engine_cmd_err" | sed 's/^/  /' >&2
  exit 1
fi

step "only the jobs module starts threads in vidcut-engine"
if [[ ! -f crates/vidcut-engine/src/live/owners/jobs/mod.rs ]]; then
  echo "missing crates/vidcut-engine/src/live/owners/jobs/mod.rs" >&2
  exit 1
fi
engine_thread_err=$(
  grep -E '^crates/vidcut-engine/src/.*\.rs$' "$tmp_check/rs_files" \
    | grep -v -E '^crates/vidcut-engine/src/(.*/)?tests(/|\.rs$)|_tests\.rs$' \
    | grep -v '^crates/vidcut-engine/src/live/owners/jobs/' \
    | LC_ALL=C xargs awk '
      BEGIN {
        n_allowed = split("vidcut-session vidcut-ipc vidcut-ipc-conn vidcut-cancel vidcut-viewer vidcut-viewer-close vidcut-two-up-close vidcut-tiles- vidcut-look vidcut-missing-media vidcut-plugin-ui", allowed, " ")
        fname = ""
        nlines = 0
      }
      function save_file(    i, ln, rest, t, o, c, k, win, ok, a, nm) {
        pending = 0; in_test = 0; depth = 0; started = 0
        for (i = 1; i <= nlines; i++) {
          ln = raw[i]
          if (ln ~ /^[ \t]*#\[cfg\(test\)\]/) {
            rest = ln
            sub(/^[ \t]*#\[cfg\(test\)\][ \t]*/, "", rest)
            pending = 1
            if (rest == "") continue
            ln = rest
          }
          if (pending) {
            if (ln ~ /^[ \t]*#\[/) continue
            if (ln ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?(use|mod)[ \t]+.*;[ \t]*$/) {
              pending = 0
              continue
            }
            o = gsub(/\{/, "{", ln)
            c = gsub(/\}/, "}", ln)
            if (o > 0) {
              started = 1; in_test = 1; pending = 0; depth = o - c
              if (depth <= 0) { in_test = 0; started = 0 }
            } else if (ln ~ /;[ \t]*$/) {
              pending = 0
            }
            continue
          }
          if (in_test) {
            t = ln
            o = gsub(/\{/, "{", t)
            c = gsub(/\}/, "}", t)
            if (o > 0) started = 1
            depth += o - c
            if (started && depth <= 0) { in_test = 0; started = 0 }
            continue
          }
          if (ln ~ /(^|[^A-Za-z0-9_])use[ \t]+.*threads::.*(spawn|scoped|closing)([^A-Za-z0-9_]|$)/ ||
              ln ~ /(^|[^A-Za-z0-9_])use[ \t]+.*std::thread::.*(spawn|Builder|scope)([^A-Za-z0-9_]|$)/) {
            printf "%s:%d: imports thread spawn outside jobs module: %s\n", fname, i, ln
            continue
          }
          if (ln ~ /(^|[^A-Za-z0-9_])threads::(spawn|scoped|closing)([^A-Za-z0-9_]|$)/ ||
              ln ~ /(^|[^A-Za-z0-9_])(std::)?thread::(spawn|Builder|scope)([^A-Za-z0-9_]|$)/) {
            win = ""
            for (k = i; k <= i + 3 && k <= nlines; k++) win = win " " raw[k]
            ok = 0
            for (a = 1; a <= n_allowed; a++) {
              nm = allowed[a]
              if (nm == "vidcut-tiles-") {
                if (index(win, "\"" nm) > 0) { ok = 1; break }
              } else {
                if (index(win, "\"" nm "\"") > 0) { ok = 1; break }
              }
            }
            if (!ok) {
              printf "%s:%d: starts thread outside jobs module: %s\n", fname, i, ln
            }
          }
        }
        delete raw
        nlines = 0
      }
      FNR == 1 {
        if (fname != "") save_file()
        fname = FILENAME
        nlines = 0
      }
      {
        nlines++
        raw[nlines] = $0
      }
      END {
        if (fname != "") save_file()
      }'
)
if [[ -n "$engine_thread_err" ]]; then
  echo "thread started outside vidcut-engine jobs module:" >&2
  printf '%s\n' "$engine_thread_err" | sed 's/^/  /' >&2
  exit 1
fi

step "only the settings owner reads or parses preferences"
prefs_read_err=$(
  grep -E '^crates/.*/src/.*\.rs$' "$tmp_check/rs_files" \
    | grep -v -E '^(crates/vidcut-engine/src/live/owners/settings/|crates/vidcut-storage/src/settings/preferences\.rs$|crates/vidcut-settings/src/preferences\.rs$)' \
    | grep -v -E '^crates/[^/]+/src/(.*/)?tests(/|\.rs$)|_tests\.rs$' \
    | LC_ALL=C xargs awk '
      FNR == 1 { pending = 0; in_test = 0; depth = 0; started = 0; line = "" }
      function clean(s) {
        gsub(/\047([^\\\047]|\\([nrt0\047"\\]|x[0-9A-Fa-f][0-9A-Fa-f]|u\{[0-9A-Fa-f_]+\}))\047/, "", s)
        gsub(/"([^"\\]|\\.)*"/, "", s)
        return s
      }
      /^[ \t]*#\[cfg\(test\)\]/ {
        line = $0
        sub(/^[ \t]*#\[cfg\(test\)\][ \t]*/, "", line)
        pending = 1
        if (line == "") next
      }
      pending {
        line = (line != "") ? line : $0
        if (line ~ /^[ \t]*#\[/) { line = ""; next }
        s = clean(line); line = ""
        if (s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?(use|mod)[ \t]+.*;[ \t]*$/) {
          pending = 0
          next
        }
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) {
          started = 1; in_test = 1; pending = 0; depth = o - c
          if (depth <= 0) { in_test = 0; started = 0 }
        } else if (s ~ /;[ \t]*$/) {
          pending = 0
        }
        next
      }
      in_test {
        s = clean($0)
        o = gsub(/\{/, "{", s)
        c = gsub(/\}/, "}", s)
        if (o > 0) started = 1
        depth += o - c
        if (started && depth <= 0) { in_test = 0; started = 0 }
        next
      }
      {
        s = clean($0)
        if (s ~ /(^|[^A-Za-z0-9_])(crate::preferences|vidcut_engine::preferences|owners::settings::preferences|prefs_storage::read_text|preferences::read_text|preferences::parse_toml)([^A-Za-z0-9_]|$)/) {
          printf "%s:%d:%s\n", FILENAME, FNR, $0
        }
      }'
)
if [[ -n "$prefs_read_err" ]]; then
  echo "preferences read or parsed outside the settings owner:" >&2
  printf '%s\n' "$prefs_read_err" | sed 's/^/  /' >&2
  exit 1
fi

step "permitted mutable process-wide statics"
statics_err=$(
  {
    cat <<'ALLOW'
crates/vidcut-media/src/card.rs LOSSES graphics card
crates/vidcut-media/src/card.rs RECENT_LOSSES graphics card
crates/vidcut-media/src/card.rs MADE graphics card
crates/vidcut-media/src/card/held.rs SHARED_POOL graphics card
crates/vidcut-media/src/card/held.rs SHARES graphics card
crates/vidcut-media/src/cuda.rs SHARED graphics card
crates/vidcut-media/src/gpus.rs VIEWER_GPU graphics card
crates/vidcut-media/src/hw/mod.rs MAKING graphics card
crates/vidcut-media/src/hw/mod.rs BEST graphics card
crates/vidcut-media/src/hw/vaapi.rs SHARED graphics card
crates/vidcut-media/src/hw/vaapi.rs WAYS graphics card
crates/vidcut-media/src/hw/vaapi.rs NO_COPY graphics card
crates/vidcut-media/src/hw/vaapi.rs SIZES graphics card
crates/vidcut-media/src/hw/vulkan.rs SHARED graphics card
crates/vidcut-media/src/decode.rs OPEN FFmpeg
crates/vidcut-log/src/commands.rs COMMANDS log
crates/vidcut-log/src/lib.rs FILES log
crates/vidcut-ai/src/interpolate.rs ENGINE loaded AI model
crates/vidcut-ai/src/interpolate.rs USERS loaded AI model
crates/vidcut-ai/src/interpolate.rs REPORT loaded AI model
crates/vidcut-ai/src/interpolate/macos.rs SESSION loaded AI model
crates/vidcut-ai/src/isolate.rs LOADED loaded AI model
crates/vidcut-ai/src/transcribe.rs STARTED loaded AI model
crates/vidcut-ai/src/upscale.rs REPORT loaded AI model
crates/vidcut-ai/src/upscale.rs USERS loaded AI model
crates/vidcut-ai/src/upscale/flashvsr.rs ENGINE loaded AI model
crates/vidcut-ai/src/upscale/nanovsr.rs ENGINE loaded AI model
crates/vidcut-ai/src/voices.rs MODELS loaded AI model
crates/vidcut-draw/src/auto_color.rs RUNNER loaded AI model
crates/vidcut-analysis/src/mask.rs NET loaded AI model
crates/vidcut-media/src/buffers.rs SPARES process memory
crates/vidcut-media/src/buffers.rs ASKED process memory
crates/vidcut-media/src/memory.rs BOOK process memory
crates/vidcut-play/src/player/store.rs GLOBAL process memory
crates/vidcut-engine/src/thumbcache.rs WRITING disk cache
crates/vidcut-storage/src/disk_cache.rs LIVE disk cache
crates/vidcut-system/src/temp.rs LEFT disk cache
crates/vidcut/src/main.rs CANCEL threads
crates/vidcut-media/src/first.rs CLAIMS threads
crates/vidcut-media/src/first.rs BESIDE threads
crates/vidcut-media/src/turns.rs CPU_ANALYSES threads
crates/vidcut-play/src/player/video.rs WINDOW threads
crates/vidcut-play/src/player/video.rs FORWARD threads
crates/vidcut-play/src/player/video.rs WINDOW_FLAGS threads
crates/vidcut-storage/src/history.rs COMPACTING threads
crates/vidcut-system/src/threads.rs CLOSING threads
crates/vidcut-system/src/threads.rs ENDING threads
crates/vidcut-ai/src/interpolate.rs DUMPED id counter
crates/vidcut-ai/src/transcribe.rs NEXT id counter
crates/vidcut-draw/src/burn.rs NEXT id counter
crates/vidcut-media/src/card.rs IDS id counter
crates/vidcut-media/src/card/held.rs HELD_IDS id counter
crates/vidcut-media/src/card/held.rs SHARE_IDS id counter
crates/vidcut-analysis/src/mask.rs NEXT id counter
crates/vidcut-play/src/player/mod.rs PLAYERS id counter
crates/vidcut-system/src/temp.rs COUNT id counter
crates/vidcut-media/src/decode/braw.rs PATH singleton setting
crates/vidcut-media/src/gpus.rs CHOSEN singleton setting
crates/vidcut-play/src/player/mod.rs VIDEO_AUTO singleton setting
ALLOW
  } > "$tmp_check/statics_allow"
  found=$(
    grep -E '^crates/[^/]+/src/.*\.rs$' "$tmp_check/rs_files" \
      | grep -v -E '^crates/[^/]+/src/(.*/)?tests(/|\.rs$)|_tests\.rs$' \
      | LC_ALL=C xargs awk '
        FNR == 1 { pending = 0; in_test = 0; depth = 0; started = 0; tl_depth = 0; in_stmt = 0; stmt = ""; stmt_ln = 0; line = "" }
        function clean(s) {
          gsub(/\047([^\\\047]|\\([nrt0\047"\\]|x[0-9A-Fa-f][0-9A-Fa-f]|u\{[0-9A-Fa-f_]+\}))\047/, "", s)
          gsub(/"([^"\\]|\\.)*"/, "", s)
          return s
        }
        function check_stmt(f, ln, st,    is_mut, name, rhs) {
          if (st ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?static[ \t]+mut[ \t]+/) {
            is_mut = 1
          } else {
            is_mut = 0
          }
          rhs = st
          sub(/^[^:]*:/, "", rhs)
          if (rhs ~ /(^|[^A-Za-z0-9_])(Mutex|RwLock|Atomic[A-Za-z0-9_]*|UnsafeCell|Cell|RefCell|Slot|Line|LineStore|CacheState)([^A-Za-z0-9_]|$)/ ||
              rhs ~ /LazyLock<[ \t]*Store[ \t]*>/) {
            is_mut = 1
          }
          if (!is_mut) return
          name = st
          sub(/^[ \t]*(pub(\([^)]*\))?[ \t]+)?static[ \t]+(mut[ \t]+)?/, "", name)
          sub(/[^A-Za-z0-9_].*$/, "", name)
          if (name != "") {
            printf "%s %s %d\n", f, name, ln
          }
        }
        {
          if (in_stmt) {
            s = clean($0)
            stmt = stmt " " s
            if (s ~ /;/) {
              check_stmt(FILENAME, stmt_ln, stmt)
              in_stmt = 0; stmt = ""
            }
            next
          }
        }
        /^[ \t]*#\[cfg\(test\)\]/ {
          line = $0
          sub(/^[ \t]*#\[cfg\(test\)\][ \t]*/, "", line)
          pending = 1
          if (line == "") next
        }
        pending {
          line = (line != "") ? line : $0
          if (line ~ /^[ \t]*#\[/) { line = ""; next }
          s = clean(line); line = ""
          if (s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?(use|mod)[ \t]+.*;[ \t]*$/) {
            pending = 0
            next
          }
          o = gsub(/\{/, "{", s)
          c = gsub(/\}/, "}", s)
          if (o > 0) {
            started = 1; in_test = 1; pending = 0; depth = o - c
            if (depth <= 0) { in_test = 0; started = 0 }
          } else if (s ~ /[,;][ \t]*$/) {
            pending = 0
          }
          next
        }
        in_test {
          s = clean($0)
          o = gsub(/\{/, "{", s)
          c = gsub(/\}/, "}", s)
          if (o > 0) started = 1
          depth += o - c
          if (started && depth <= 0) { in_test = 0; started = 0 }
          next
        }
        {
          s = clean($0)
          if (tl_depth > 0) {
            o = gsub(/\{/, "{", s)
            c = gsub(/\}/, "}", s)
            tl_depth += o - c
            if (tl_depth < 0) tl_depth = 0
            next
          }
          if (s ~ /(^|[^A-Za-z0-9_])thread_local![ \t]*\{/) {
            o = gsub(/\{/, "{", s)
            c = gsub(/\}/, "}", s)
            tl_depth = o - c
            next
          }
          if (s ~ /^[ \t]*(pub(\([^)]*\))?[ \t]+)?static[ \t]+/) {
            stmt = s; stmt_ln = FNR
            if (s ~ /;/) {
              check_stmt(FILENAME, stmt_ln, stmt)
              stmt = ""
            } else {
              in_stmt = 1
            }
          }
        }'
  )
  awk -v allow="$tmp_check/statics_allow" '
    BEGIN {
      ok_reason["graphics card"] = 1
      ok_reason["FFmpeg"] = 1
      ok_reason["log"] = 1
      ok_reason["loaded AI model"] = 1
      ok_reason["process memory"] = 1
      ok_reason["disk cache"] = 1
      ok_reason["threads"] = 1
      ok_reason["id counter"] = 1
      ok_reason["singleton setting"] = 1
      while ((getline line < allow) > 0) {
        if (line == "") continue
        f = line; sub(/ .*/, "", f)
        rest = substr(line, length(f) + 2)
        nm = rest; sub(/ .*/, "", nm)
        rsn = substr(rest, length(nm) + 2)
        key = f " " nm
        if (!(rsn in ok_reason)) {
          printf "invalid reason for %s: %s\n", key, rsn
        }
        allowed[key] = rsn
      }
      close(allow)
    }
    {
      key = $1 " " $2
      seen[key] = 1
      if (!(key in allowed)) {
        printf "%s:%s: unlisted mutable process-wide static %s\n", $1, $3, $2
      }
    }
    END {
      for (key in allowed) {
        if (!(key in seen)) {
          printf "stale allowlist entry: %s (%s)\n", key, allowed[key]
        }
      }
    }' <<< "$found"
)
if [[ -n "$statics_err" ]]; then
  echo "mutable process-wide statics check failed:" >&2
  printf '%s\n' "$statics_err" | sed 's/^/  /' >&2
  exit 1
fi

step "docs: names and links"
scripts/check-docs.sh

step "rustfmt"
cargo fmt --all --check

step "clippy (warnings are errors)"
cargo clippy --workspace --all-targets ${cargo_quiet[@]+"${cargo_quiet[@]}"} "$@" -- -D warnings

case "$mode" in
  fast)
    step "unit tests"
    cargo test --workspace --lib ${cargo_quiet[@]+"${cargo_quiet[@]}"} "$@"
    ;;
  full)
    step "unit tests"
    cargo test --workspace --lib --examples --benches ${cargo_quiet[@]+"${cargo_quiet[@]}"} "$@"
    step "dev-tools"
    dev_tools=(-p vidcut-media -p vidcut-ai -p vidcut-export -p vidcut-engine --features vidcut-media/dev-tools,vidcut-engine/dev-tools)
    cargo clippy "${dev_tools[@]}" --all-targets ${cargo_quiet[@]+"${cargo_quiet[@]}"} "$@" -- -D warnings
    cargo clippy -p vidcut --example gui_speed --features profile ${cargo_quiet[@]+"${cargo_quiet[@]}"} "$@" -- -D warnings
    cargo test "${dev_tools[@]}" --lib --examples ${cargo_quiet[@]+"${cargo_quiet[@]}"} "$@"
    step "doc tests"
    cargo test --workspace --doc ${cargo_quiet[@]+"${cargo_quiet[@]}"} "$@"
    ;;
  *)
    echo "usage: $0 [fast|full] [cargo flags...]" >&2
    exit 2
    ;;
esac

printf '\n\033[1;32mcheck (%s): OK\033[0m\n' "$mode"
