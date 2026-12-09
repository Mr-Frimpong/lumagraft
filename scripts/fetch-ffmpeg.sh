#!/usr/bin/env bash
# Puts LGPL ffmpeg + ffprobe for this platform into app/src-tauri/resources/bin,
# with the licence and where the source comes from (LGPL requires offering it).
#   macOS:          built here from the FFmpeg release tarball (no GPL parts, no network protocols)
#   Windows, Linux: BtbN/FFmpeg-Builds LGPL release builds
# Used by .github/workflows/build.yml. Needs the internet; the app it feeds does not.
set -euo pipefail
FFMPEG_VERSION="${FFMPEG_VERSION:-8.0.1}"
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$root/app/src-tauri/resources/bin"
work="${RUNNER_TEMP:-/tmp}/ffmpeg-work"
mkdir -p "$out" "$work"

case "$(uname -s)" in
  Darwin)
    cache="${FFMPEG_CACHE:-$work/cache}"
    if [ ! -x "$cache/ffmpeg" ] || [ ! -x "$cache/ffprobe" ]; then
      cd "$work"
      curl -fsSL -o ffmpeg.tar.xz "https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VERSION}.tar.xz"
      tar xf ffmpeg.tar.xz
      cd "ffmpeg-${FFMPEG_VERSION}"
      export MACOSX_DEPLOYMENT_TARGET=11.0
      # --disable-autodetect keeps Homebrew libraries out; zlib (PNG/TIFF stills)
      # and VideoToolbox come from macOS itself. No --enable-gpl, no network.
      ./configure --prefix="$work/prefix" --disable-doc --disable-ffplay --disable-debug \
        --disable-network --disable-autodetect --enable-zlib --enable-videotoolbox \
        --enable-static --disable-shared --extra-cflags="-mmacosx-version-min=11.0" \
        --extra-ldflags="-mmacosx-version-min=11.0"
      make -j"$(sysctl -n hw.ncpu)"
      mkdir -p "$cache"
      cp ffmpeg ffprobe "$cache/"
      cp COPYING.LGPLv2.1 "$cache/FFMPEG-LICENSE.txt"
    fi
    cp "$cache/ffmpeg" "$cache/ffprobe" "$cache/FFMPEG-LICENSE.txt" "$out/"
    source_url="https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VERSION}.tar.xz"
    if otool -L "$out/ffmpeg" | grep -E "/opt/homebrew|/usr/local/"; then
      echo "ffmpeg links to a Homebrew library; it would not run on other Macs" >&2; exit 1
    fi
    ;;
  MINGW*|MSYS*|CYGWIN*|Linux)
    case "$(uname -s)" in Linux) plat=linux64; ext=tar.xz;; *) plat=win64; ext=zip;; esac
    cd "$work"
    gh release download latest -R BtbN/FFmpeg-Builds --clobber -p "ffmpeg-n*-latest-${plat}-lgpl-*.${ext}"
    pkg="$(ls ffmpeg-n*-latest-${plat}-lgpl-*.${ext} | grep -v shared | sort -V | tail -1)"
    echo "using $pkg"
    if [ "$ext" = zip ]; then unzip -q -o "$pkg"; else tar xf "$pkg"; fi
    dir="${pkg%.${ext}}"
    if [ "$ext" = zip ]; then cp "$dir/bin/ffmpeg.exe" "$dir/bin/ffprobe.exe" "$out/"; else cp "$dir/bin/ffmpeg" "$dir/bin/ffprobe" "$out/"; fi
    cp "$dir/LICENSE.txt" "$out/FFMPEG-LICENSE.txt"
    source_url="https://github.com/BtbN/FFmpeg-Builds (release 'latest', $pkg); FFmpeg source: https://ffmpeg.org/download.html"
    ;;
  *) echo "unsupported system $(uname -s)" >&2; exit 1;;
esac

"$out/ffprobe" -hide_banner -version | head -1
if "$out/ffmpeg" -hide_banner -buildconf | grep -q -- "--enable-gpl"; then
  echo "this ffmpeg is a GPL build; Lumagraft ships LGPL builds only" >&2; exit 1
fi
cat > "$out/FFMPEG-SOURCE.txt" <<TXT
Lumagraft includes the ffmpeg and ffprobe programs from the FFmpeg project,
licensed under the GNU Lesser General Public License 2.1 or later (see
FFMPEG-LICENSE.txt). They are separate programs that Lumagraft runs; you may
replace them with your own build of FFmpeg.

Build used: $("$out/ffmpeg" -hide_banner -version | head -1)
Source: $source_url
TXT
echo "bundled ffmpeg ready in $out"
