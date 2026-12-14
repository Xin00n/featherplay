//! Every integration test of `featherplay` in one test program, one module per
//! former test file, so the crate links one test executable instead of 60.
//! Run them with `cargo nextest run` (one process per test); see `.config/nextest.toml`.
//! Most of them install Slint's offscreen platform, which a process can do only once, so
//! `cargo test` runs them one at a time only: `cargo test -p featherplay --test app -- <name>`.
//! `support` holds the helpers several modules share, and starts every test in a fresh home
//! of its own (`FEATHERPLAY_HOME`).
#![allow(
    clippy::print_stderr,
    clippy::print_stdout,
    reason = "tests report skips and measurements"
)]

mod support;

/// Skia's shader compiles on the GPU so far (`restore_frames`' count of new pipelines).
#[cfg(all(windows, feature = "gpu"))]
pub static SHADER_COMPILES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Skia's shader compiles, counted, then passed on as the exe's `D3DCompile` passes them
/// (`src/main.rs`): through the app's shader cache, here with no folder, so to FXC.
///
/// # Safety
/// `D3DCompile`'s (d3dcompiler.h).
#[cfg(all(windows, feature = "gpu"))]
#[unsafe(no_mangle)]
#[allow(non_snake_case, clippy::too_many_arguments)]
unsafe extern "system" fn D3DCompile(
    source: *const std::ffi::c_void,
    source_len: usize,
    source_name: *const std::ffi::c_char,
    defines: *const std::ffi::c_void,
    include: *mut std::ffi::c_void,
    entry: *const std::ffi::c_char,
    target: *const std::ffi::c_char,
    flags1: u32,
    flags2: u32,
    code: *mut *mut std::ffi::c_void,
    errors: *mut *mut std::ffi::c_void,
) -> i32 {
    SHADER_COMPILES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // SAFETY: the caller's arguments, which are `D3DCompile`'s.
    unsafe {
        featherplay_platform::shader_cache::d3d_compile(
            source,
            source_len,
            source_name,
            defines,
            include,
            entry,
            target,
            flags1,
            flags2,
            code,
            errors,
        )
    }
    .0
}

mod accent_marks;
mod account_menu;
mod account_picker;
mod age_note;
mod album_actions;
mod animations;
mod artist_old_id;
mod artist_rows;
mod artist_show_all;
mod backdrop;
mod backdrop_frames;
mod bar_clock;
mod bar_field;
mod bar_mini_button;
mod bar_scope;
mod bar_silences;
mod bar_tips;
mod bar_total;
// Inter, the body face only the Linux build embeds.
#[cfg(target_os = "linux")]
mod body_font;
mod card_hint;
mod card_size;
mod card_veil;
mod close_choice;
mod colour_theme;
mod content_fade;
mod cover_corners;
mod cover_crossfade;
mod covers_kept;
mod covers_near;
mod covers_once;
mod crossfade_field;
mod crossfade_turn;
mod desktop_lyrics;
mod diagnostics;
mod discord_card;
mod drawing;
mod elision_weight;
mod field_swap;
mod first_frames;
mod fonts_let_go;
mod glyph_fallback;
mod gpu_frames;
mod gpu_memory;
mod grid_cover;
mod home_band;
mod home_field;
mod home_more;
mod home_row;
mod home_scroll_bump;
mod home_shapes;
mod home_shelves_dropped;
mod home_video_covers;
mod hover_play;
mod immersive;
mod key_motion;
mod lastfm_note;
mod layer_fade;
mod layer_scale;
mod library_filter;
mod library_refresh;
mod library_saves;
mod list_text_measure;
mod live_resize;
mod lyrics_arrive;
mod lyrics_backdrop;
mod lyrics_blur;
mod lyrics_button;
mod lyrics_cover;
mod lyrics_credit_follow;
mod lyrics_crossfade_hold;
mod lyrics_debounce;
mod lyrics_enrich;
mod lyrics_fades;
mod lyrics_follow;
mod lyrics_frames;
mod lyrics_lines;
mod lyrics_menu;
mod lyrics_no_duplicate;
mod lyrics_none;
mod lyrics_off;
mod lyrics_restore;
mod lyrics_toggle;
mod lyrics_unavailable;
mod lyrics_view;
mod memory;
mod menu_frames;
mod menu_motion_off;
mod mini_follow;
mod mini_lyrics_crossfade;
mod mini_player;
// The cloak is DWM's: elsewhere the resize isn't cloaked.
#[cfg(windows)]
mod mini_resize_cloak;
mod motion_idle;
mod narrow_pages;
mod narrow_panel;
mod narrow_shell;
mod neutral_accent;
mod new_playlist;
mod not_for_me_tint;
mod not_for_me_toast;
mod now_playing_info;
mod nowplaying_side;
mod np_cover_return;
mod np_transition;
mod page_ahead;
mod paused_idle;
mod pin_anywhere;
mod playing_frames;
mod playing_mark;
mod playing_mark_rows;
mod playing_mark_tabs;
mod playlist_delete_page;
mod playlist_menu;
mod playlist_page_menu;
mod playlist_pages;
mod playlist_reorder;
mod prepare_rows;
mod present_damage;
mod press_feedback;
mod queue_panel;
mod quick_search;
mod refused_rows;
mod render_surface;
mod resize_frames;
mod restore_cloak;
mod restore_frames;
mod row_covers_kept;
mod row_menus;
mod saved_removed_elsewhere;
mod scroll_bar_motion;
mod scroll_frames;
mod search_link;
mod search_paste;
mod search_suggestions;
mod search_videos;
mod seek_pixels;
mod setting_switches;
mod settings_dialog_fields;
mod settings_dropdown;
mod settings_fold;
mod settings_index;
mod settings_link;
mod settings_search;
mod settings_shift;
mod settings_tab_reveal;
mod settings_window_rows;
mod shelf_cards_made;
mod shelf_rail;
mod shortcut_covers;
mod shortcut_list;
mod shortcuts_row;
mod sidebar_chips;
mod sidebar_glass;
mod sidebar_toggle;
mod sign_in_page;
mod sign_in_unsaved;
mod signed_out;
mod skeleton_frames;
mod skeleton_sweep;
mod sleep_timer;
mod smoothness;
mod song_menu_place;
mod song_row_hover;
mod space_play;
mod start_show_order;
mod start_with_system;
mod startup_session;
mod stats_page;
mod suggest_open;
mod tab_pill;
mod text_sizes;
mod theme_switch;
mod themes_read;
mod title_bar;
mod title_row;
mod toasts;
mod top_search;
mod translations;
mod transport_keys;
mod tray_click;
mod tray_hide;
mod update_notice;
mod upnext_cover;
mod upnext_play_next;
mod upnext_rows;
mod upnext_slide;
mod volume_hover;
mod volume_keys;
mod volume_wheel;
mod wheel_scroll;
