//! A live resize: the user dragging the window's edge, between WM_ENTERSIZEMOVE and
//! WM_EXITSIZEMOVE (`featherplay_platform::window::when_sizing`).
//!
//! Windows applies the next step of the drag only once the window has painted the last
//! one, so the window follows the pointer as fast as it paints. softbuffer's Win32 surface
//! made a new DIB section for every new size (33 MB at 4K, handed over zeroed a page at a
//! time), two thirds of each step at 4K (`tests/app/resize_frames.rs`). While the drag runs
//! the vendored renderer keeps a buffer that only grows, with room to spare, and paints the
//! window's part of it (`software_surface::buffer_size`, VENDORED.md change 15); when it
//! ends, the next frame goes back to a buffer of the window's own size.

use std::sync::atomic::Ordering;

use i_slint_renderer_skia::software_surface::LIVE_RESIZE;

/// The drag started (`true`) or ended (`false`). Ending asks for a frame, which draws into a
/// buffer of the window's size: one kept larger for the drag goes then, not at the next change.
pub fn set(window: &slint::Window, live: bool) {
    if LIVE_RESIZE.swap(live, Ordering::Relaxed) && !live {
        window.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use i_slint_renderer_skia::software_surface::buffer_size;

    /// The buffer a frame draws into, from the one it has and the window's size: outside a live
    /// resize the window's size; during one, the buffer kept while the window fits, else a
    /// larger one with room for the next steps.
    #[test]
    fn the_buffer_is_the_windows_size_and_only_grows_during_a_live_resize() {
        type Size = (u32, u32);
        /// A label, the buffer, the window, whether in a live resize, what the new buffer holds to.
        type Case = (&'static str, Size, Size, bool, fn(Size) -> bool);
        let cases: [Case; 7] = [
            ("outside, no buffer yet", (0, 0), (1280, 800), false, |s| {
                s == (1280, 800)
            }),
            (
                "outside, a larger buffer",
                (3840, 2160),
                (1280, 800),
                false,
                |s| s == (1280, 800),
            ),
            (
                "outside, a smaller buffer",
                (1000, 700),
                (1280, 800),
                false,
                |s| s == (1280, 800),
            ),
            (
                "during, a buffer that fits",
                (2000, 1200),
                (1900, 1100),
                true,
                |s| s == (2000, 1200),
            ),
            (
                "during, a buffer just the size",
                (2000, 1200),
                (2000, 1200),
                true,
                |s| s == (2000, 1200),
            ),
            // Room for the next steps, and the height that fit unchanged.
            (
                "during, a wider window",
                (2000, 1200),
                (2010, 1100),
                true,
                |(w, h)| w >= 2010 + 2010 / 8 && h == 1200,
            ),
            (
                "during, a first buffer",
                (0, 0),
                (1280, 800),
                true,
                |(w, h)| w > 1280 && h > 800,
            ),
        ];
        for (label, buffer, window, live, holds) in cases {
            let size = buffer_size(buffer, window, live);
            assert!(
                holds(size),
                "{label}: a {window:?} window got a {size:?} buffer"
            );
        }
    }
}
