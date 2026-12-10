#!/usr/bin/env bash
# Convert the pinned Ioskeley Mono Term Nerd Font Mono release to woff2 in assets/fonts/.
# Verify archive and license hashes, extract only regular files into a temp directory,
# deduplicate Nerd Font PUA icons into symbols.woff2, and strip unused programming ligatures.
# Run fontTools via uvx, or set PYFTSUBSET to an installed executable.
set -euo pipefail

FONT_TAG="v2.2.0"
ARCHIVE="IoskeleyMono-Term-NerdFont.zip"
ARCHIVE_SHA256="25c601b1a561f73cbb0366931148861451a972463718d25e76bf869fd3d54754"
ARCHIVE_URL="https://github.com/ahatem/IoskeleyMono/releases/download/${FONT_TAG}/${ARCHIVE}"

IOSKELEY_LICENSE_SHA256="1084285bd2bddf706d566e11a92fcbae2706da4a8eafac49ed34c871d01fb7fe"
IOSKELEY_LICENSE_URL="https://raw.githubusercontent.com/ahatem/IoskeleyMono/${FONT_TAG}/LICENSE"

NF_TAG="v3.5.0"
NF_LICENSE_SHA256="1f6ad4edae6479aaace3112ede5279a23284ae54b2a34db66357aef5f64df160"
NF_LICENSE_URL="https://raw.githubusercontent.com/ryanoasis/nerd-fonts/${NF_TAG}/LICENSE"

FONTTOOLS_SPEC="fonttools[woff]==4.66.1"
# Pin the brotli encoder for reproducible woff2 output.
BROTLI_SPEC="brotli==1.2.0"

PREFIX="Normal/IoskeleyMonoTermNerdFontMono"
TEXT_UNICODES="U+0000-DFFF,U+F900-EFFFF"
PUA_UNICODES="U+E000-F8FF,U+F0000-FFFFD"

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
dest="$root/assets/fonts"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
dl="$tmp/download"
ex="$tmp/extract"
mkdir "$dl" "$ex"

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

fetch() { # url sha256 out
  curl -fsSL --proto '=https' --tlsv1.2 --retry 3 -o "$3" "$1"
  local got
  got="$(sha256 "$3")"
  if [[ "$got" != "$2" ]]; then
    echo "sha256 mismatch for $1" >&2
    echo "  expected $2" >&2
    echo "  got      $got" >&2
    exit 1
  fi
}

pyftsubset() {
  if [[ -n "${PYFTSUBSET:-}" ]]; then
    "$PYFTSUBSET" "$@"
  else
    uvx --quiet --from "$FONTTOOLS_SPEC" --with "$BROTLI_SPEC" pyftsubset "$@"
  fi
}

echo "downloading $ARCHIVE_URL"
fetch "$ARCHIVE_URL" "$ARCHIVE_SHA256" "$dl/$ARCHIVE"
fetch "$IOSKELEY_LICENSE_URL" "$IOSKELEY_LICENSE_SHA256" "$dl/LICENSE-IoskeleyMono.txt"
fetch "$NF_LICENSE_URL" "$NF_LICENSE_SHA256" "$dl/LICENSE-NerdFonts.txt"

faces=(
  "Regular:regular"
  "Bold:bold"
  "Italic:italic"
  "BoldItalic:bold-italic"
)
members=()
for spec in "${faces[@]}"; do
  members+=("${PREFIX}-${spec%%:*}.ttf")
done

unzip -q "$dl/$ARCHIVE" "${members[@]}" -d "$ex"
for m in "${members[@]}"; do
  if [[ -L "$ex/$m" || ! -f "$ex/$m" ]]; then
    echo "archive member $m is missing or not a regular file" >&2
    exit 1
  fi
done

mkdir -p "$dest"
rm -f "$dest"/*.woff2 "$dest"/LICENSE*.txt "$dest"/README*.md "$dest"/VERSION

for spec in "${faces[@]}"; do
  src_face="${spec%%:*}"
  out_name="${spec#*:}"
  out="$dest/${out_name}.woff2"
  pyftsubset "$ex/${PREFIX}-${src_face}.ttf" \
    --flavor=woff2 --layout-features='ccmp,mark,mkmk,locl' \
    --unicodes="$TEXT_UNICODES" --drop-tables+=PfEd --output-file="$out"
  printf '  %-20s %8s bytes\n' "$(basename "$out")" "$(wc -c < "$out" | tr -d ' ')"
done

out="$dest/symbols.woff2"
pyftsubset "$ex/${PREFIX}-Regular.ttf" \
  --flavor=woff2 --layout-features='' \
  --unicodes="$PUA_UNICODES" --drop-tables+=PfEd --output-file="$out"
printf '  %-20s %8s bytes\n' "$(basename "$out")" "$(wc -c < "$out" | tr -d ' ')"

{
  cat "$dl/LICENSE-IoskeleyMono.txt"
  printf '\n---\n\nNerd Fonts (%s) icon patcher license:\n\n' "$NF_TAG"
  cat "$dl/LICENSE-NerdFonts.txt"
} > "$dest/LICENSE.txt"

echo "Ioskeley Mono Term NFM ${FONT_TAG} (Nerd Fonts ${NF_TAG}) -> $dest"
