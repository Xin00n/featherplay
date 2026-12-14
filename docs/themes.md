# Themes

Settings › Window › Theme sets every colour in the window: the page, the sidebar, the player
bar, cards, menus, text and the accent. The row shows the theme in use; clicking anywhere on
the row opens the gallery. Each theme brings its own light or dark, so Appearance (the row above it) applies
only to the Default theme, and says so while another is on.

Built in and your own themes are by [babaruh](https://github.com/babaruh)
([#28](https://github.com/candygoogy/featherplay/pull/28)).

## Built in

| Theme | Light or dark | Accent |
|---|---|---|
| Default | As Appearance | From the cover |
| Catppuccin Mocha | Dark | Mauve |
| Catppuccin Latte | Light | Mauve |
| Dracula | Dark | Purple |
| Nord | Dark | Frost |
| Gruvbox Dark | Dark | Orange |
| Gruvbox Light | Light | Orange |

The colours are each theme's published palette, mapped onto the window's surfaces as the
Default's greys are. A few move, each noted in `apps/featherplay/src/palettes.rs`: to keep
every text level and the accent at WCAG AA contrast (4.5:1) on every surface, and to keep
the three text levels and the surfaces apart (Mocha's cards a step below Surface 0, Nord's
second and third text levels, Gruvbox Light's third). A settings file that names Catppuccin
Macchiato or Frappé, which test builds had, reads as Mocha.

Picking a theme from the Default makes the accent **From the theme**, the theme's own.
Settings › Window › Accent can still take the cover's colour or a fixed one under a theme.
Your own accent choice is kept either way: back on the Default, it shows again. While a theme
is on:

- The song's cover still leads: the player bar while a song plays, Now playing and Home's
  card show the cover's colours, toned toward the theme's page.
- The popups (the mini player, quick search, desktop lyrics) and the title bar follow it,
  and Frosted glass is the theme's surfaces at the Default's alphas. With the theme's own
  accent, its tint on the player bar's glass is 40 % of the cover's, so a constant accent
  (Gruvbox's orange) doesn't turn the bar its colour.
- Mica and Mica Alt are off (Background is disabled while a theme is on, keeping your choice
  for the Default theme): themes draw their own colours.

## Your own

**Open themes folder**, at the gallery's foot, opens the folder (`themes` in featherplay's
settings folder), making it with an `example.toml` the first time:

| System | Folder |
|---|---|
| Windows | `%APPDATA%\featherplay\themes` |
| Linux | `~/.config/featherplay/themes` (or `$XDG_CONFIG_HOME/featherplay/themes`) |
| macOS | `~/Library/Application Support/featherplay/themes` |

With `FEATHERPLAY_HOME` set, it's `config/themes` in that folder. Each `.toml` file in it is
one theme, a card after the built-in ones.

```toml
name = "Pink Mocha"
extends = "catppuccin-mocha"
accent = "#F5C2E7"
```

- `extends` starts from a theme: `catppuccin-mocha`, `catppuccin-latte`, `dracula`, `nord`,
  `gruvbox-dark`, `gruvbox-light`, `default-dark` or `default-light`. Then set only what you
  want to change.
- Without `extends`, give every colour below and `dark = true` or `false`.
- `name` is what the card says; without it, the file's name.

The colours, as `"#RRGGBB"` or `"#RGB"` (`-` or `_` in the names):

| Key | What |
|---|---|
| `ground` | The page |
| `sidebar` | The sidebar |
| `bar` | The player bar and the panels |
| `card`, `menu`, `toast` | Raised cards, menus, and the toast at the bottom |
| `field` | The search field and other inputs |
| `cover-empty` | A cover that's loading or has no art |
| `text1`, `text2`, `text3` | Text, from the most to the least prominent |
| `solid`, `on-solid` | The filled button (Play, the picked chip) and its text |
| `ink` | Hover, pressed and selected, as a faint tint |
| `accent` | Progress, the playing marks, focus |
| `error`, `ok` | Something wrong, something working |

Settings looks at the folder again when it opens, shortly after the window comes back from
the tray or the taskbar, and on **Reload** (shown once the folder holds a file); it reads the
files again only when one was added, removed or changed. Only regular files of up to 64 KB
are read; a longer name, key or value is cut short where Settings repeats it.

### The floors

A theme should keep, at 4.5:1 or more (WCAG AA):

- `text1`, `text2` and `text3` on `ground`, `sidebar`, `bar`, `card`, `menu`, `toast` and
  `field`;
- `accent` on `ground`, `sidebar`, `bar`, `card` and `menu`;
- `on-solid` on `solid`, and `error` on `toast`.

The built-in themes all do (a test holds them to it). A file that misses one is still used;
the gallery's foot says it's hard to read in places, and its **Why?** lists each miss with
its ratio. A file that can't be used at all (not TOML, an unknown key, a colour it can't
read, one missing without `extends`) is no card: the foot names it, and **Why?** says
everything wrong with it at once.
