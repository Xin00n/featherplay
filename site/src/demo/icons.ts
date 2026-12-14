// The app's own icons (apps/featherplay/ui/theme.slint, `Icons`): one 24 px grid, 1.6 px
// rounded strokes, filled glyphs for the transport.
export const icons = {
  search: "M10.5 4.5 a6 6 0 1 0 0.01 0 Z M15 15 L19.5 19.5",
  home: "M4.5 10 L12 4 L19.5 10 V19 A1 1 0 0 1 18.5 20 H14.5 V14.5 H9.5 V20 H5.5 A1 1 0 0 1 4.5 19 Z",
  library: "M5 4.5 V19.5 M9.5 4.5 V19.5 M13.5 5.5 L18.5 19",
  // The sidebar's own (sidebar.slint, SideIcons; Stats is Icons.stats).
  explore: "M12 3.5 a8.5 8.5 0 1 0 0.01 0 Z M14.8 9.2 L13.2 13.2 L9.2 14.8 L10.8 10.8 Z",
  history: "M4.6 9 A8 8 0 1 1 4 12 M4.6 9 L4.4 5.5 M4.6 9 L8 8.6 M12 8 V12 L14.8 13.8",
  stats: "M5.5 19.5 V13.5 M10 19.5 V6.5 M14.5 19.5 V10 M19 19.5 V4.5",
  plus: "M12 5.5 V18.5 M5.5 12 H18.5",
  chevronUp: "M7.5 14 L12 9.5 L16.5 14",
  chevronDown: "M7.5 10 L12 14.5 L16.5 10",
  chevronRight: "M10 6.5 L15.5 12 L10 17.5",
  more: "M3.4 12 a1.6 1.6 0 1 0 3.2 0 a1.6 1.6 0 1 0 -3.2 0 Z M10.4 12 a1.6 1.6 0 1 0 3.2 0 a1.6 1.6 0 1 0 -3.2 0 Z M17.4 12 a1.6 1.6 0 1 0 3.2 0 a1.6 1.6 0 1 0 -3.2 0 Z",
  volumeOff: "M4 9.5 H7.5 L12 5.5 V18.5 L7.5 14.5 H4 Z M15.5 9.5 L20 14 M20 9.5 L15.5 14",
  heart:
    "M12 19.5 C12 19.5 4 14.8 4 9.3 C4 6.9 5.9 5 8.2 5 C9.9 5 11.3 6 12 7.4 C12.7 6 14.1 5 15.8 5 C18.1 5 20 6.9 20 9.3 C20 14.8 12 19.5 12 19.5 Z",
  // "Not for me": a thumbs-down in the heart's stroke and box (Icons.dislike).
  notForMe:
    "M7.4 4.5 H18.6 C19.4 4.5 20 5.1 20 5.9 V12.1 C20 12.9 19.4 13.5 18.6 13.5 H16.1 C15.45 13.5 14.95 13.9 14.7 14.4 L12 19.5 C10.5 19.5 9.45 17.9 9.75 16.3 L10.3 13.5 H5.9 C4.8 13.5 4 12.5 4.25 11.4 L5.6 5.9 C5.8 5.1 6.5 4.5 7.4 4.5 Z M16.6 4.5 V13.5",
  gear: "M18.95 10.14 L21.51 10.66 L21.51 13.34 L18.95 13.86 L18.24 15.60 L19.67 17.78 L17.78 19.67 L15.60 18.24 L13.86 18.95 L13.34 21.51 L10.66 21.51 L10.14 18.95 L8.40 18.24 L6.22 19.67 L4.33 17.78 L5.76 15.60 L5.05 13.86 L2.49 13.34 L2.49 10.66 L5.05 10.14 L5.76 8.40 L4.33 6.22 L6.22 4.33 L8.40 5.76 L10.14 5.05 L10.66 2.49 L13.34 2.49 L13.86 5.05 L15.60 5.76 L17.78 4.33 L19.67 6.22 L18.24 8.40 Z M9 12 a3 3 0 1 0 6 0 a3 3 0 1 0 -6 0 Z",
  back: "M14.5 5.5 L8 12 L14.5 18.5",
  // The title bar's (top_bar.slint): Forward, Back's twin, and the menu button's three lines.
  forward: "M9.5 5.5 L16 12 L9.5 18.5",
  menu: "M5 7.5 H19 M5 12 H19 M5 16.5 H19",
  // Now playing's Translate, left of the ⋯ while the lyrics show (now_playing.slint).
  translate: "M3.5 5.5 H13.5 M8.5 3 V5.5 M5 8.5 C6.4 11.7 9.1 14 12.5 15.4 M12.5 8.5 C11.3 12.2 8.3 15.3 4 17 M14 20 L17.5 10.5 L21 20 M15.2 16.8 H19.8",
  play: "M8 5.2 V18.8 C8 19.4 8.7 19.8 9.2 19.4 L19.2 12.7 C19.7 12.4 19.7 11.6 19.2 11.3 L9.2 4.6 C8.7 4.2 8 4.6 8 5.2 Z",
  pause:
    "M7 5.5 C7 5.2 7.2 5 7.5 5 H9.5 C9.8 5 10 5.2 10 5.5 V18.5 C10 18.8 9.8 19 9.5 19 H7.5 C7.2 19 7 18.8 7 18.5 Z M14 5.5 C14 5.2 14.2 5 14.5 5 H16.5 C16.8 5 17 5.2 17 5.5 V18.5 C17 18.8 16.8 19 16.5 19 H14.5 C14.2 19 14 18.8 14 18.5 Z",
  prev: "M6 5.5 C6 5.2 6.2 5 6.5 5 H7.5 C7.8 5 8 5.2 8 5.5 V18.5 C8 18.8 7.8 19 7.5 19 H6.5 C6.2 19 6 18.8 6 18.5 Z M19 6 V18 C19 18.6 18.4 18.9 17.9 18.6 L9.6 12.6 C9.2 12.3 9.2 11.7 9.6 11.4 L17.9 5.4 C18.4 5.1 19 5.4 19 6 Z",
  next: "M18 5.5 C18 5.2 17.8 5 17.5 5 H16.5 C16.2 5 16 5.2 16 5.5 V18.5 C16 18.8 16.2 19 16.5 19 H17.5 C17.8 19 18 18.8 18 18.5 Z M5 6 V18 C5 18.6 5.6 18.9 6.1 18.6 L14.4 12.6 C14.8 12.3 14.8 11.7 14.4 11.4 L6.1 5.4 C5.6 5.1 5 5.4 5 6 Z",
  shuffle:
    "M4 7.5 H6.5 C10.5 7.5 12.5 16.5 16.5 16.5 H20 M17.5 14 L20 16.5 L17.5 19 M4 16.5 H6.5 C8.3 16.5 9.6 14.8 10.6 12.8 M13.4 10.2 C14.3 8.6 15.2 7.5 16.5 7.5 H20 M17.5 5 L20 7.5 L17.5 10",
  repeat: "M4.5 11.5 V10 A3 3 0 0 1 7.5 7 H19 M16.5 4.5 L19 7 L16.5 9.5 M19.5 12.5 V14 A3 3 0 0 1 16.5 17 H5 M7.5 14.5 L5 17 L7.5 19.5",
  volume: "M4 9.5 H7.5 L12 5.5 V18.5 L7.5 14.5 H4 Z M15.5 9.5 A3.5 3.5 0 0 1 15.5 14.5 M18 7 A7 7 0 0 1 18 17",
  queue: "M4 6.5 H15 M4 11.5 H15 M4 16.5 H10 M14 14 V20 L19 17 Z",
  lyrics: "M12 3.5 a3 3 0 0 0 -3 3 V11.5 a3 3 0 0 0 6 0 V6.5 a3 3 0 0 0 -3 -3 Z M6 11 A6 6 0 0 0 18 11 M12 17 V20.5",
  note: "M11.5 17 V4.5 C13 6.5 17 6.5 17.5 10.5 M11.5 17 a2.5 2.5 0 1 1 -5 0 a2.5 2.5 0 1 1 5 0 Z",
  close: "M6.5 6.5 L17.5 17.5 M17.5 6.5 L6.5 17.5",
  // Home's card (pages/home/hero.slint): Start radio, Go to artist, and where a song plays
  // from when that's a playlist (BandIcons.playlist).
  radio: "M10.5 12 a1.5 1.5 0 1 0 3 0 a1.5 1.5 0 1 0 -3 0 Z M8.5 8.5 A5 5 0 0 0 8.5 15.5 M15.5 8.5 A5 5 0 0 1 15.5 15.5 M5.6 5.6 A9 9 0 0 0 5.6 18.4 M18.4 5.6 A9 9 0 0 1 18.4 18.4",
  person: "M12 4.5 a3.5 3.5 0 1 0 0.01 0 Z M5.5 19.5 C6.3 16.2 8.9 14.2 12 14.2 C15.1 14.2 17.7 16.2 18.5 19.5",
  playlist: "M5 7 H15 M5 12 H15 M5 17 H11 M18.5 6.5 V15.5 M18.5 15.5 a2 2 0 1 1 -4 0 a2 2 0 1 1 4 0 Z",
  shield: "M12 3.5 L18.5 6 V11.5 C18.5 15.6 15.8 18.9 12 20.5 C8.2 18.9 5.5 15.6 5.5 11.5 V6 Z M9.3 12 L11.2 13.9 L14.8 10.2",
  folder: "M3.5 7.5 a2 2 0 0 1 2 -2 h4 l2 2.2 h7 a2 2 0 0 1 2 2 V17 a2 2 0 0 1 -2 2 h-13 a2 2 0 0 1 -2 -2 Z",
  // The site's own, for the header's sections on the same grid: a gauge (the numbers) and a
  // question in a circle.
  gauge: "M4.5 17 A8 8 0 1 1 19.5 17 M12 14.2 L15.4 9.8 M10.6 14.2 a1.4 1.4 0 1 0 2.8 0 a1.4 1.4 0 1 0 -2.8 0",
  question: "M12 3.5 a8.5 8.5 0 1 0 0.01 0 Z M9.7 9.6 a2.4 2.4 0 1 1 3.3 2.2 c-0.6 0.3 -1 0.8 -1 1.5 V14 M12 16.9 V17",
} as const;

export type IconName = keyof typeof icons;

/** Glyphs drawn filled; the rest are strokes. */
export const filled = new Set<IconName>(["play", "pause", "prev", "next", "more"]);
