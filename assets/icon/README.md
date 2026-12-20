# Kael icon

A K on a 3×3 dot grid. The six dots that draw the K are filled in ink (`#F2EFE8`), and the other three are
rings in faint (`#8A8478`), on the dark background (`#151517`). Colours are from `docs/design/terminal.md`.

Small sizes are redrawn, not scaled down, so every dot lands on whole pixels:

| PNG                          | Source                                                                |
| ---------------------------- | --------------------------------------------------------------------- |
| `png/256.png`, `png/128.png` | `kael-icon.svg`                                                       |
| `png/64.png`                 | `kael-icon-32.svg` at 2×                                              |
| `png/48.png`                 | `kael-icon-48.svg`                                                    |
| `png/32.png`                 | `kael-icon-32.svg`                                                    |
| `png/16.png`                 | `kael-icon-16.svg` (2px squares, no rings: there is no room for them) |

`kael-mark.svg` is the K alone in `currentColor` on a transparent background, for sidebars and trays.

`kael.ico` holds all six PNGs (PNG-compressed entries, Windows Vista and later). The Windows installer
shows it in Installed apps (`packaging/windows/kael.wxs`). Rebuild it after changing a PNG, as it is
only the PNGs packed together with a 6-byte header and a 16-byte entry per size.

To re-render a size: `rsvg-convert -w 48 -h 48 kael-icon-48.svg -o png/48.png`.
