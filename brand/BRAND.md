# Kepler brand

One mark, drawn twice. Everything else is generated from these two files; nothing is drawn by hand elsewhere.

| File | Use |
| --- | --- |
| `kepler-mark.svg` | The detailed mark: a planet in a lattice with orbit rings and a four-point star. From 192 px up: app tiles, social image, the landing hero. |
| `kepler-mark-small.svg` | The reduced mark: ring, orbit, star and two satellites. Below 192 px: favicons, the interface, the menu bar. The detailed mark is unreadable at 64 px and smaller, which is why this one exists. |

Generated, never edited by hand: `kepler-app-icon.svg`, `kepler-tray.svg`, and the icons listed in `build.py`
(web, landing, desktop, `.ico`, `.icns`).

## Rebuild

```bash
python3 brand/build.py            # write every icon
python3 brand/build.py --check    # fail when a file differs from what the masters produce
# social image and desktop banner (needs playwright-core and a Chromium):
PLAYWRIGHT_CORE=/path/to/playwright-core/index.mjs CHROMIUM=/usr/bin/chromium node brand/render-social.mjs
```

`build.py` needs `rsvg-convert` (librsvg) and no Python packages.

## Colours and type

| Token | Value |
| --- | --- |
| Gradient | `#38bdf8` to `#818cf8` to `#c084fc` |
| Star | `#fef08a` to `#f59e0b` |
| Tile | `#0f131f` |
| Text | Plus Jakarta Sans 700 to 800; code in JetBrains Mono |

## Look of the interface

The interface wears the er0s look: blue night, cream text, amber for what matters, and a light theme on warm paper. The values of the two themes in `commandCenter.css`, `keplerIde.css` and `themes.ts` are written by the er0s look generator: ask for a change there, never by hand. The mark keeps its own gradient and the name is always "Kepler", with "by er0s" next to it at the sign-in.

## Rules

- The interface (`desktop/src/renderer/src/command-center/KeplerBrand.tsx`) draws the reduced mark inline with ids made per instance. It never shows the detailed mark.
- App tiles are rounded squares on `#0f131f`; Apple touch icons and maskable icons are full-bleed squares, because the platform rounds or masks them.
- The menu bar glyph is black on transparent so macOS can use it as a template image.
- Give the mark clear space of one quarter of its height. Do not stretch it, recolour it, or place it on a busy photograph.
- The tagline is the one in the README: "A workspace for engineering with coding agents".
