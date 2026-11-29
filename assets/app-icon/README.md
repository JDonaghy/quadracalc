# quadracalc app icon

Original artwork: four grid cells on a full-bleed tile, with the bottom-right
cell picked out as the active cell and a small fill handle at its corner.
Deliberately not modelled on any vendor's spreadsheet logo (no letters, no
"X", no overlapping panels) and distinct from GridCraft's own icon (see
`third_party/gridcraft/`) — this is quadracalc's own identity as a frontend,
not a reskin of the engine it drives.

## Palette

| Colour | Hex | Used for |
|---|---|---|
| Accent blue | `#2f6fb0` | The full-bleed tile |
| Paper | `#f3f6fa` | The three idle cells |
| Active amber | `#e8a33d` | The active cell |
| Ink | `#10243a` | The fill handle |

## Geometry

A 512 × 512 viewBox, clipped to a rounded square with `rx=112` — same
convention as GridCraft's own icon. macOS's `quadracalc-macos-512.png` and
`quadracalc.icns` render from a widened viewBox instead (`-62.136 -62.136
636.272 636.272`) so the artwork sits on Apple's 824/1024 icon grid with a
transparent margin, rather than filling the full tile the way Linux/Windows
icons would.

## Files

| File | Use |
|---|---|
| `quadracalc.svg` | Canonical artwork |
| `quadracalc-1024.png` | 1024 px render of the full tile |
| `quadracalc-macos-512.png` | Runtime Dock/app-switcher icon on macOS (`quadracalc-mac` embeds this via `RunConfig::with_app_icon`) |
| `quadracalc.icns` | macOS bundle icon (`CFBundleIconFile`, for a future `.app` bundle/packaging step) |
| `quadracalc.ico` | Multi-size (16/24/32/48/64/256) Windows icon. `quadracalc-win` embeds this via `RunConfig::with_app_icon` (`WM_SETICON`) |
| `LICENSE.txt` | MIT OR Apache-2.0, same as the rest of this repository |

Linux uses a freedesktop `hicolor` icon theme set instead of a single file —
see `../icons/hicolor/` below. `quadracalc-gtk` points at it by name via
`RunConfig::with_icon_name("io.github.jdonaghy.quadracalc")`; GTK's own
icon-theme lookup only finds it once the `hicolor` tree is installed under an
`XDG_DATA_DIRS` icons path (e.g. packaged to
`/usr/share/icons/hicolor/...` or `~/.local/share/icons/hicolor/...`) — this
repo has no packaging step yet, so a plain `cargo run -p quadracalc-gtk`
still falls back to GTK's generic window icon until that install step
exists.

## Regenerate (macOS artwork)

Edit `quadracalc.svg`, then re-render with `rsvg-convert` (`brew install
librsvg`) and, for the `.icns`, macOS's own `iconutil`:

```sh
DIR=assets/app-icon
SVG="$DIR/quadracalc.svg"
MAC=$(mktemp)
sed 's/viewBox="0 0 512 512"/viewBox="-62.136 -62.136 636.272 636.272"/' "$SVG" > "$MAC"

rsvg-convert -w 1024 -h 1024 "$SVG" -o "$DIR/quadracalc-1024.png"
rsvg-convert -w 512 -h 512 "$MAC" -o "$DIR/quadracalc-macos-512.png"

SET=$(mktemp -d)/quadracalc.iconset
mkdir -p "$SET"
for s in 16 32 128 256 512; do
  rsvg-convert -w "$s" -h "$s" "$MAC" -o "$SET/icon_${s}x${s}.png"
  rsvg-convert -w $((s * 2)) -h $((s * 2)) "$MAC" -o "$SET/icon_${s}x${s}@2x.png"
done
iconutil -c icns -o "$DIR/quadracalc.icns" "$SET"
```

## Regenerate (Windows `.ico` + Linux hicolor set)

These two render straight from the unmodified `quadracalc.svg` viewBox (no
widened margin — the full tile, like GridCraft's own icon), so there's no
macOS-only `sed` step. Rendered with
[`resvg`](https://github.com/linebender/resvg) (`cargo install resvg
--locked`) rather than `rsvg-convert`, since it's a single cross-platform
binary with no system `librsvg` dependency — either renderer reproduces the
same flat-colour, no-antialiasing-sensitive artwork, but only one needs to be
documented and `resvg` is the one installable on every platform this repo
targets. `.ico` packing uses Pillow (`pip install pillow`), already a common
dev dependency; it embeds each independently-rendered PNG verbatim via
`append_images` with no further resampling, matching the `.iconset`
per-size-render convention above.

```sh
DIR=assets/app-icon
SVG="$DIR/quadracalc.svg"

# Linux hicolor set — one PNG per size, plus the SVG itself for the
# scalable entry.
for s in 48 64 512; do
  resvg -w "$s" -h "$s" "$SVG" \
    "assets/icons/hicolor/${s}x${s}/apps/io.github.jdonaghy.quadracalc.png"
done
cp "$SVG" assets/icons/hicolor/scalable/apps/io.github.jdonaghy.quadracalc.svg

# Windows .ico — render each size independently, then pack without
# resampling.
ICO_TMP=$(mktemp -d)
for s in 16 24 32 48 64 256; do
  resvg -w "$s" -h "$s" "$SVG" "$ICO_TMP/icon_${s}.png"
done
python3 - "$ICO_TMP" "$DIR/quadracalc.ico" <<'EOF'
import sys
from PIL import Image

tmp, out = sys.argv[1], sys.argv[2]
sizes = [16, 24, 32, 48, 64, 256]
imgs = {s: Image.open(f"{tmp}/icon_{s}.png") for s in sizes}
base = imgs[256]
others = [imgs[s] for s in sizes if s != 256]
base.save(out, format="ICO", sizes=[(s, s) for s in sizes], append_images=others)
EOF
```
