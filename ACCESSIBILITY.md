# Accessibility

Kael should be usable by anyone who can use a terminal, including people who use
a screen reader, the keyboard alone, high contrast, or reduced motion. When something stands in
your way, that is a bug, and we want to hear about it.

## What Kael does today

- **Meaning never relies on colour alone.** Every state has a mark as well as a colour: `→` step,
  `⇉` delegated, `●` working, `▶` worker running, `◆` ready or needs you, `✓` done, `✗` failed,
  `■` limit or stopped.
- **Colour can be turned off or fixed.** `NO_COLOR=1` or `--no-color` turns colour off;
  `KAEL_THEME=mono` draws without colour; `KAEL_THEME=light` or `dark` picks a palette instead of
  guessing from the terminal.
- **Motion can be turned off.** `KAEL_REDUCED_MOTION=1` (or `REDUCE_MOTION=1`) keeps the screen
  still: no animated meter, blink or eased scroll.
- **Screen readers.** `KAEL_INLINE=1` keeps the conversation in the terminal's own scrollback,
  with no side panel, which screen readers follow more easily. `KAEL_CLASSIC_UI` gives a plain
  line-by-line interface. On a `TERM=dumb` terminal the screens fall back to plain lines.
- **Keyboard only.** Everything is reached from the keyboard; `KAEL_VIM=1` adds vim keys to the
  input box. See [docs/shortcuts.md](docs/shortcuts.md).
- **Clean output under pipes.** With `-p`, a pipe, `--no-color` or `NO_COLOR`, output carries no
  escape bytes, so other tools and readers get plain text.

All of these are listed in [docs/configuration.md](docs/configuration.md).

## Known limitations

- The full-screen terminal interface draws a side panel and live meters that a screen reader may
  read out of order; `KAEL_INLINE=1` avoids this.

## Supported environments

Kael runs on Linux, macOS and Windows; see [docs/platforms.md](docs/platforms.md). The terminal app
works in any terminal that handles UTF-8; the state marks above need a font that has them.

## Reporting a barrier

Open an issue with the **accessibility** label, or use the bug report form and say it is an
accessibility problem. Tell us what you were trying to do, what got in the way, and the assistive
technology, terminal or operating system you use. Barriers are treated as bugs, not feature
requests.
