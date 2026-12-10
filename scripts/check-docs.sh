#!/usr/bin/env bash
# Checks Markdown files against the repository:
#   - no file has the conflict marks a merge leaves
#   - every relative link in a Markdown file points at a file that exists,
#     and its #anchor at a heading of that file
#   - every Markdown file uses short sentences (25 words max) and lines (300 chars max)
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

comm -23 <(git ls-files -co --exclude-standard | sort -u) <(git ls-files -d | sort -u) > "$tmp/files"
awk -F/ '{ p = ""; for (i = 1; i < NF; i++) { p = p (i > 1 ? "/" : "") $i; print p } print }' \
  "$tmp/files" | sort -u > "$tmp/paths"
grep '\.md$' "$tmp/files" > "$tmp/docs" || true

# GitHub's heading anchors: lowercase, punctuation dropped, spaces to hyphens,
# repeats numbered.
xargs awk '
  FNR == 1 { fence = 0; split("", seen) }
  /^ *(```|~~~)/ { fence = !fence; next }
  fence { next }
  /^#+ / {
    s = $0; sub(/^#+ +/, "", s); sub(/ +#+ *$/, "", s)
    s = tolower(s); gsub(/[^a-z0-9 _-]/, "", s); gsub(/ /, "-", s)
    if (s in seen) { n = seen[s]; seen[s] = n + 1; s = s "-" n } else seen[s] = 1
    print FILENAME "#" s
  }
' < "$tmp/docs" > "$tmp/anchors"

status=0

if git grep -n -I -E '^(<<<<<<<|>>>>>>>)( |$)|^=======$' -- . ; then
  echo "conflict marks left by a merge (above)"
  status=1
fi

xargs awk -v paths="$tmp/paths" -v anchors="$tmp/anchors" '
  function norm(p,   n, parts, out, i, k, r) {
    n = split(p, parts, "/"); k = 0
    for (i = 1; i <= n; i++) {
      if (parts[i] == "" || parts[i] == ".") continue
      if (parts[i] == "..") { if (k == 0) return "../"; k-- } else out[++k] = parts[i]
    }
    r = ""
    for (i = 1; i <= k; i++) r = r (i > 1 ? "/" : "") out[i]
    return r
  }
  BEGIN {
    while ((getline l < paths) > 0) path[l] = 1
    while ((getline l < anchors) > 0) anchor[l] = 1
  }
  FNR == 1 { fence = 0; dir = FILENAME; if (!sub(/\/[^\/]*$/, "", dir)) dir = "" }
  /^ *(```|~~~)/ { fence = !fence; next }
  fence { next }
  {
    line = $0
    gsub(/`[^`]*`/, "", line)
    while (match(line, /\]\([^)]*\)/)) {
      t = substr(line, RSTART + 2, RLENGTH - 3)
      line = substr(line, RSTART + RLENGTH)
      sub(/ +".*"$/, "", t)
      if (t ~ /^[a-z]+:/) continue
      a = ""
      if (index(t, "#")) { a = tolower(substr(t, index(t, "#") + 1)); t = substr(t, 1, index(t, "#") - 1) }
      f = (t == "") ? FILENAME : norm((dir == "" ? "" : dir "/") t)
      if (!(f in path)) { printf "%s:%d: link to a missing file: %s\n", FILENAME, FNR, t; bad = 1; continue }
      if (a != "" && f ~ /\.md$/ && !((f "#" a) in anchor)) {
        printf "%s:%d: link to a missing heading: %s#%s\n", FILENAME, FNR, t, a; bad = 1
      }
    }
  }
  END { exit bad }
' < "$tmp/docs" || status=1

# Plain style: a sentence has 25 words at most and a line 300 characters,
# outside code blocks and without link targets.
while IFS= read -r f; do
  awk '
    FNR == 1 { fence = 0 }
    /^ *(```|~~~)/ { fence = !fence; next }
    fence { next }
    {
      line = $0
      gsub(/\]\([^)]*\)/, "]", line)
      if (length(line) > 300) {
        printf "%s:%d: a line of %d characters (300 at most)\n", FILENAME, FNR, length(line); bad = 1
      }
      gsub(/`[^`]*`/, "x", line)
      gsub(/[|]/, ".", line)
      n = split(line, sentences, /[.!?;][*_)"]*( |$)/)
      for (i = 1; i <= n; i++) {
        w = split(sentences[i], words, /[ \t]+/)
        k = 0
        for (j = 1; j <= w; j++) if (words[j] ~ /[A-Za-z0-9]/) k++
        if (k > 25) {
          printf "%s:%d: a sentence of %d words (25 at most)\n", FILENAME, FNR, k; bad = 1
          break
        }
      }
    }
    END { exit bad }
  ' "$f" || status=1
done < "$tmp/docs"

exit "$status"
