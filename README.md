# Gnome Paint

A layered image editor for GNOME in the spirit of Paint.NET, written in Rust
with GTK 4 and libadwaita.

## Features

- **Selections:** rectangle, ellipse, lasso and magic wand; replace, add,
  subtract, intersect or invert (Ctrl adds, Alt subtracts). Painting, filling,
  adjustments and effects stay inside the selection. Invert, erase, fill, crop
  to it.
- **Clipboard:** cut, copy and paste, also with other programs, into the
  layer, a new layer or a new picture. Offers to expand the canvas.
- **Moving:** selected pixels (Ctrl leaves a copy) or only the selection, by
  dragging or with the arrow keys (Ctrl: ten pixels).
- **Tools:** brush, pencil, eraser, clone stamp (Ctrl+click sets the source),
  recolor (Ctrl+click picks the colours), line, rectangle, rounded rectangle,
  ellipse (outline, fill or both), antialiased if you like, paint bucket with
  tolerance, gradient (five types, colours or transparency), colour picker.
  Left button paints with the primary colour, right button with the secondary.
- **Text:** click and type, in any font, size and alignment. Until Escape or
  another change ends it, text can be edited, restyled, and moved by its handle
  or the right button.
- **Handles:** bend a new line into a curve (right button: Bézier), or change a
  new gradient. Enter finishes it, Escape takes it back.
- **Shift** while dragging makes squares and circles, and turns lines and
  gradients in steps of 15°.
- **Layers:** add, delete, duplicate, move up and down, merge down, flatten;
  per-layer visibility and opacity.
- **Image:** resize (four qualities), canvas size, rotate 90° or 180°,
  flip horizontally and vertically, invert colours, black and white.
- **Effects:** gaussian, motion, radial and zoom blur, unfocus, median and
  sharpen, with a live preview.
- **History:** undo and redo for every change (30 steps).
- **Files:** opens anything GDK can read (PNG, JPEG, TIFF, …); saves PNG,
  atomically, merging the layers. Asks before discarding unsaved changes.
- **View:** zoom from 12.5% to 3200%, transparency checkerboard.

## Keyboard shortcuts

| Keys | Action |
|---|---|
| Ctrl+N / Ctrl+O / Ctrl+S / Ctrl+Shift+S | New, Open, Save, Save As |
| Ctrl+Z / Ctrl+Y (Ctrl+Shift+Z) | Undo / Redo |
| Ctrl+X / Ctrl+C / Ctrl+V | Cut / copy / paste |
| Ctrl+Shift+V / Ctrl+Alt+V | Paste into a new layer / new picture |
| Ctrl+A / Ctrl+D / Ctrl+I | Select all / deselect / invert selection |
| Delete / Backspace | Erase / fill the selection |
| Ctrl+Shift+X | Crop to selection |
| Ctrl+Plus / Ctrl+Minus / Ctrl+0 | Zoom in / out / 100% |
| Ctrl+R / Ctrl+Shift+R | Resize / canvas size |
| Ctrl+H / Ctrl+G / Ctrl+J | Rotate clockwise / counter-clockwise / 180° |
| Ctrl+Shift+I / Ctrl+Shift+G | Invert colours / Black and white |
| Ctrl+Shift+N / Ctrl+Shift+D / Ctrl+M / Ctrl+Shift+F | New layer, Duplicate, Merge down, Flatten |
| Ctrl+W / Ctrl+Q | Close |

## Development

Everything runs in a podman container (`container/Containerfile`); nothing is
installed on the host.

```sh
./dev.sh test          # fmt, clippy, all tests, and the ≥95% line-coverage gate
./dev.sh quick [args]  # cargo test without coverage (fast red/green loop)
./dev.sh mutants       # mutation testing (cargo-mutants); --diff for changes since HEAD
./dev.sh check         # test + mutants --diff: run before every commit
./dev.sh run           # run the app on your desktop (throwaway home folder)
./dev.sh install       # build and install natively in ~/.local
./dev.sh uninstall     # remove it from ~/.local again
```

Work test-first: write the failing test, then the code.

| Crate | What | Tests |
|---|---|---|
| `crates/gnome-paint-core` | Colours, images, layers, undo history, painting tools, rasterising, zoom | Unit tests |
| `crates/gnome-paint` | GTK 4 / libadwaita widgets and file I/O, kept thin | Headless UI tests (`tests/ui.rs`) under Weston |

## License

GPL-2.0-only. See [LICENSE](LICENSE).

The blend modes, several adjustments, effects, gradients, recoloring, how
selections combine and move, and how pictures are resized are translated from
Paint.NET 3.36, which is under the MIT License: see
[LICENSES/Paint.NET.txt](LICENSES/Paint.NET.txt).
