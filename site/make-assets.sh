#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Regenerates the site's committed media from their sources, so the site build needs no tools.
#   site/assets/screens/*.png      -> site/assets/screens/*.webp   (cwebp)
#   out/ui-demo/quick-search-*-en.webm -> site/assets/demo-{light,dark}.mp4 (ffmpeg, H.264 plays everywhere)
# Record the demos first: pnpm ui:demo light en && pnpm ui:demo dark en
set -euo pipefail
cd "$(dirname "$0")/.."

for png in site/assets/screens/*.png; do
  crop=()
  # The Privacy pane is one card on an empty window, so crop to the card.
  case "$png" in *settings-privacy-*) crop=(-crop 0 0 1360 560) ;; esac
  cwebp -quiet -q 82 ${crop[@]+"${crop[@]}"} "$png" -o "${png%.png}.webp"
done

for theme in light dark; do
  src="out/ui-demo/quick-search-$theme-en.webm"
  [ -f "$src" ] || { echo "make-assets: $src missing; run pnpm ui:demo $theme en" >&2; exit 1; }
  # shortcut: a fixed cut of the blank page load (0.5 to 1.2 s when measured); measure again if the harness loads slower.
  ffmpeg -v error -y -ss 1.3 -i "$src" -an -c:v libx264 -preset slow -crf 24 -pix_fmt yuv420p \
    -movflags +faststart "site/assets/demo-$theme.mp4"
done
ls -l site/assets/demo-*.mp4 site/assets/screens/*.webp
