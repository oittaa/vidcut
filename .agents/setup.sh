#!/usr/bin/env bash
set -euo pipefail

if ! command -v apt-get >/dev/null 2>&1; then
  echo "apt-get is required for this Linux environment setup script" >&2
  exit 1
fi

run_apt_get() {
  if [ "$(id -u)" -eq 0 ]; then
    DEBIAN_FRONTEND=noninteractive apt-get "$@"
  else
    sudo DEBIAN_FRONTEND=noninteractive apt-get "$@"
  fi
}

ensure_bashrc_line() {
  local line=$1
  grep -qxF "$line" "$HOME/.bashrc" || printf '%s\n' "$line" >> "$HOME/.bashrc"
}

run_apt_get update
run_apt_get install -y --no-install-recommends \
  libasound2-dev \
  libclang-dev \
  pkg-config \
  build-essential \
  xz-utils \
  curl \
  ca-certificates \
  libxkbcommon-dev \
  libxkbcommon-x11-0 \
  libwayland-dev \
  libx11-dev \
  libxcb1-dev \
  libxcb-render0-dev \
  libxcb-shape0-dev \
  libxcb-xfixes0-dev \
  libvulkan1 \
  mesa-vulkan-drivers

touch "$HOME/.bashrc"
sed -i '/case \$- in/,/esac/d' "$HOME/.bashrc"
mkdir -p "$HOME/.local/bin"

if [ -d "$HOME/.cargo/bin" ]; then
  case ":$PATH:" in
    *":$HOME/.cargo/bin:"*) ;;
    *) export PATH="$HOME/.cargo/bin:$PATH" ;;
  esac
fi

if ! command -v rustup >/dev/null 2>&1; then
  if apt-cache show rustup >/dev/null 2>&1; then
    run_apt_get install -y --no-install-recommends rustup
  else
    curl -fsSL https://sh.rustup.rs | sh -s -- -y --default-toolchain none --profile minimal
    export PATH="$HOME/.cargo/bin:$PATH"
    ensure_bashrc_line 'export PATH="$HOME/.cargo/bin:$PATH"'
  fi
fi

if [ -d "$HOME/.local/ffmpeg/lib/pkgconfig" ]; then
  export PATH="$HOME/.local/ffmpeg/bin:$HOME/.local/bin:$PATH"
  export PKG_CONFIG_PATH="$HOME/.local/ffmpeg/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
  export LD_LIBRARY_PATH="$HOME/.local/ffmpeg/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
fi

if ! pkg-config --atleast-version=62 libavcodec 2>/dev/null; then
  cand=$(apt-cache policy libavcodec-dev 2>/dev/null | awk '/Candidate:/ { print $2; exit }')
  upstream=${cand#*:}
  major=${upstream%%.*}
  if [[ "$major" =~ ^[0-9]+$ ]] && [ "$major" -ge 8 ]; then
    run_apt_get install -y --no-install-recommends \
      libavcodec-dev \
      libavformat-dev \
      libavfilter-dev \
      libavutil-dev \
      libswscale-dev \
      libswresample-dev \
      libavdevice-dev
  else
    case "$(uname -m)" in
      x86_64) arch="linux64" ;;
      aarch64 | arm64) arch="linuxarm64" ;;
      *)
        echo "unsupported architecture for prebuilt FFmpeg: $(uname -m)" >&2
        exit 1
        ;;
    esac
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    tag=$(curl -fsSLI --retry 3 -o /dev/null -w '%{url_effective}' https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/latest)
    base="https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/${tag##*/}"
    curl -fsSL --retry 3 -o "$tmp/checksums.sha256" "$base/checksums.sha256"
    tarball=$(grep -oE "ffmpeg-n(8|9)\\.[0-9][^ ]*-${arch}-gpl-shared-[0-9.]+\\.tar\\.xz" "$tmp/checksums.sha256" | sort -V | tail -1)
    test -n "$tarball"
    curl -fsSL --retry 3 -o "$tmp/$tarball" "$base/$tarball"
    (cd "$tmp" && grep "  ${tarball}\$" checksums.sha256 | sha256sum -c -)
    mkdir -p "$tmp/extract"
    tar -xf "$tmp/$tarball" -C "$tmp/extract"
    extracted=$(find "$tmp/extract" -mindepth 1 -maxdepth 1 -type d | head -1)
    test -d "$extracted/lib/pkgconfig"
    rm -rf "$HOME/.local/ffmpeg"
    mv "$extracted" "$HOME/.local/ffmpeg"
    export PATH="$HOME/.local/ffmpeg/bin:$HOME/.local/bin:$PATH"
    export PKG_CONFIG_PATH="$HOME/.local/ffmpeg/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
    export LD_LIBRARY_PATH="$HOME/.local/ffmpeg/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  fi
fi

if [ -d "$HOME/.local/ffmpeg/lib/pkgconfig" ]; then
  ensure_bashrc_line 'export PATH="$HOME/.local/ffmpeg/bin:$HOME/.local/bin:$PATH"'
  ensure_bashrc_line 'export PKG_CONFIG_PATH="$HOME/.local/ffmpeg/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"'
  ensure_bashrc_line 'export LD_LIBRARY_PATH="$HOME/.local/ffmpeg/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"'
else
  ensure_bashrc_line 'export PATH="$HOME/.local/bin:$PATH"'
fi

ensure_bashrc_line 'export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"'
export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"

pkg-config --atleast-version=62 libavcodec
rustup show active-toolchain || rustup toolchain install
cargo fetch --locked
git config core.hooksPath .githooks
