# What featherplay does

Every feature, with its keys and where its setting is. The
[README](../README.md#features) has the short version, with pictures, and
[Coming from Pear?](../README.md#coming-from-pear) lists them by Pear Desktop plugin.

## Find your music

- Without an account: search, artists, albums, public playlists, Home, Explore, radio and
  lyrics. Signed in: your library, likes and History, with what you played on other devices.
- Home opens on a card for the song you left off on, in its cover's colour, beside your
  Shortcuts. The card has the artist's photo, every artist and the album as links, the year,
  where it plays from and, in a wide window, the next two songs; then Resume, Like, Add to
  playlist, Start radio and Go to artist. A click elsewhere on it opens Now playing. Your
  shelves follow as rows of large covers, and your mixes. Shortcuts start with Liked songs (its
  button shuffles), then your pins, what you played from lately and your library. Explore has
  new releases, charts, moods and genres.
- The sidebar holds your liked songs, playlists, albums and artists, the most recently played
  first. Pin any of them to the top, or fold the sidebar to its icons with the button before
  Back and Forward (`Ctrl+B`).
- On playlists of your own, reorder songs by dragging them (click, `Ctrl`+click, `Shift`+click
  or `Ctrl+A` to move several together) or with `Alt+Up` and `Alt+Down` (`Alt+Home` and
  `Alt+End` to the top or end).
- Search (`Ctrl+K`) filters by songs, videos (with uploads that aren't catalogue songs, such
  as many game soundtracks; they play as songs), albums, artists and playlists, and opens any
  YouTube or YouTube Music link you paste.
- Quick search from anywhere (off until you turn it on in Settings > Window): a shortcut,
  `Ctrl+Alt+K` unless you pick another, opens a small search box over whatever app you're
  in. `Enter` plays what you pick, `Shift+Enter` plays it next, `Ctrl+Enter` opens it in
  featherplay, and the empty box lists your last five picks.
- Right-click a song or a playlist to play it next, queue it, shuffle it or start a radio, or
  to rename or delete a playlist of your own; a playlist's own page has Rename and Delete in
  its ⋯ too. An album's ⋯ menu likes or dislikes all its songs.
- New playlist, from the sidebar, the Library's Playlists or a song's Add to playlist (where the
  song goes straight in). New playlists are private.
- Save to library: the bookmark beside Shuffle on an album or someone else's playlist (it
  fills once saved; click it again to remove it), and Save to library in a song's menu. An
  artist's Subscribe sits after Radio, with their subscriber count beside "Artist";
  Unsubscribe asks nothing, and its toast has Undo. Library lists what you saved: Liked,
  Songs (the songs saved to your library), Playlists, Albums, and Artists (the ones you
  subscribe to). Each tab filters by title as you type and sorts by the default order, A to Z
  or Z to A; Playlists, Albums and Artists show as a grid or a list (by
  [Sfielks](https://github.com/Sfielks), [#33](https://github.com/candygoogy/featherplay/pull/33)).
- Copy link, in a song's menu and in the ⋯ of an album, an artist, a playlist or any card,
  puts its music.youtube.com link on the clipboard: a song's, an album's (its playlist link,
  as YouTube Music's own Share gives it, once its page has been open), an artist's or a
  playlist's.
- An artist's page has their top songs, albums, singles and EPs, videos (played as songs), the
  albums they're featured on and artists their fans also like. Show all, where a shelf has
  more, opens every song or video, or the artist's whole discography of albums or singles and
  EPs, which Sort by orders as YouTube Music does.

## Listen

- A click usually plays at once: the song under the pointer, the next one in the queue and the
  one you left off on are fetched ahead.
- Radio from any song, and similar songs (or the list again) when a list ends; what you add to
  the queue plays before them. Up next reorders, removes and clears, and a right-click on a
  song there opens its menu; Related shows songs like the one playing.
- Synced lyrics, from LRCLIB or YouTube Music, follow the song in its cover's colour; click a
  line to jump there. The line sung is a little larger than the rest, and the lines move up one
  just after another as it changes. They're looked up only while on screen, and never with
  Show lyrics off.
- Lyrics timed by the word (Settings > Lyrics or the ⋯ beside the Lyrics pill; off by
  default): each word, or syllable, lights up as it's sung, where Lyrictified (an independent
  lyrics service, asked by the song's title alone) or Unison (Better Lyrics' community lyrics,
  asked by the song's YouTube video ID, and for a music video it has nothing for, by the
  title and artist) has the song timed that way. Lyrictified comes
  first, then Unison, then LRCLIB; all three are asked at once, the first lyrics found show
  at once, and a preferred source answering later takes their place on the line being sung
  (never lyrics timed by the line over ones timed by the word). Lyrics timed by the word show
  only if they hold LRCLIB's lines (or the song's own) at about the same times: an entry
  with other words, or timed for another cut of the song, gives way to the lyrics that
  match. Lyrics in another script than LRCLIB's (Hangul or kana against romanization) can't
  be compared, and stay. Lyrictified keeps a title it
  doesn't hold, to look it up on its side for next time. Off, neither is asked. The credit
  under the lines links to the song's page on Unison and to who timed it, or to Lyrictified.
  A song timed only by the line says "Timed by line" in the full view's header, and pointing at
  it says why.
- **Lyrics glow and depth** (Settings > Lyrics or the ⋯ beside the Lyrics pill; Windows with
  the graphics card, on by default): the line being sung glows softly, and the lines around
  it blur a little more the further they are from it, until you hover or scroll. It turns
  itself off in a contrast theme. In an instrumental break of 10 seconds or more after the
  singing has started, synced lyrics fade out until it comes back or you move the pointer; a
  song's intro keeps its lines on screen.
- In Now playing's full lyrics view, Translate adds a translation under each lyric and
  Romanize the line in Latin letters, for lyrics written in another script. Both are off until
  you turn them on, with the round buttons beside the ⋯ or in Settings > Lyrics.
  The translation is in the app's language and follows Settings > Language; Translation
  language in that section picks another of the app's languages instead. You can change it
  during playback or while Translate is off.
- The ⋯ beside the Lyrics pill sets the lyrics' text size (also `Ctrl+=` and `Ctrl+-`), moves
  the lines half a second sooner or later for a song whose timing is off, and finds other
  lyrics on LRCLIB when the match is wrong. What you choose for a song is kept for it.
- Immersive mode, the button beside Translate and Romanize (or the same ⋯ menu), fills the
  screen with the song and its lyrics: the controls fade away and the pointer hides, and both
  come back for a few seconds when you move the mouse. The same button, `Esc`, or leaving the
  lyrics or Now playing ends it.
- Desktop lyrics (Settings > Lyrics, the tray menu or `Ctrl+Shift+L`; off by default) show
  the line being sung, and the next, in a small strip above other apps. Drag it where you
  want it, then lock it to let clicks through.
- A sleep timer (off until you turn it on in Settings > Playback) adds a button to the player
  bar and the tray menu: pause in 15, 30 or 45 minutes or an hour, or at the end of the song,
  album or playlist, with the music fading out first.
- Songs play YouTube Music's Opus stream, which sounds better than AAC at about the same data
  use (Settings > Sound > Streaming quality switches to AAC). A video YouTube dubs into other
  languages plays its original audio, whatever language your account or the app is in.
- A music video with a song version plays as the song, so there are no skits or intros; radio
  leaves out user uploads and podcast episodes, and SponsorBlock skips the talking in the
  music videos that remain.
- It opens paused, with your queue, song and position, and never starts on its own.
- "Not for me" skips a song and dislikes it on YouTube Music; press it again to take the
  dislike off. Disliked songs are passed over when the queue moves on, but play when you pick
  one (Skip songs I've disliked, in Settings > Playback).
- Songs YouTube won't play right now show dimmed, say why when you point at them, and are
  skipped, with one notice for the queue.
- If the output device you picked goes away, playback pauses and moves to the default one.
  The volume follows a curve that matches how loudness sounds, in steps you choose, and the
  mouse wheel anywhere over the player bar sets it.
- **Proxy** (Settings > Playback > Proxy) routes requests through a custom `http://`,
  `https://`, `socks4://`, `socks4a://`, `socks5://` or `socks5h://` proxy instead of your
  system proxy, keeping any proxy username and password in your system credential store and
  masked in Settings; **Look up YouTube directly** (Settings > Playback) asks Google's or
  Cloudflare's DNS over HTTPS for YouTube's server names when a DNS filter reroutes YouTube.

## Shape the sound

All off until you turn them on, except Match song volumes.

- An equalizer with Bass, Treble and Vocal presets, or five bands of your own, and Even out
  loudness, a compressor, Light or Strong (Settings > Sound).
- Match song volumes turns songs YouTube measured as louder down to the same level, as YouTube
  Music's own player does (Settings > Sound).
- Skip silence trims the silence at a song's start and end, or also shortens long silences
  inside it (Settings > Playback).
- Crossfade over 2, 5, 8 or 12 seconds, never between songs of one album (Settings >
  Playback). The cover, title and colours change when the new song takes over, halfway
  through, in a slow turn.
- Songs of one album played in order join with no gap, as on the record.
- Playback speed from 0.5× to 2×, at the same pitch (Settings > Playback, and the bar).

## Fits into Windows

- Media keys and the Windows media overlay work, with the cover, title and artist, and the
  taskbar thumbnail has Previous, Play and Next.
- A left click on the tray icon opens a mini player (its Lyrics button expands it to the song's
  synced lyrics), a right click Windows' own menu. Closing
  the window asks whether to quit or keep playing there, until you tell it to remember.
- `Space` plays and pauses (outside text fields), `Ctrl+Left` and `Ctrl+Right` change song,
  `Ctrl+S` shuffles, `Ctrl+R` steps through Repeat, `Up` and `Down` set the volume, `Ctrl+B`
  folds or unfolds the sidebar, `Ctrl+K` searches, `Ctrl+L` shows or hides lyrics, `Ctrl+=`
  and `Ctrl+-` make them larger or smaller, `Ctrl+Shift+L` turns desktop lyrics on or off,
  `Alt+Up` and `Alt+Down` reorder selected songs in your own playlists, and `Alt+Left` and
  `Alt+Right` (or the mouse's side buttons) move between pages. `Ctrl+/` lists them all, and
  the player's buttons name theirs when you point at them.
- **Start when you sign in to Windows**, in Settings > Window, off by default, opens
  featherplay when you sign in, without taking the focus and paused until you press play;
  with **Start in the tray** it shows only the tray icon.
- The window opens where you left it, at the same size, maximised if it was. It narrows to
  480 px, enough to sit beside other work: there the sidebar opens from a menu button, and Up
  next as a sheet above the player bar.
- Song-change notifications and global hotkeys of your own are in Settings > Window. On
  Linux, media keys go through MPRIS, and the tray works where the desktop has one.
- **Draw with** (Settings > Window > Performance, Windows only) switches the main window live
  between your graphics card (Direct3D 12, the default, for smoother scrolling and animation)
  and the processor (less memory); if the graphics card can't be used, it falls back to the
  processor automatically.

## Keep track and share

- **Stats**, in the sidebar, shows what you've played on this PC by week, month, year or all
  time: plays, listening time, top songs, artists and albums, when you listen by hour and
  weekday, and moments. Nothing is sent anywhere; Settings > Scrobbling > Stats lets you turn
  **Listening stats** off (hiding Stats from the sidebar and play counts from pages and menus),
  clear it, or bring in your past listens from ListenBrainz once.
- Scrobbling to Last.fm, ListenBrainz or both, with clean titles and artists. Plays that
  couldn't be sent go later.
- Discord status shows what you're playing, once you turn it on, with an optional **Custom app
  ID** (Settings > Discord) so your status shows your own application's name, and Settings
  previews what your friends see.
- A [local API](local-api.md) for Stream Deck plugins, stream overlays and scripts, and
  [Amuse](local-api.md#amuse) support for the Amuse widget, both off until you turn them on.
- The account menu switches between your Google accounts and their brand channels.
- Signed in, what you play goes in your account's History, as on the web and the phone, so
  Listen again and your recommendations learn from it (Settings > Account > Add what I play
  to my history, on unless you turn it off).

## Make it yours

- Dark, light, or System to follow Windows; the whole window crossfades as it changes.
- **Title bar** (Settings > Window, Windows only) switches live between Integrated (search,
  Back and the window buttons in one row) and System (Windows' own plain title bar).
- **Background** (Settings > Window, Windows 11 22H2 and later) switches live between Solid,
  Mica (tints the window with your wallpaper) and Mica Alt (more strongly), falling back to
  Solid while Windows' Transparency effects are off, a contrast theme is on, or a colour theme
  is active (where the control is disabled and your choice is kept for the Default theme).
- **Frosted glass** (Settings > Window, Windows with the graphics card, on by default) adds
  translucent blur to the player bar, menus, search suggestions, dialogs, toasts and sheets
  inside the main window, tinted in the cover's or chosen accent's colour (staying neutral for
  monochrome or missing art). When Background is Solid, it also applies Windows' transient
  Acrylic backdrop to the floating mini player and quick search windows so they blur what sits
  behind them on the desktop (on Mica or Mica Alt they follow that background instead). It
  turns itself off in a contrast theme or when the processor draws.
- **Player bar visualizer** (Settings > Window; by [babaruh](https://github.com/babaruh),
  [#27](https://github.com/candygoogy/featherplay/pull/27)): Off (the default), Bars or Line,
  drawn across the full player bar behind the controls, clipped to the bar's rounded shape and
  fading out at both ends. Bars show the spectrum from bass on the left to treble on the right,
  density-fitted to the bar's width, with vertical-gradient bodies, hanging peak caps and a
  subtle bass-reactive floor glow; Line draws the phase-locked full-bar waveform as a
  dual-bloom luminous ribbon (soft outer veil, inner halo, crisp core) over a mirrored echo,
  gently fading out on pause or silence. Both carry a gentle analogous hue sweep
  from the cover's or chosen accent (staying monochrome silver/slate for black-and-white art),
  and follow the sound after the equalizer but not the volume. With Windows' animation effects
  off it draws nothing (the choice is kept), and it stops while immersive mode hides the bar.
  It reads the sound only while it draws: a song plays and the window shows.
- **Card size** (Compact, Standard or Large, in Settings > Window and in the view switch on
  Library's Playlists, Albums and Artists tabs) sets card density across Library, Search and artist discographies,
  adjusting column count to the window width.
- **Themes** (Settings > Window > Theme; by [babaruh](https://github.com/babaruh),
  [#28](https://github.com/candygoogy/featherplay/pull/28)): Default, Catppuccin Mocha and
  Latte, Dracula, Nord, and Gruvbox Dark and Light set every colour in the window, each light
  or dark as it is, with its own accent. Every text level and the accent stay at 4.5:1 on
  every surface; the song's cover still colours the player bar and Now playing, toned toward
  the theme. Your own themes are a TOML file each in the themes folder; see
  [Themes](themes.md). Clicking anywhere on the Theme row opens its gallery, and its tiles,
  like the accent's colours, can be reached and picked with Tab and Enter.
- The accent comes from the cover that's playing, or pick a fixed colour.
- **Language** (Settings > Window): a menu with System, English and bundled translations
  (Português (Brasil)). It follows the system's language by default; a pick applies on the
  spot. Strings not translated yet show in English.
- On Settings, the top bar's field searches the settings instead of music (`Ctrl+K` or
  `Ctrl+F` there), and a link after the results searches music for the same words. Settings
  also show in the top search's suggestions on other pages, until you turn off Show settings
  in search suggestions (Settings > Window).
