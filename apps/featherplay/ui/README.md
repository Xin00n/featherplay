# featherplay UI: where things live

Each page has its own `.slint` file and its own Rust module, so work on one page rarely
touches another. The shared files below change only when a page needs something new.

## Files

| File | What it holds | Area |
|---|---|---|
| `app.slint` | `AppWindow`: the frame (sidebar, top bar, content, Up next panel, bottom bar), the page switch, keyboard shortcuts, the exports to Rust | frame (shared) |
| `theme.slint` | `Theme` (colours, interaction states, type, spacing, sizes, durations; dark, light or Windows' mode per the Appearance setting; a colour theme's `ThemePalette` while one is on, `src/palettes.rs`, the overlays its `ink` through `over`) and `Icons` | frame (shared) |
| `parts.slint`, `parts/` | Shared pieces (`parts/{buttons,cards,covers,rows}.slint`, re-exported from `parts.slint`): `TrackRow`, `CardItem`, `Icon`, `Display`, `Body`, `PageTitle`, `ShelfTitle`, `Bands`, `Cover`, `CoverPlay`, `PlayButton`, `PlayingMark`, `HoverIntent` (a song row rested on), `PageIntent` (a card rested on, read ahead by `pages/ahead.rs`), `RowsShown` (which rows of a song list show, for `ShownRows` and `src/prepare.rs`), `IconButton`, `Pill`, `ProgressRail`, `Card`, `Shelf`, `ShelfArrows`, `Rail` (every shelf's sideways move: a sideways scroll or Shift and the wheel, and the arrows), `SongRow`, `TrackListRow`, `Tabs`, `TextLink` (the underlined tertiary action), `ChoiceList` and `ChoiceRow` (several ways to do one thing as rows of one card: icon tile, title, one line, chevron or a "Why?"; the recommended one lit) | frame (shared) |
| `nav.slint` | `PageKind`, `Nav` (the navigation callbacks) and `Frame` (`queue-open`, Now playing's `side-open`, …) | frame (shared) |
| `player.slint` | `Player`: the current track and the transport, for the bar, Now playing and Home's card | frame (shared) |
| `sidebar.slint`, `bottom_bar.slint` | The frame's sidebar (`SidebarData`: Home, Library, Explore, History, Stats when `show-stats` is on, Liked songs, then the library as a list under the Playlists, Albums and Artists chips, pinned entries first; `src/sidebar.rs`, its order in `src/library_list.rs`; the icon rail below 1100 px or by the user's choice, sliding between the two, the rail's names in `SideTip`'s tips; a drawer from the top bar's menu button below 560, and over the forced rail from the sidebar toggle) and bottom bar (below 960 px it gives up groups in turn, the volume to a popup and then to the Up next sheet; the wheel anywhere over it sets the volume, with a small level card above it where it has no slider) | frame |
| `bar_scope.slint` | The player bar's full-bar visualizer (`BarScope`, `BarScopeView`), behind the controls and clipped to the floating bar's rounded shape, eased out at both ends: off, Bars (spectrum left to right from bass to treble, vertical gradient bodies, 2 px hanging peak caps and a bass-reactive floor glow) or Line (phase-locked full-bar waveform as a dual-bloom luminous ribbon with an outer veil, inner halo, crisp core and a lagged mirrored echo, fading out cleanly on pause or silence), swept +28 deg across `Theme.accent` (monochrome silver/slate when `Theme.neutral`), from Settings › Window (`bar_visualizer`); nothing without motion or while immersive mode hides the bar (`BarScope.room`). Drawn as plain rectangles only (no path: one set each frame cost a 64 MB GPU heap at 4K), density-fitted to the bar's width (`BarScope.span`), driven by `src/visualizer.rs` from `featherplay_audio::Scope` at 30 fps while sound plays and the window shows | frame |
| `top_bar.slint` | The top bar above every page but Now playing and Sign in: the sidebar toggle, Back, Forward and the search field (`TopBarData.query`, filled by `src/top_bar.rs` and cleared off search pages) with its right-click menu. On Settings the same field is "Search settings": it filters the page (`src/pages/settings/search.rs`), drops no suggestions, and the music field's text comes back when Settings is left. Below 560 px the menu button left of the field opens the sidebar's drawer | frame |
| `sidebar_toggle.slint` | `SidebarToggle`, the sidebar's toggle (issue #19): a round button before Back and Forward showing a sidebar-panel glyph whose divider follows the fold ease `k`, with its tip under it; placed by `top_bar.slint` | frame |
| `toast.slint` | Toasts: one short line at a time, bottom centre above the bar; `src/toast.rs` shows and closes them | frame (shared) |
| `queue_panel.slint` | The Up next panel (`QueueData`), and in a narrow window the Up next sheet (`Frame.sheet`), whose header also holds Shuffle and Repeat once the bar has given them up. A right-click on a row opens the song menu (`SongMenu.show-queue-item`), whose Play next moves that row (`QueueData.play-next`) | now playing |
| `mini_player.slint` | The tray's mini player (`MiniPlayer`, `MiniData`): its own small window, opened by a left click on the tray icon, compact or expanded to synced lyrics (it mirrors the main window's `LyricsData` only while expanded and open; its lines fade out at the stage's top and bottom, per line, as a fade into a colour can't work over glass). It opens once its window exists (`MiniData.entered`): the chrome settles over `t-menu`, then the lyrics stage rises in over `t-page` 60 ms later. Closed (`MiniData.closing`), its content fades out in place over `t-fast` before `src/mini.rs` hides the window; `src/mini.rs` | tray |
| `desktop_lyrics.slint` | Desktop lyrics (`DesktopLyrics`, `StripData`): a borderless strip, always on top, with the line being sung and the next, its hover controls (size, lock, open, close); its own window while desktop lyrics are on; `src/desktop_lyrics.rs` | lyrics |
| `lyrics_menu.slint` | The lyrics menu, the ⋯ (`LyricsMoreButton`) beside the Lyrics pill while the full lyrics view shows, in the song menu's style (`LyricsMenu`, `LyricsMenuLayer`): text size, timing for this song with Reset, Immersive mode (full screen, with controls that return on pointer movement), Lyrics timed by the word, Lyrics glow and depth, the desktop lyrics' switch and Unlock, "Choose other lyrics…"; that dialog (`LyricsChoose`, `LyricsChooseLayer`: LRCLIB's matches, the one in use marked, a search field), and the confirmation of Settings' "Reset lyrics settings" (`LyricsResetLayer`); `src/lyrics.rs`, `src/lyrics/choose.rs` | lyrics |
| `choice_menu.slint` | Settings' choice menu (`ChoiceMenu`, drawn by `ChoiceMenuLayer` in `app.slint`), from a setting's dropdown (`DropdownRow` in `pages/settings/rows.slint`: the output device, When I close the window, Discord's Time and Status text, Language), in the song menu's style: a check on the pick, a second line under a choice (a device's adapter), Up, Down, Home and End (`ListKeys`, shared with the account picker), Enter picks; the pick goes to the setting's own callback; also the sort orders of a discography and of Library, from the `SortPill` here (Library's pick goes to `library-sort-picked`); `src/pages/settings/sound.rs` splits the device names | menus |
| `quick_search.slint` | The quick search box (`QuickSearch`, `QuickData`, `QuickRow`): its own borderless window over any app, opened by the quick search's global hotkey; the field, the recent picks or the top bar's suggestions (results first, the match bright), the key hints. Its key's Settings row is `pages/settings/quick_key.slint` (`QuickKeyData`, the key-capture field); `src/quick_search.rs`, `src/pages/settings/quick_key.rs` | search |
| `account_menu.slint` | The account menu from the sidebar's account row (`AccountMenu`, `AccountItem`): identities, Switch Google account, Sign out | account |
| `menu_panel.slint` | `MenuPanel`, the card every in-window menu opens in (the song, item, playlist, album, account and lyrics menus, Settings' choice menu, Explore's country list): its edge and shadow, and its motion, the same as Settings' expanders (`ExpanderBody`): it unfolds from what opened it over `t-expand` (`Curves.ease-drawer`), its rows riding the moving edge, clipped, and folds back over `t-fast`; a key closes it at once; with motion off it shows and goes at once, with no fade. The top bar's suggestions (`SuggestionsPanel` in `top_bar.slint`) open with the same motion in their own look | menus |
| `song_menu.slint` | The song menu (`SongMenu`, drawn over everything by `SongMenuLayer` in `app.slint`): Play next, Add to queue, Like or Dislike, Add to playlist, Start radio, then a last group: Save to library or Remove from library (shown only when the song's row gave its library tokens, `SongMenu.library`) and Copy link; `src/song_menu.rs`, `src/saves.rs`, `src/share.rs` | menus |
| `playlist_menu.slint`, `playlist_menu_layer.slint` | The sidebar list's right-click menu (albums and artists get Play, Shuffle, Go to, Pin; playlists also Pin), in the song menu's style: the state (`PlaylistMenu`, `PlaylistKind`, `PlaylistDialog`), then the panel and its Rename and Delete dialogs (Settings' `Dialog`). Split so the sidebar can import the state without an import cycle; `src/playlist_menu.rs` | menus |
| `album_menu.slint` | The album page's ⋯ menu (`AlbumMenu`, `AlbumAction`): Like all songs, Remove likes, Dislike all songs, Remove dislikes, each confirmed in Settings' `Dialog`, in the song menu's style, then Pin and Copy link; `src/album_actions.rs` rates only the songs that need it, one at a time | menus |
| `close_dialog.slint` | The close dialog (`CloseDialog`, `CloseChoice`): what the close button does, asked on close until the user picks; `src/close.rs` | close |
| `sign_in_window.slint` | `SignInWindow`, the sign-in window's slim browser frame: back, reload, the read-only address (padlock for https, the host in full weight, the path dimmed, "Google's page" for Google's sign-in hosts) and the status strip, round the room where the WebView2 page sits as a child window of another thread; `src/pages/sign_in/frame.rs`, the page in `webview.rs`, the address from the webview's `Source` in `address.rs` | account |
| `not_for_me.slint` | `NotForMeButton`, the thumbs-down beside the heart (styled as it) in the bar and on Now playing, with its tooltip: rates Dislike and skips, the toast offers Undo; `src/not_for_me.rs` | frame (shared) |
| `bar_tip.slint` | `BarTip`, the player bar's one tooltip (the name, then the shortcut, after a 500 ms rest; a click hides it until the pointer leaves), placed after its button, above it or `under` it (Now playing's Translate and Romanize), a long hint wrapping at `wrap-at` ("Timed by line"); `SideTip`, the sidebar's one tip card (the rail's names beside it, the toggle's under it, the next one at once while the pointer runs along them); `Tooltips.on`, Settings' "Show tooltips" | frame (shared) |
| `sleep_timer.slint` | The sleep timer (Settings › Playback › Sleep timer, off by default): `SleepButton`, the bar's crescent or its pill with the time left (the bar gives it its room), and `SleepLayer`, its popup, the speed popup's twin; `Sleep`, filled by `src/sleep.rs` (the timer runs in the controller) | frame |
| `list_view.slint` | `ListView`, imported in place of std-widgets' one: the fluent style's ListView and scroll bars as they are, with the bars compiled once instead of into every list (their arrows drawn as paths) | frame (shared) |
| `logo.slint` | `Logo` and `SmallLogo`, the Tri-vane in About, Sign in and the Discord preview, drawn with the paths of `logo/tri-vane*.svg`, so a release build has no SVG renderer; `src/lib.rs` unit tests check they match the drawings | frame (shared) |
| `made_with_slint.slint` | `MadeWithSlint`, std-widgets' `AboutSlint` (the badge Slint's royalty-free licence asks for, at the end of About) with its badge drawn as paths, for the same reason | account |
| `age_note.slint`, `lastfm_note.slint` | One-time informational dialogs for age-restricted sign-in explanations and Last.fm key refusal notices | dialogs |
| `shortcuts.slint` | `Shortcuts`, the window's keyboard shortcuts listed once: Settings' "Keyboard shortcuts" dialog (`ShortcutsDialog`, Ctrl+/) shows them, and `app.slint`'s key handler reports each one it takes (`Shortcuts.used`), so a test checks the two agree | frame (shared) |
| `pages/content.slint` | The page-level pieces the content pages share (Home, Library, album, playlist, artist, search): headers (`HeaderSizes`, `content/header_sizes.slint`: the album and playlist header's sizes, stacked on a narrow page; `CollectionHeader`'s `save` slot, the round `SaveButton` bookmark between Shuffle and ⋯ with the bar's tip, and its `subscribe` slot, the `SubscribePill` after the secondary button, which the artist's banner uses too: tonal, or subscribed a hairline ring with a tick, as wide either way), `SongRows` (Library's Liked and Songs and Search's songs: the list of `SongListRow`s, one component for the three), skeletons, error and empty states, `TopScrim` | content pages |
| `item_menu.slint`, `item_menu_layer.slint` | The menu of a playlist, album or artist wherever one shows (`ItemMenu`, drawn by `ItemMenuLayer` in `app.slint`): a right-click on any card (`Card`), a Shortcuts tile or a chart's artist, or the playlist and artist pages' ⋯. Play, Shuffle, Play next, Add to queue, Pin or Unpin; from Shortcuts also Remove (a suggestion) or Move left and right (a pin). A song's card opens the song menu instead. Split as the playlist menu is, so `Card` can import the state; `src/item_menu.rs` | menus |
| `pages/home.slint`, `pages/home/` | `HomePage`, `HomeData` (`home/data.slint`); the first row (`HomeTop`): the Now playing card (`Band`, `home/hero.slint`: 224 px high, 52 % of the row between 536 and 960 px, `BandSizes.card-w`) and the Shortcuts beside it (`ShortcutGrid`: as high as the card, two rows of 104 px tiles, three of 64 or four of 50, then "N more", whose menu is `home/more_menu.slint`), the Shortcuts under the card below an 800 px page; `ShelfShape`, `Rails` (how each Home rail lays out from what it holds, `src/pages/home.rs::arrange`) and `Shapes` (Explore's shelves) | home |
| `pages/{library,album,playlist,artist,search}.slint` | One page each, with its `…Data` global | content pages |
| `pages/discography.slint`, `pages/discography/` | `DiscographyPage`, `DiscographyData` (`discography/data.slint`): full album or singles & EPs list with sort | content pages |
| `pages/explore.slint` | `ExplorePage` (New releases, Charts with the country picker and the top artists, Moods & genres) and `MoodPage` (a mood's curated playlists), `ExploreData`, `MoodData`; `src/pages/explore.rs` | discovery |
| `pages/history.slint` | `HistoryPage`, `HistoryData`: the songs played lately, under a heading per day; `src/pages/history.rs` | discovery |
| `pages/stats.slint` | `StatsPage`, `StatsData`: local listening stats by week, month, year or all time; `src/pages/stats.rs` | discovery |
| `pages/now_playing.slint` | `NowPlayingPage`, `NowPlayingData`: "Playing from" centred in the stage's header (`QueueData.open-source`: the album or playlist page, or Up next for a radio; `src/queue_panel.rs`), then one block the cover's width: the cover with a glow in the accent, the title (two lines at most) with the song's buttons pinned at the cover's right edge, the artists, and "album · year"; in a short or narrow stage the title steps down a size and the cover gives way first. Below an 800 px stage the lyrics view stacks: the song as a header in the top left, the lines under it; the side panel shows only where the stage keeps `page-min-w` beside it, as a card floating over the page with the bar's inset, radius and edge (`QueuePanel`'s `card`, filled `Theme.float-card`), the page's ground running round it. Also `SideTabs`, the side panel's Up next, Related and Lyrics tabs | now playing |
| `pages/lyrics.slint` | `LyricsView`, `LyricsData`: the lyrics, in the Lyrics tab and in Now playing's full lyrics view (see [Lyrics](#lyrics)); `src/lyrics.rs` | lyrics |
| `pages/settings.slint`, `pages/settings/` | `SettingsPage` and its section files (`playback`, `sound`, `lyrics`, `scrobbling`, `discord`, `discord_card`, `window`, `rows`, `data`, `dialog`, `equalizer`, `quick_key`, `shortcuts`) | account |
| `pages/{about,sign_in}.slint` | One page each | account |

Rust mirrors this in `src/`: one module per page in `src/pages/<page>.rs`, with
`src/queue_panel.rs` and `crates/controller/src/controller/queue.rs` for Now playing's side, and
`crates/controller/src/controller/account.rs` and `src/account_menu.rs` for the account.
`src/pages/mod.rs` only dispatches and doesn't need editing.

Fonts and art: `fonts/manrope/` (Manrope, SIL OFL 1.1; `OFL.txt` goes into About),
`fonts/inter/` (Inter, the body face on Linux only, registered by `src/fonts.rs`; its
`README.md` says how the subset is made) and
`logo/` (Tri-vane: `tri-vane*.svg` for the window, taskbar, exe and in-app logo, with
16 and 24 px drawings; `tri-vane-light*.svg`, the play on a deep-crimson ring, for light
grounds: `logo.slint`'s ring in the light theme, and the window and taskbar icon under a light
taskbar, and the tray icon on a dark or light taskbar; `tri-vane-tray-{white,black}.svg`, the
one-colour glyph the tray used to show, are kept but unused).
`build.rs` renders the drawings into `featherplay.ico` (the exe's icon, and the window's
under a dark taskbar) and `featherplay-light.ico`; `crates/platform/build.rs` renders
them as raw RGBA at the tray's sizes.

## How a page works

A page is a Slint component plus one global for its data, in the same file:

```slint
export global AlbumData {
    in property <bool> loading;
    in property <string> error;
    in property <string> id;
    in property <[TrackRow]> tracks;   // add what the page needs
    callback play(int);                // and what it asks for
}
export component AlbumPage inherits Rectangle { /* reads AlbumData, uses parts.slint */ }
```

Its Rust module has four entry points, called by the router and the controller:

- `init(ctx)`: once at startup; connect the global's callbacks.
- `open(ctx, params)`: each time the page is shown (navigation, back, forward).
- `player_changed(ctx, state)`: the controller's player state changed.
- `account_changed(ctx, signed_in)`.

Data comes through `ctx.load_for_page`, which runs the call on tokio and applies the result
on the UI thread, and drops it if the user has navigated away:

```rust
pub fn open(ctx: &Rc<Ctx>, id: &AlbumId) {
    let Some(ui) = ctx.window() else { return };
    ui.global::<AlbumData>().set_loading(true);
    let id = id.clone();
    ctx.load_for_page(
        move |source| async move { source.album(&id).await },
        |ctx, ui, result| {
            let data = ui.global::<AlbumData>();
            data.set_loading(false);
            match result {
                Ok(album) => {
                    let urls = album.tracks.iter().map(|t| t.thumbnail.clone()).collect();
                    let (rows, model) = ui_bridge::model(ui_bridge::to_rows(&album.tracks));
                    data.set_tracks(model);
                    ctx.covers.fill(&rows, urls, 40, |row, img| row.cover = img);
                }
                Err(e) => data.set_error(e.to_string().into()),
            }
        },
    );
}
```

- `source` is a `catalog::Source`: the signed-in API, or the fixtures under `--fixtures`.
  Signed out, the catalogue loads as a visitor; what belongs to the account (the library,
  Liked songs, the history, ratings, playlist edits) returns `ApiError::SignInRequired`, and
  its page shows `AccountGate` (`SidebarData.signed-out`) instead, at `Theme.gate-y`. Calls
  go out once; never loop.
- Covers: `ctx.covers.load(url, px, |img| …)` or `ctx.covers.fill(model, urls, px, set)`.
  `px` is the displayed size in logical pixels; decoding happens off the UI thread. A long
  list of cards (Home's shelves, Library's grids) asks for its covers as the cards come near
  the view and lets go of those far off: `covers::NearCards`, told by the list (`CardGrid`'s
  `near`, Home's `HomeData.shelf-near`).
- Playing: `ctx.send(Action::Play { tracks, start, radio })`, `Action::Radio(id)`, etc.
  (`crates/controller/src/controller.rs`). The player's state: `ctx.player()` and the `Player` global.
- Never block the UI thread; never call `block_on` there.

## Navigation

From Slint: `Nav.open-album(id)`, `Nav.open-playlist(id)` (`"LM"` is Liked songs),
`Nav.open-artist(id)`, `Nav.open-library(tab)`, `Nav.search(query)`, `Nav.go(PageKind.settings)`,
`Nav.back()`, `Nav.forward()`, `Nav.toggle-now-playing()`. From Rust: `ctx.navigate(Page::…)`,
`ctx.back()`, `ctx.forward()`. `src/router.rs` keeps the history; switching Library tabs
replaces the entry instead of adding one.

The keys are handled in `app.slint`'s `keys` scope, and each one is also listed in
`shortcuts.slint`:

- Space plays and pauses from any page, as the bar's play button does (`Player.toggle`). A
  held Space flips once; with nothing loaded it does nothing; in a text field it types a
  space; Settings' switches leave it to playback and flip on Enter; the mini player takes it
  too.
- Up and Down move the volume one Volume step, from any page where nothing focused takes
  them, and not under a dialog.
- Ctrl+Left, Ctrl+Right, Ctrl+S and Ctrl+R are Previous, Next, Shuffle and Repeat, never
  while a text field has the keys.
- Ctrl+K focuses the top bar's search field. Enter searches; a pasted link opens what it
  points at (`src/link.rs`: a song or video link shows that one song on Search, a playlist
  link the playlist, a music-site channel or `MPRE` album link the artist or album). Escape
  clears the field, then leaves it; × clears it. On Settings the field searches the
  settings, and Ctrl+F focuses it too.
- Alt+Left and Alt+Right go back and forward; Escape leaves Now playing.
- Ctrl+B folds or unfolds the sidebar (or opens the drawer over a narrow forced rail).
- Alt+Up and Alt+Down (Alt+Home and Alt+End to the top or end) reorder selected songs on a
  playlist of your own.
- Ctrl+L turns the full lyrics view on or off (from another page it opens Now playing on the
  lyrics). Ctrl+= (or Ctrl++) and Ctrl+- step the lyrics' text size while lyrics are on
  screen, and Ctrl+Shift+L turns desktop lyrics on or off while they're offered (lyrics on,
  and not under Wayland).
- Ctrl+M opens or closes the mini player where the desktop has no tray (the bar's button
  then); Ctrl+/ opens the list of shortcuts.

Pages start below the 48 px row at the window's top (`Theme.top-bar-h`, `top_bar.slint`):
Back, Forward and the search field, and on Windows the window's own title bar with them (the
icon and name, the window buttons; `src/title_bar.rs`, Settings > Window > Title bar). Over the
sidebar the row is the sidebar's first row; beside the rail Back and Forward move in front of the
field; below 560 px the menu button, Back and the field. Its free space drags the window
(`AppWindow.caption-hits` lists the controls Windows leaves to the app). On Now playing the
row has only Back, over the stage: with the window's own title bar the page's header row is the
rest of it (its controls 36 px, reported through `Frame.np-*`), and Sign in has no field (Ctrl+K leaves Now playing
first, and goes Home from Sign in). Sign in centres its block, its
error row, its toasts, the account picker and the sign-in window itself in the page's room:
right of the sidebar, left of Up next while it's open, above the bar.

Album, playlist and artist pages run up under the top bar instead, clear, so their wash or
photo reaches the window's top: they start their content `Theme.top-bar-h` down and draw a
`TopScrim` (content.slint) that brings the ground back as content scrolls under the bar.
Home starts below the bar like the other pages: its colour is the Now playing card at its top
(`home/hero.slint`), a rounded object inside the page's padding, its art edge to edge at its
left end. While a song plays it sits on Now playing's field, which settles from the art's edge
into the field's colour with a floor, so the card is always a step above the Shortcut tiles
beside it (`BandField`, `BandInk.floored`); until the field is in, and for a fresh start's
featured pick, a flat colour: the lyrics panel's ink in the dark theme, a light tint of the
cover's colour in the light one (`BandInk`).

## Exports

Rust sees only what `app.slint` exports. Each page has its own export line there, with blank
lines around it; if your page needs another struct or global visible from Rust, add it to
your own line only, so parallel merges stay clean.

## Strings

Every string the window shows is translatable: `@tr("Go to album")`, with the values as
placeholders rather than joined on (`@tr("Play {}", root.item.title)`), a context where one
English word means two things (`@tr("appearance" => "Dark")`) and plurals as
`@tr("{n} song" | "{n} songs" % count)`. A `//` comment on the line before reaches the
translators. Names (featherplay, Last.fm), SVG paths and ids stay plain. Strings Rust shows
use `tr!` and `trn!` from `featherplay_core`. After changing any, run `po/update.sh`;
`tests/app/translations.rs` fails on a string in `ui/` that isn't marked, and on a template
that's out of date. `CONTRIBUTING.md` explains the files.

## Lyrics

`LyricsView` shows the lyrics on a panel in the cover's colour (the accent's for grey art),
deep with light text in the dark theme and Home's band's light tint with dark text in the
light one (`LyricsData.ink`; the overlays and buttons on it are `Theme.panel-*`):
synced lines from Lyrictified, Unison (both with Lyrics timed by the word on), LRCLIB or YouTube Music, or plain lyrics. It appears in the Lyrics
tab of `SideTabs` and in Now playing's full lyrics view.

- The full view is optional (`LyricsData.full`, off at every start, kept for the session).
  The stage's Lyrics pill, the bar's microphone and Ctrl+L toggle it
  (`LyricsData.toggle-view`), and the cover glides to its column as the lines fade in
  (`Theme.t-lyrics`, one eased value).
- It opens only with lines to show (`LyricsData.showing`), and stays open through a new
  song's lookup. With none found, or a failed lookup, the stage keeps the cover view and the
  pill says "Finding lyrics…", "No lyrics" or "Retry lyrics" (a press asks again). A press on
  "No lyrics", or a lookup that ends that way, shows a note under the pill for a few seconds
  saying where featherplay looked (`LyricsData.hint`).
- While the full view is open, the side panel's Lyrics tab steps aside for Up next, and comes
  back when it closes. With nothing to show, the tab keeps its place and shows an empty state
  (`NoLyrics`: the microphone's tile, what happened, where featherplay looked, and Try again
  after a failure).
- Nothing is looked up until a lyrics view is on screen; the desktop lyrics' strip
  (`LyricsData.desktop`) and the mini player expanded to its lyrics (`LyricsData.mini`) count
  as one, whatever the window shows (`LyricsWatch.live`). Translations, romanizations and the
  words' clock run only for the views that show them: the main window's and the mini player's,
  not the strip (`LyricsData.decorations-on-screen`). With Settings' "Show lyrics" off
  (`LyricsData.on`), the toggles and the tab are gone and nothing is looked up at all.
- Lines that aren't timed by the word say so in one status ("Timed by line", "Not synced",
  "Synced unavailable": `LyricsData.status-label`): in the full view's header, left of the
  tools, and in the side card's top row (`LyricsCardStatus`). Both keep its room from the
  moment it may come (`may-have-status`), so its late arrival moves nothing. Where the header
  has no room for it (a narrow stage, or "Playing from" taking the room), plain lyrics say it
  in a line above their first (`LyricsView.header-status`).
- The lines follow the song only while a view is on screen: minimised or in the tray they
  stop. With the window back on screen, they catch up to the line playing at once, with no
  glide or fade from the line left behind, for a second (`LyricsData.catching-up`, set and
  cleared by `LyricsWatch`), so the first frame back already shows it. A view opened in a
  window already shown eases from its first frame.
- Now playing sits on the cover's field (`src/follow/backdrop.rs`): the cover blurred wide
  and toned dark (or near white), each part keeping its hue where it was, under the whole
  page, the cover view and the lyrics view alike, so the toggle changes no ground. Rust makes
  it once per song for the page's size in physical pixels (`src/pages/now_playing/backdrop.rs`)
  as a bank of rows, one for every few rows of the page (`NowPlayingData.backdrop`), and the
  renderer draws the page from it a row at a time, each a copy (vendored
  `i-slint-renderer-skia`, change 24): a few MB at 4K instead of a 32 MB picture, for about a
  copy's cost a frame. Laid out whole and clipped to the stage and to the strips round the Up
  next card, so the card's pixels are never drawn under it. It's made as soon as a song's
  cover is known and kept while the window is on screen, so the page opens on it; made on the
  spot for a new theme while the page shows, and stretched by the renderer while the window
  is sized. Only a page with no field yet shows the bands: three of the picture's own colours
  down the page as solid bands (`NowPlayingData.field-*`). A new song's picture takes the last
  one's place without a fade. The lines fade into it at their edges through two strips cut from it. The lines and
  the page's text take the field's inks (`LyricsData.field-*`, which `LyricsData.ink` gives
  on Now playing), each keeping its floor on the field's worst pixel; there `Theme.text2`
  and `text3` are the field's ink for the lines to come. Home's card draws the field's
  middle rows under it, its floored ground settling over them from the art's edge; the field
  is made on the spot there too while Home shows a song. The player bar, on every page while a song plays, draws the part of the
  field that lies under it on Now playing (`FieldPiece`), toned as the renderer copies it,
  30 % toward black on dark and 50 % toward white on light (`Theme.on-field-*`), with the
  field's inks (`bottom_bar.slint`, `BarField`), so it doesn't change from page to page; the
  field is made on the spot whenever a song plays. When **Frosted glass** is on (`Theme.frosted`,
  the default on Windows with the graphics card), `BarField.on` is false: on Solid ground,
  pages scroll under the bar and the bar blits a cached quarter-res blurred backdrop
  (vendored `i-slint-renderer-skia`, changes 54 and 58) with an inner specular rim (`Theme.glass-*`),
  while menus, popovers, dialogs, toasts and sheets share the same frosted palette inside the
  main window. Outside the main window, the floating mini player and quick search windows
  follow Mica or Mica Alt when chosen and use Windows' transient Acrylic
  (`DWMSBT_TRANSIENTWINDOW`) on Solid while Frosted glass is active so they blur what sits
  behind them on the desktop. Frosted surfaces carry the active accent (`Theme.accent`, from
  the cover or a chosen colour, staying neutral when `Theme.neutral` is true), keeping WCAG AA
  contrast; on Now playing, the bar and Up next card use lighter veils (`Theme.glass-bar-now`,
  `Theme.glass-sheet-now`) so the blurred cover field glows through. A `backdrop-blur` makes a
  blur element even at 0 px, and Slint repaints all of a blur element whenever anything under it
  changes, so a surface that is frosted only sometimes (Up next's card, the sidebar as the drawer)
  takes its blur on an element of its own, shown only while it's frosted. A pinned mini player over
  Mica, Mica Alt or transient Acrylic crossfades to a material-matched opaque backing
  (`Theme.popup-inactive`) while unfocused (`MiniData.active` false) so DWM's flat grey
  fallback never shows. The Up next card is its pair: one flat
  colour, the field's mean toned the same way (`Theme.float-card`), with the same edge and a
  shadow only while it rests (the field itself, toned, cost the card's slide and the side
  tab's glide ~1 ms a 4K frame). Until the field is in, and with nothing playing, the bar is
  flat too (`Theme.float-bar`, the card's colour on Now playing). The side tab elsewhere and
  the desktop lyrics keep the lyrics' panel colour; in the card, its panel is the card's.
- Lyrics timed by the word (Lyrictified's or Unison's, with Settings' "Lyrics timed by the
  word" on, also in the lyrics menu; `LyricsData.word-lines`, one `LyricWordLine` per line, the
  words' `LyricPart`s in milliseconds) draw a line as `LyricSyllable`s in a `FlexboxLayout`, a
  word per row item so the line wraps at its spaces (between characters for Japanese and
  Chinese, which have none: each word carries the space after it, `SyncedLines` measuring a
  space at the lines' size). On the line playing each piece is in the colour to come with a
  copy in the line's ink clipped to the part sung (`LyricsData.progress`, which `src/lyrics.rs`
  sets about every frame, 60 Hz, only while such a line is sung with sound playing; only that
  line reads it); on any other line it's drawn once in the line's easing ink, so a line left
  fades as a line timed as a whole does. Lines in scripts that can't be drawn piece by piece
  (right to left, joining, Thai and its neighbours) or with a word over 16 characters show
  whole (`drawn_by_the_word`). A flexbox reports the height of a narrow container, so the line
  is as tall as its last word's bottom once laid out (`flow-h`), a hidden `Text` of the line
  wrapped at its width standing in until then.
- Synced lines, timed by the word or not: the line playing is drawn at full size and the others
  at `lyric-rest-scale` (`LyricLine.zoom`, 0.9; 1 without motion). As the line changes, each
  line glides on its own over `t-follow` (400 ms), those after the one sung (in the glide's
  direction) `t-lyric-stagger` (30 ms) after the one before, up to four (`lag`, `ripple`).
  With **Lyrics glow and depth** on (`LyricsData.effects`, Windows GPU default), inactive lines
  carry a distance-tiered single-pass depth-of-field blur that clears on hover or manual
  scroll, and sung words wear a unified back-layer luminous glow (`LyricGlowSyllable`,
  vendored Skia renderer changes 55, 58 and 59). During long instrumental breaks (10 s or more,
  `LyricsData.instrumental`), synced lines fade out after an 800 ms settle until pointer
  movement or 1.2 s before vocals return. A break follows a sung line: the intro before the
  first one keeps its lines on screen, none lit. The credit under the synced lines glides
  with them, as a line after the last one would.
- Between songs the lines fade, through their colours (`reveal`), in the main window's views
  (`LyricsView`): as the next song's lookup starts, the song left's lines fade out over
  `t-fast`, kept that long with their extras and the room for them (`held`); the next song's,
  or the note that there are none, fade in over `t-page` as they come, from the lookup or at
  once from the cache, over the lookup's skeleton fading out (`arrived`). Each is an eased
  count that rests at its end; out of sight or catching up, they change at once. The mini
  player's stage keeps the song left's lines (`held`) while their layer fades out over
  `t-page`, as its states crossfade; `src/mini.rs` keeps them through the lookup.
- The text size (`LyricsData.size`: Small, Medium, Large) sets the lines in the tab and in
  the full view; Settings > Lyrics, the lyrics menu and Ctrl+= / Ctrl+- change it.
- Translate and Romanize are two round tonal buttons left of the full view's ⋯, built as it
  is; on, they wear a ring in the lines' ink (the Lyrics pill stays the one solid), and while
  an answer is on its way a quarter of the ring turns. Romanize shows only for lyrics in
  another script (`has-non-latin`). Settings > Lyrics has the same two switches and the
  Translation language dropdown: "Same as the app (…)" (the default, saved as `follow`,
  which moves with Settings > Language) or one of the app's languages
  (`settings::show_translation_targets`, so the list grows with them). The switches are off by
  default and kept in settings.
  While on, `src/lyrics/enrich.rs` batches the displayed lines through `featherplay-lyrics`.
  The session cache keeps translations per target and shares romanization across targets.
  Each `LyricDecoration` arrives a few rows per frame. Under a line, plain text in its ink
  lights up with it, and fades in as it lands (`LyricLine.extras-in`, `t-page`).
  Romanization uses weight 400 and translation 600, at `t-body-l`
  (`t-display-xs` for Large text, `LyricsData.extra-size`), and the lines stand `s4` apart.
  While the translation is on its way for lyrics in another script, a bar holds each line's
  place. Latin-script lyrics stay as they are until the translation lands. A failure shows
  nothing (it's logged).
- The lyrics menu's timing moves the lines half a second at a time for the song
  (`LyricsData.timing` says how, "On time" or "0.5 s later", and the credit line notes it),
  and "Choose other lyrics…" replaces the automatic match. Both are kept per song on this PC
  (`featherplay_store::LyricsChoices`). The tab's empty state offers the same search ("Search
  LRCLIB yourself"). A song the user chose no lyrics for keeps the full view, which says so,
  with the ways back: "Choose other lyrics…" and "Use the automatic match".

## Checking your work: offscreen snapshots

To see a change without opening a window, render the page offscreen to a PNG. Nothing is
shown and nothing is captured from the screen:

```sh
FEATHERPLAY_HOME=<your dev home> cargo run -p featherplay -- \
  --snapshot album --fixtures --theme dark --out <a scratch folder>/album-dark.png
```

The pages are listed in `PAGES` in `src/snapshot/table.rs`, most with a line on what they show:
every page (`home`, `album`, `now-playing`, `settings`, `sign-in`, …) and variants of them
such as `now-playing-lyrics-full`, `settings-sound`, `mini-player-paused` or
`playlist-menu`. The options:

- `--theme dark|light`;
- `--size WxH`, in physical pixels (default 1280x800; below 1100 px wide the sidebar becomes
  a rail, below 560 a drawer), and `--scale F`, the display scale (e.g. 2 for a 4K screen at
  200 %);
- `--queue` opens the Up next panel (below 952 px wide, the Up next sheet);
- `--drawer` opens the sidebar's drawer (below 560 px wide), and `--volume-popup` the bar's
  volume popup (where the bar has a volume button);
- `--hover X,Y` or `--press X,Y`, in logical pixels: the pointer rests there, or also holds
  the left button, to show hover and pressed states;
- `--hold-loading` shows the page still loading, and `--hold-error` its "Try again" state;
- `--track N` plays the radio fixture's Nth track, so its cover sets the accent (3 is warm,
  11 cool, 16 grey art);
- `--shuffle` shows Shuffle on, a lit toggle;
- `--visualizer blocks|line` shows the player bar's visualizer in that mode, still, drawn from
  a made-up sound;
- `--palette NAME` draws in a colour theme (`catppuccin-mocha`, `catppuccin-latte`, `dracula`, `nord`,
  `gruvbox-light`, ...; `src/palettes.rs`), light or dark as the theme is;
- `--signed-out` renders the page signed out, and `--language CODE` in another language.

Data comes from `crates/ytm/tests/fixtures/*.json`, covers from
`$FEATHERPLAY_HOME/design-covers` (not every fixture image was downloaded; those stay
empty). Motion is off in snapshots, and the render waits until every load and cover has
arrived. It draws a frame before it waits, so the covers that rows ask for as they're made
(Up next, the playlist, Liked songs and History lists) are in the picture too. A few pages
need more: `settings-long` shows the Discord preview only with `discord = true` in the
home's `config/settings.toml`, and needs a tall `--size`, about 1280x3600.

To check frames as the window presents them (partial rendering, motion on, a frozen clock
stepped 16 ms at a time), use `snapshot::Scene` with `offscreen::install_presenting`, as
`tests/app/render_surface.rs` (nothing shows through) and `tests/app/playing_frames.rs` (playing
repaints only small spots) do. `tests/app/smoothness.rs` (ignored) measures frames at 4K.

In the real window, `FEATHERPLAY_FRAME_LOG=1` logs the frames once a second to stderr: paint
times, gaps, wheel messages and the UI thread's CPU time inside the paints (`src/frame_log.rs`).

## Rules the design sets

- Colours, sizes and durations come from `Theme`; no literal colours in pages.
- Pages lay out down to a 480 px window (360 without overlaps, which some window managers
  force). A page's side padding, and the top bar's, is `Theme.pad-for(its width)`: 40 px,
  and in a narrow window (`Frame.sheet`) 24 and 20 px as the page narrows; two things side by side stack where the narrower would drop under its least
  (Settings' `RowPlan`, the album header's `HeaderSizes.stacked`), and long text elides.
  What changes a component's arrangement with its own width inside a layout (`Segmented`, the
  Accent row) is worked out in a change handler, not bound: bound, its size would feed back
  into the width the layout gives it.
- Vertical card grids (`CardGrid` and `SkeletonGrid` in `pages/content/grid.slint`, used by
  Library's Playlists, Albums and Artists tabs, Search and artist discographies) adapt their
  column count to the page width using `Theme.card-size` (`0` Compact, `1` Standard, `2` Large;
  changed from Library's `CardView` capsule or Settings › Window › Card size). Library's
  List view shows the same cards as `CardList` (same file), song-row style, telling its near
  rows as `CardGrid` does. Horizontal shelves keep `Grid.per-row` and `Grid.card`.
- Everything clickable shows hover and pressed: `Theme.state(pressed, hovered)` for overlays,
  `Theme.tonal(…)` and `Theme.solid-state(…)` for buttons, over `Theme.t-hover`.
- The accent comes from the current cover by default (`src/follow.rs`; on black-and-white,
  missing or failed art the neutral accent, near-white on dark and graphite on light
  (`Theme.neutral`); the logo's red with nothing playing; or a fixed colour from Settings >
  Accent). Since 2026-11-22 it's a mark, not a fill: progress and the seek thumb, the playing
  mark on the app's own surfaces (a row, Up next; a mark on artwork, a cover's veil or glass,
  is white), focus rings. Its chroma
  follows the cover's (x 1.1, between 0.035 and 0.13, `colour::accent_chroma`). Whatever is on
  or selected is neutral: the play button, switches, checks, chips and the sidebar's library
  chip are the solid (`Theme.solid`, `on-solid` on it), the selected pill tab `Theme.tab-pill`,
  Settings' index and the bar's on-states (Shuffle, Repeat, Lyrics, Up next open, the speed and
  sleep pills) a neutral fill, the bar's glyphs at rest their neighbours' colour and `text1`
  when on. Never text.
  Playing titles stay `text1`; the accent wave marks the row.
- Motion follows user actions only, with `Theme.t-*` durations and `Curves.*` easings. With
  Windows' animation effects off, movement and scale go and short fades stay; `Theme.still`
  (set by `--snapshot` and the offscreen tests) makes everything instant. A key moves things
  as its click does (the drawer, a page's rise, Ctrl+B's slide); Escape closes a menu, the
  drawer, the sheet, the suggestions or a dialog at 0.8 of its opening's time; a held or
  repeated key (Alt+Up/Down, the volume keys, Alt+Left/Right while a page still rises) lands
  at once and never queues. Nothing animates
  continuously except the playing mark (`PlayingMark`, a wave: one stroked `Path`, so a step
  dirties one small rectangle per mark): one 30 fps `Timer` in `AppWindow` steps `Mark.frame`
  while sound plays and the window shows a mark (the playing song's row on screen, told by
  `RowsShown` and `src/prepare.rs` as `Mark.rows`, or Up next while its tab shows), never a
  per-frame tick. A new
  page or panel with a `PlayingMark` joins `marks-shown` there, or reports its rows. Paused, loading or
  with motion off the wave rests, still. Nothing redraws while paused, minimized or hidden in
  the tray.
- Ease what the user moves, not geometry that follows the window: animate an offset (the Up next
  panel's slide, a shelf's page position) and derive `x`/`width` from it, so a maximize or
  restore lays the page out once instead of replaying the ease (`tests/app/render_surface.rs`
  checks it). Opening or closing the Up next panel glides `panel-k` and `fold-k` in lockstep
  so the page, top search field, forced sidebar fold (between `wide-min` and 1120 px) and
  Home's hero card and shortcuts move smoothly together; text blocks freeze to their settled
  endpoint widths (`panel-sliding`) inside clipped containers so titles never re-wrap or jitter
  mid-slide, and cover/banner re-decodes wait until the slide settles (`tests/app/upnext_slide.rs`,
  `tests/app/narrow_panel.rs`). The sidebar's
  fold lays the page out once at its new width and glides it with the sidebar's edge by its `x`
  alone (`tests/app/first_frames.rs`). Every page lays
  out down to `Theme.page-min-w` (540 px) beside it; where making room beside the full
  sidebar would leave less, the sidebar folds to the icon rail while the panel is in,
  and nothing floats over a darkened page (`tests/app/narrow_panel.rs`).
  Where even the rail, the panel and that least page don't fit (under 952 px, worked out from
  the three, not a round number), Up next is a sheet over the page instead, above the bar, on
  every page; below 560 px the sidebar is a drawer from the top bar's menu button. Both lie
  over a scrim and close with Escape or a click outside (`tests/app/narrow_shell.rs`).
- A page enters with a short rise, never a fade (see the `opacity` rule below).
- The player bar floats over the bottom of the window (`Theme.bar-inset` in, `Theme.bar-clear`
  tall from the bottom edge). Pages end at its top (`app.slint` clips them there and fades
  them into the ground over the `bar-fade` strip just above), but they're laid out the window's
  height: end scrolled content with `Theme.page-end` (a list's last row, a `Flickable`'s
  `content-height`) and centre fixed content in the height above the bar. The sidebar's and
  panels' rows stop at its top.
- Lists that can grow use `ListView` (virtualised) rather than a `for` in a `Flickable`. Home
  too (its shelves are rows): a `Cover` whose art isn't 1:1 keeps a layer at its displayed size
  (1–2 MB at 4K) for as long as it exists, so only a `ListView` keeps that bounded.
- No `opacity` other than 1 on anything with children inside lists, grids or scrolling pages,
  not even mid-fade: skia renders it through a layer as large as the repainted area, every
  frame. Fade or dim through the parts' colours (`IconButton.fade`, `PlayingMark.fade`, the
  card play button). Opacity on a single leaf (a `Text`, an `Image`, an `Icon`) is fine.
- No `@linear-gradient` on anything a list scrolls under or over (washes, scrims, fades): skia
  fills a gradient pixel by pixel, and it repaints with every scroll frame. Use `Bands`
  (`parts.slint`), solid bands a level or so apart, which look the same (measured
  2026-10-31: a playlist's top scrim alone was ~1.3 ms of a 4K frame).
- A component used in many places stays one compiled component: Slint copies a component's
  whole code into every place it's used when its root binds `opacity`, `visible`, a
  `drop-shadow-*` or `cache-rendering-hint`, or animates a property that isn't its own private
  or `out` one (`background`, `transform-scale`), and wherever a use gives it children. Animate
  a private property and bind the root to it, or put the faded, scaled or shadowed part on a
  child the root's size (`IconButton`, `Pill`, `Field`, `Switch`); keep a component that takes
  children (`SettingRow`, `Topic`, `ExpanderBody`, `Dialog`) thin, its fixed parts in their own
  components. Each copy of a button or a row cost the release exe 10 to 20 KB (2026-11-08).
  `Dialog` takes up to two fields as properties (`field-*`, `second-*`) and a second
  paragraph (`note`), so a dialog with fields, as Settings' Last.fm and ListenBrainz ones, or
  with more to say, as the Last.fm note, needn't give it children.
- Each `if` is a component of its own, about 9 to 11 KB of the release exe (2026-11-20). A
  small part that only comes and goes (a focus ring, a hover line, a hairline, a placeholder,
  an icon in place of another, a click catcher) is an element with `visible:` instead. Keep
  the `if` where it does what `visible` can't: in a layout (a hidden element keeps its space
  and the spacing round it), or where it keeps something out of the tree on purpose (a
  page, a layer, an image, a timer or an `animation-tick()`, work each frame, rows in a list).
  In a layout, buttons that come and go can share one item whose width counts theirs, gaps
  included, so a gone one takes its room with it (the bar's extra buttons, Not for me and
  like); siblings that are the same component are one `for` over a count, not an `if` each
  (Now playing's Translate and Romanize): a count keeps the instances it had as it grows.
- Measuring a text reads its `stroke` (and `stroke-width`, `stroke-style`): a stroke bound to
  something that changes makes the text's measured size, and every layout above it, to be
  worked out again whenever that changes, and each element whose size comes from those layouts
  is drawn again even when nothing moved. A text that sizes a layout keeps a fixed stroke;
  one that comes and goes, or eases, goes on a copy that the layout doesn't measure, drawn in
  its place while it shows (the lyrics' hairline, `LyricLine` and `LyricSyllable`: with it
  on the measured text, a line change repainted the whole lyrics view, 2026-12-11).
- Wheel and touchpad scrolling is handled once, in `src/wheel.rs`, for every scroll view: no
  page adds its own. The same window filter sends the mouse's side buttons (4 and 5) to
  `Nav.back` and `Nav.forward` (`src/mouse_nav.rs`).
- No "YouTube", "YTM" or Google marks anywhere in the UI.
