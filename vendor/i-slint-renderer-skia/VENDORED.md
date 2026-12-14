# Vendored: i-slint-renderer-skia 1.19.1

This is the crate as published on crates.io, with sixty-six changes. They keep the numbers they
had on 1.18.1 (26, 27 and 28 are new with 1.19, 29 to 72 came after); 1, 2, 3, 20, 21 and 23
went with 1.19 (see the end). The workspace `Cargo.toml` swaps it in with `[patch.crates-io]`.

4. `software_surface.rs`: `PRESENTED_PIXELS`, a process-wide count of the physical pixels the
   softbuffer surfaces have copied to their windows (each present's damage rectangles, or the
   whole buffer without a damage region; marked `featherplay patch`). featherplay's
   `FEATHERPLAY_FRAME_LOG` (`apps/featherplay/src/frame_log.rs`, called from the paint
   subclass in `crates/platform/src/windows/window.rs`) reads it around each WM_PAINT, so
   a real-window log shows how much of the window each frame repainted: offscreen runs can't
   see what the real window merges into one repaint (2026-10-31). It's one
   relaxed atomic add per present.

5. `lib.rs` and `software_surface.rs`: a zero size passed to the renderer's `resize` lets go of
   what the window drew with: `clear_graphics_caches` (layers, images, paths; the text
   layouts stay, change 27) and the surface's pixel buffer (`Surface::release_buffer`,
   `RenderBuffer::release`; the softbuffer one shrinks its Win32 DIB section to one pixel).
   All marked `featherplay patch`.
   The winit backend never passes a zero size on (it drops the 0×0 resize of a minimised
   window), so only featherplay's own call reaches it: `apps/featherplay/src/memory.rs`, when
   the window is minimised or hidden in the tray. At 4K that's the 32 MB DIB plus the visible
   page's layers and image copies (`apps/featherplay/tests/app/memory.rs`). Until the renderer
   gets a size again (the restore's resize, a new surface, or featherplay's own call when the
   window shows), frames are skipped, so a redraw while minimised can't bring them back. The
   next frame makes a new buffer (age 0) and paints the window whole.

Changes 6–8 make a 4K scroll frame cheaper (measured on a 4K display, 2026-10-31;
checked by `apps/featherplay/tests/app/scroll_frames.rs`):

6. `itemrenderer.rs`, `combine_clip`: an upright rectangle (no radius, no rotation) clips to
   whole device pixels, rounded outwards, without anti-aliasing. Upstream always clips
   anti-aliased; at 150 % or at a fractional scroll offset the edges then fall between pixels,
   and skia draws everything inside through a coverage mask (`SkAAClipBlitter`): every cover
   layer and fill of a Home shelf, every frame. Rounded and rotated clips are unchanged.
7. `itemrenderer.rs`, `create_layer_target` and `render_into_layer`: a layer is made in the
   pixel format of the canvas it's drawn into (BGRA for the window) instead of RGBA, so skia
   blends it with its fast same-format row blend; and a layer whose every pixel is opaque is
   marked opaque (`opaque_layer_image`), so it's copied. Home's cover layers were a third of a
   4K scroll frame.
8. `itemrenderer.rs`, `draw_border_rectangle` and `draw_cached_ring`, `lib.rs`
   `clear_graphics_caches`: a small (≤ 160 px) rounded border, drawn with only a translation
   on the canvas, comes from an image of it made once and kept in `RINGS` (≤ 32, cleared with
   the other caches), at a whole-pixel origin like art. Every list row's cover edge was
   stroked through skia's anti-aliased path filler on every frame (~15 % of a 4K list frame).

9. `font_cache.rs`, `itemrenderer.rs` `draw_glyph_run`, `lib.rs`: `NOTDEF_GLYPHS`, a
   process-wide count of the glyphs drawn as `.notdef` (glyph 0, the box) or skipped because
   skia couldn't load their font (2026-11-01, marked `featherplay patch`). The test
   `apps/featherplay/tests/app/glyph_fallback.rs` reads it to check that titles in other
   scripts and styled Unicode find a font (`apps/featherplay/src/fonts.rs`). It's one pass over
   the glyph ids a run already collects, and one relaxed atomic add when a box is drawn.

Changes 10 and 11 make the lyrics toggle's 4K frames cheaper, 12 a page's covers fading in, and 13 a large shadow (measured
2026-11-01):

10. `software_surface.rs`, `coalesce_damage`: a present's damage rectangles that overlap or
    touch are merged into their bounding box wherever the box covers no more pixels than the
    two did. Slint's dirty region holds up to three rectangles that may overlap and
    softbuffer's Win32 backend BitBlts each one, so an overlap was copied twice (15 Mpx in one
    frame of an 8.3 Mpx window). featherplay's offscreen present (`src/offscreen.rs`) uses
    the same function; `apps/featherplay/tests/app/present_damage.rs` checks it.
11. `itemrenderer.rs`, `visit_opacity`: an `opacity` that needs a layer gets one only as large
    as its children draw (`item_children_bounding_rect`, shadows included, a pixel to spare).
    Upstream passes no bounds, so skia made the layer the size of the clip, the whole
    repainted region: the bar microphone's tooltip fading out while the lyrics toggle
    repainted ~84 % of a 4K window cleared and blended a second full buffer in each frame
    (~20 ms frames instead of ~8; `apps/featherplay/tests/app/lyrics_button.rs`).
12. `itemrenderer.rs`, `visit_opacity`: an `opacity` whose only child is a kept layer
    (`cache-rendering-hint`) gets no layer of its own; the kept layer is drawn with the
    opacity's alpha, which is what blending a second layer would have done. Through one, each
    frame of a cover's fade in drew the cover's layer again (its art resampled through a
    rounded clip): a page of cards fading in at once cost ~15 ms a 4K frame
    (`apps/featherplay/tests/app/content_fade.rs`).
13. `itemrenderer.rs`, `draw_box_shadow`: a drop shadow whose rectangle has an opaque
    background isn't drawn under that rectangle, less a device pixel and the largest corner
    radius; the background hides it anyway. Since 1.19 the shadow item carries its
    rectangle's background, border and radii (the compiler binds them, `lower_shadows.rs`),
    so this reads `BoxShadowOptions::opaque_source_radius`; on 1.18 it looked for the next
    sibling. Skia blended every pixel of the shadow's image: the Now playing cover's shadow
    was ~15 % of a 4K lyrics toggle frame (the cover's shadow rectangle has an opaque ground
    for this, `ui/pages/now_playing.slint`).

Change 14 makes a page's first show cheaper (measured 2026-11-01):

14. `font_cache.rs`, `font_with_variations`: a font's variations (a weight of a variable font)
    are made from its base typeface, loaded once and kept in the cache under variation hash 0,
    with `clone_with_arguments`. Upstream had the font manager (DirectWrite) parse the file
    again for each new variation (1.19 no longer copies the file, but still parses it): the first time Settings drew its labels in Segoe UI
    Variable at weight 500 cost ~5 ms of its first frame
    (`apps/featherplay/tests/app/first_frames.rs`).

Change 15 makes a live resize follow the pointer (measured 2026-11-05):

15. `software_surface.rs`, `LIVE_RESIZE`, `buffer_size` and `SoftbufferRenderBuffer`: while
    the user drags the window's edge (featherplay sets `LIVE_RESIZE` between
    WM_ENTERSIZEMOVE and WM_EXITSIZEMOVE, `apps/featherplay/src/live_resize.rs`), the
    softbuffer surface keeps a buffer that only grows, a quarter larger than the window
    each time it must, and each frame paints and presents the window's part of it (the
    buffer's rows as the stride; age 0 whenever the window's size changed). Out of a live
    resize the buffer is the window's size, as upstream. softbuffer's Win32 surface made a new
    DIB section for every new size, 33 MB at 4K that Windows hands over zeroed a page at a
    time: two thirds of each 4K step (17 ms against a 6 ms full repaint), and Windows applies
    the drag's next step only after the window has painted, so the window trailed the
    pointer. With the buffer kept, a 4K step on Home takes 11 ms widening and 5 ms growing
    taller, against 17 and 12 ms before (`apps/featherplay/tests/app/resize_frames.rs`;
    `live_resize.rs` checks every frame of a drag shows the whole window). The kept buffer is
    Windows only (`cfg!(windows)` where the surface reads `LIVE_RESIZE`): a Wayland surface
    takes its size from its buffer, so a larger one would grow the window. Elsewhere the
    buffer is always the window's size; `LIVE_RESIZE` and `buffer_size` stay on every target,
    for `src/offscreen.rs`.

Change 16 makes the exe smaller (measured 2026-11-08):

16. `lib.rs` and `build.rs`: the OpenGL surface (`opengl_surface.rs`) is compiled in only
    with the crate's `opengl` feature, which nothing turns on (`skia_backend_opengl` is that
    feature alone). Without it `default_opengl` still
    exists (`i-slint-backend-winit` calls it for the `skia-opengl` renderer name or an OpenGL
    graphics-API request, with no feature gate) and builds a renderer whose surface creation
    returns an error (`opengl_left_out_surface_factory`); marked `featherplay patch`. featherplay asks for `skia-software`, or `skia` (wgpu, change 29) in a `gpu` build, so that path never runs. The
    surface was the only thing reaching Skia's GPU backend (Ganesh over OpenGL, with its GL
    interface and shader code): leaving it out took 496,640 bytes off the release exe. The
    rest of Ganesh stayed in through three calls that change 22 leaves out. Until 2026-11-20
    this was Windows only; on Linux (and the other non-Apple unixes) the OpenGL surface
    stayed as upstream, though featherplay asks for `skia-software` there too. With it and
    change 22 left out on Linux as well, the Linux x86_64 binary is 1,954,080 bytes smaller
    (34,571,200 to 32,617,120, built in WSL). The `gpu` build (change 29) still leaves the
    OpenGL surface out: its GPU surface is wgpu's.

Change 17 keeps a colour fade's shadows out of memory (measured 2026-11-08):

17. `itemrenderer.rs`, `draw_box_shadow`, `render_drop_shadow_mask` (in place of
    `render_drop_shadow_image`), `drop_shadow_mask`, `SHADOW_MASKS`: a drop shadow is drawn
    from an alpha mask of its blurred shape, cached by its options with the colour left out
    and the source (at most 64, more than the ~27 shadows of the whole UI, the least
    recently drawn going first, cleared with the other caches; a list searched for an equal
    key, as options have no order since 1.19), in a paint of its colour. The mask is the
    element's rounded rectangle whatever its fill, as before 1.19: 1.19 draws a shadow from
    the fill's and border's alpha, and featherplay's covers clear their background once the
    art covers it and the player bar's is transparent over its field, so their shadows were
    gone. A drop shadow with no offset, blur or spread isn't drawn (all of it is under its
    element), as 1.18 had it. Upstream rendered each shadow into an RGBA image in its colour and
    kept it in the box shadow cache under all its options, the colour included. Now
    playing's glow under the cover is a shadow in the accent, and the accent crossfades to
    each new cover's colour a frame at a time, so each frame of the fade blurred a new
    image and the cache kept the last 16: ~26 MB more private memory after a song change
    at 1600x1000 at 150 %, more at 4K (`apps/featherplay/tests/app/memory.rs`, the glow
    test). The mask is a quarter of the image's bytes, and is made once for the fade.
    Inset shadows still go through the box shadow cache.

Change 18 leaves the SVG renderer out (measured 2026-11-10):

18. `Cargo.toml`: `svg` is out of the `i-slint-core` features (as in the vendored
    `i-slint-backend-winit`, the only other crate that asked for it), and `cached_image.rs`,
    `as_skia_image`, has no `ImageInner::Svg` arm (`#[cfg(any())]`, marked `featherplay
    patch`). featherplay draws its vector images (the Tri-vane, the Made with Slint badge in
    place of std-widgets' `AboutSlint`, the scroll bars' arrows) as `Path`s, so nothing
    needs resvg at runtime; without it, usvg, resvg, their text shaping and font database,
    tiny-skia, roxmltree and svgtypes leave the exe: about 1.5 MB. An `@image-url` of an
    `.svg` now draws nothing: the one left in the UI is std-widgets' sub-menu arrow in
    Slint's own popup menu, which featherplay's one menu (the search field's Cut, Copy,
    Paste) never shows, having no sub-menu, and which Windows draws natively anyway.

Change 19 makes a frame of the playing mark cheaper (measured 2026-11-10):

19. `itemrenderer.rs`, `visit_opacity`: an `opacity` that needs a layer and would blend it at
    alpha 0 gets no layer, and its children aren't visited. Upstream made the layer, drew
    the children into it wherever they reached the clip, and blended it away. Hover
    buttons, tooltips and menus wait at opacity 0, most of them layers, so each 30 fps step
    of the playing mark went through them all: about a tenth of a Liked songs frame
    offscreen at 150 %. The opacity is still read, so a fade in repaints the whole subtree;
    the children of a layer are drawn through the Skia renderer, not the partial one, so
    they have no change trackers left dirty by the skip.

Change 22 makes the exe smaller (measured 2026-11-14):

22. `lib.rs`, `render_components_to_canvas`, and `itemrenderer.rs`, `draw_image_impl` (the
    tiled image's `make_subset`): without the `opengl` feature or wgpu, the two
    `ctx.flush(None)` on the GPU context, the `canvas.recording_context()` passed to
    `make_subset` as its recorder (`None` is passed instead) and, since 1.19, the
    `canvas.direct_context()` of its raster-copy fallback are left out, each behind
    `#[cfg(any(feature = "opengl", skia_backend_wgpu))]` and
    marked `featherplay patch`. These calls were all that still linked Skia's GPU
    backend (Ganesh: `GrDirectContext`, its device, the tessellation shaders) into the exe
    once change 16 had left out the OpenGL surface. They never ran: the only surface is the
    software one, which passes no GPU context, and `take_snapshot` and the
    parked recording of change 5 pass none either; every canvas is a raster one (the
    window's buffer, `src/offscreen.rs`' buffer, the layers made with `new_surface` on
    them), and a raster canvas has no recording context. Nothing in featherplay tiles an
    image anyway. The offscreen snapshots stayed byte-identical. It took 1,350,144 bytes off
    the release exe (Windows only until 2026-11-20; see change 16 for Linux). Since change 29
    the Windows release is a `gpu` build, which has wgpu (`skia_backend_wgpu`), so these calls
    and Ganesh are back in it, as they must be for its GPU surface; the gate still keeps them
    out of a build without the feature (the tests', the Linux binary).

Change 24 draws Now playing's field from a bank of rows (2026-11-20):

24. `cached_image.rs`, `field_rows` (re-exported from `lib.rs`), `is_field` and
    `draw_field`, and `itemrenderer.rs`, `draw_image_impl`: the app names the one pixel
    buffer of its own that's a bank of rows (opaque, BGRA, the order the window surfaces draw
    in: softbuffer's and `src/offscreen.rs`' buffers are `BGRA8888`), one row for every
    `block` rows of a page and `pad` pixels wider than it; an image of it is drawn at its
    element's size a row at a time, the page's row `y` from the bank's row `y / block` at
    column `y * 7 % pad` (`src/follow/backdrop.rs`, `Layout`), each a 1-row Skia image over
    the bank's bytes drawn 1:1, which Skia copies; only the rows the clip shows. At another
    size than the bank's page (a window being sized, until the app makes the next) the rows
    are stretched to it, down by picking rows and across with Skia's nearest sampling. Marked
    `featherplay patch`. Each row image is over `Data::new_with_owner` with a clone of the
    bank (no copy, no `unsafe`, since 1.19's skia-safe 0.157); a buffer that isn't named is
    drawn as upstream draws it. Why: the field is a blur, so a picture a few rows a block holds
    all of it, but Skia scales an image pixel by pixel through its pipeline. Over a 4K page,
    best of 40 (Skia's own code, so a debug build measures it too; the app's
    `what_the_field_costs`): an eighth-size picture scaled up, 45-51 ms linear, 10 ms
    nearest; the bank's rows 0.6-0.95 ms, the lyrics' box (a glide) 0.37-0.58 ms; a whole
    picture copied 1:1 (what "Cover behind the lyrics" drew, change 24 before: that picture in
    BGRA, 3.8 ms as RGBA) 0.46-0.51 ms and 0.12 ms; the 128 bands 0.26 ms and 0.1 ms. The bank
    at 4K is 3856x270, 4.2 MB, where the picture was 3840x2160, 31.6 MB.

Change 25 dims the field under Home's band as it's copied (2026-11-21):

25. `cached_image.rs`, `draw_field`, and `itemrenderer.rs`, `draw_image_impl`: the field's
    `Image` element's `colorize` is a tone laid over the field (marked `featherplay patch`):
    with one that isn't clear, the rows' part of the clip is filled with the tone's opaque
    colour and each row is drawn onto it at the rest of the alpha, so the field shows dimmed
    toward that colour. Both are Skia's fastest paths: an opaque solid fill is a memset, and
    an opaque image drawn 1:1 with a paint alpha goes through the sprite blitter's row blend.
    Upstream's `colorize` replaces an image's colours (the field never had one). Home's band
    draws Now playing's bank under it dimmed 20 % toward black in the dark theme
    (`ui/pages/home/hero.slint`, `BandField`), and the player bar tones it 30 % toward black
    on dark, 50 % toward white on light (`ui/pages/now_playing.slint`, `FieldPiece`); a
    rectangle of the tone over it blended every
    pixel of the band again through Skia's pipeline (~0.6 ms a 4K frame with the band in view
    in the prototype's measurement). With the change the whole band on the field, its square
    clip, corners and edge, costs ~0.25 ms a 4K frame over the flat band
    (`apps/featherplay/tests/app/home_field.rs`, `what_the_band_on_the_field_costs_4k`).

Change 26 keeps Home's cards from repainting at rest (2026-11-26):

26. `itemrenderer.rs`, `draw_image_impl`: the check for an SVG to rasterise again (#10903) reads
    the element's size (`target_size`) only for an SVG source (marked `featherplay patch`).
    Upstream reads it, as that function's arguments, for every cached image, inside the item's
    repaint tracker. On 1.19 the size of a Home card's art is notified in every frame with its
    value unchanged, so each card on screen repainted in every frame at rest: 1.3 Mpx a frame
    at 4K (`apps/featherplay/tests/app/scroll_frames.rs`, Related at rest; `tab_pill.rs`). A
    real change of the element's geometry repaints it anyway (the partial renderer compares
    geometries); featherplay has no SVG sources (change 18).

27. `lib.rs`, `clear_graphics_caches`: the text layout cache isn't cleared (marked
    `featherplay patch`). On 1.19 a Text's measured size reads its text and font only inside
    its entry's dependency tracker (1.18 read them in the measuring binding too), so dropping
    the entries leaves every `preferred-width` and `preferred-height` measured so far with no
    dependency on its text: they keep the old text's size until something else they read
    changes. After the window had been minimised or hidden in the tray (change 5), the bar's
    artist elided at the previous artist's width and its hover area kept the previous
    title's (`apps/featherplay/tests/app/text_sizes.rs`). `set_surface` and
    `set_window_adapter` clear the caches upstream too. The cache holds no GPU resource; past
    1,024 entries it drops the shapes of the texts not drawn lately itself (`sweep`, keeping
    the entries), and all of it when the scale factor changes, which the measuring bindings
    read directly, so they measure again.

28. `itemrenderer.rs`, `draw_glyph_run` and `run_synthesis` (marked `featherplay patch`): an
    elided line's "…" is drawn in its run's weight and style. Slint 1.19 draws the ellipsis with
    `&fontique::Synthesis::default()` (`i-slint-core` 1.19.1, `textlayout/sharedparley/draw.rs`
    l. 278-293, the `ellipsis` call in `draw_text`; 1.18.1 passed `&run.synthesis()`), and this
    renderer takes a font's variations only from the synthesis (`font_with_variations`), so the
    "…" came out in the variable font's default instance: Manrope's weight 200 under a title at
    700 or 800 (three faint dots), Segoe UI Variable's 400 under a 600 title. The "…" is drawn
    right after its run with that run's normalized coordinates; coordinates that aren't all zero
    with no variations can only be a dropped synthesis, so `run_synthesis` uses the one the same
    font last drew with at those coordinates (kept in `LAST_RUN`, one entry). Any other run is
    drawn as it comes. `apps/featherplay/tests/app/elision_weight.rs` checks the dots' ink
    against a typed "…" (0.97 of it with the change, 0.19 without). Offer upstream: draw the
    ellipsis with the run's variation settings (all of `run.synthesis()` but the skew, if the
    upright "…" is wanted); then this goes.

29. The GPU renderer (`lib.rs`, marked `featherplay patch (GPU)`; reached only in a build
    with featherplay's `gpu` feature, Windows only, which turns on `renderer-skia`: this crate's
    defaults, wgpu 30 with Direct3D 12 and softbuffer; 2026-11-27):
    - `set_window_handle` keeps the window's handles and makes its surface through
      `make_surface`: software if the window may not use the GPU, the app prefers software
      (`prefer_software`, the Draw with setting) or the GPU has failed this window before;
      else the factory's (wgpu), else software when that fails (no GPU, Remote Desktop, a
      virtual machine, a driver missing or just updated). That fallback lasts the rest of the
      run (`fell_back`) and is told once to the app's hook (`on_gpu_fallback`), which logs
      it; the next start tries the GPU again. The `skia` factory (`create_default_surface`)
      falls through its own candidates to software without an error: it leaves why in
      `FALLEN_BACK_BECAUSE`, and `make_surface` counts that as a fallback too (until
      2026-11-27 it didn't: no log line, no Settings row, and every restore tried the GPU
      again). A software-only factory leaves nothing, so its surface isn't a fallback.
    - `on_drawing`: each new surface of a window that may use the GPU tells the app's hook
      what it draws with, the graphics card's name (`Surface::adapter_name`, wgpu's
      `AdapterInfo::name`) or `None` for software, for Settings' status line under Draw with.
    - `gpu_for_new_windows`: a renderer made while it's on may use the GPU (`may_use_gpu`);
      the app turns it on around its main window only, so the mini player, the desktop
      lyrics, the quick search and the sign-in window draw in software and hold no GPU
      device of their own.
    - A zero `resize` (change 5) lets go of a surface of the kind not wanted (the app
      switched, `surface_kind_wanted`) and keeps a GPU surface still wanted, so a quick
      restore draws at once; a second zero size while parked lets go of that GPU surface (its
      swapchain and, as the last surface on it, the device: most of a GPU window's memory).
      featherplay sends it 30 s after the window was hidden (`apps/featherplay/src/memory.rs`).
      The next size makes a surface again.
    - `default()` keeps partial rendering whatever the surface, for the software fallback; a
      GPU surface's frames have buffer age 0 and are drawn whole, past it (change 33).

    A build without the feature behaves as before: its only surface is software, which is
    always the kind wanted, so it's never let go of, and a second zero size does nothing.

30. `lib.rs`, `render_to_canvas` and `animated_in_last_frame` (marked `featherplay patch`;
    2026-11-27): the renderer records whether the window's last frame evaluated a running
    animation, for the winit backend's change 7 (one window's animation no longer redraws
    every window). It reads the animation driver's flag at the end of `draw_contents`' tracked
    part (cleared at its start), and around the whole call, for the `if`s and `for`s brought up
    to date before that part: counted when the flag wasn't set before the call; when it was
    (another window evaluated an animation earlier in the tick) this window's share can't be
    told, and the backend's tick takes care of it. A parked window (change 5) records none.
    `apps/featherplay/src/offscreen.rs` reads it for `desktop_lyrics.rs`' test.

31. The GPU's start (`lib.rs` `prepare_gpu`, `wgpu_30_surface.rs` `prepare`, `take_prepared`,
    `make_prepared` and `WGPUSurface::new`, marked `featherplay patch (GPU)`; 2026-11-27):
    - `prepare_gpu` makes the wgpu instance, adapter, device and queue on a thread of its own
      (`featherplay-gpu`), as Slint's `init_instance_adapter_device_queue_surface` does for no
      requested graphics API, but with the adapter picked without the window's surface. The
      app calls it before the backend is picked when the main window will draw on the GPU
      and show at once (not a start in the tray), so the device is made while the window is.
    - `WGPUSurface::new`, for a window asking for no graphics API, takes that stack (waiting
      for it if needed) or makes one the same way on the spot (a surface made again after a
      restore or a live switch), checks the adapter can present to the window (if not, the
      usual path runs), and shares it as before. A failure there is the window's: it falls
      back to software as change 29 says. `FEATHERPLAY_GPU_FAIL` set fails it, to test that.
    - The device asks for at most 65,536 views (`max_non_sampler_bindings`) instead of the
      adapter's million: wgpu makes its shader-visible view heap that size, which was half of
      the device's making (50 to 25 ms on D3D12) and 32 MB. Skia draws through D3D12 with
      heaps of its own; wgpu only clears and transitions the frame, with no bind group.
    Release build, RX 9070 XT, 6 or 7 warm starts each: the end of the first frame (perf harness
    `window_ready`) 282 to 242 ms median, the log's `window ready` 150 to 107 ms.

Change 32 draws the field's rows in one draw on the GPU (2026-11-27):

32. `cached_image.rs`, `field_rows` and `draw_field` (marked `featherplay patch`): `field_rows`
    also makes one image of the whole bank (`Field::whole`, over the same bytes, no copy), and
    on a GPU canvas (one with a recording context) a field drawn at its bank's width is one
    `draw_atlas` from it: a sprite a row, the bank row and column change 24 picks, at the
    page's row, nearest sampling, the tone's alpha in the paint (change 25). Change 24 drew
    each row as an image of its own, a draw each: cheap in software, but on the GPU every row
    is a draw op with a texture of its own, recorded on the processor, and a GPU frame draws
    the whole window (change 29), so every frame of Now playing drew its ~2,100 rows (and the
    player bar its three pieces' rows on every page while a song is loaded). Measured in the
    real window at 3840x2100 on the GPU (3 runs each, medians): a Now playing frame 5.4-7.6 ms
    to 1.6-2.6 ms (every frame of it over a 240 Hz refresh before, 0-3 % after; the process
    1.1-2.1 to 0.4-1.0 % of the machine while it plays there), and 0.2-0.4 ms off every frame
    of the other pages (the bar's rows). The GPU's frames came out pixel for pixel the same
    (`shot` of Home, Now playing and the full lyrics view). Software, and a field stretched
    across (a window being sized), draw the rows as before.

Change 33 lets a GPU frame skip the partial renderer (2026-11-27):

33. `lib.rs`, `render_components_to_canvas` (marked `featherplay patch`): a frame drawn on a
    surface that draws whole frames (`use_partial_rendering` false: the GPU's, buffer age 0)
    goes past the partial renderer, as upstream does for GPU surfaces. Change 29 had kept it
    for every surface, so each GPU frame walked the whole tree for its damage
    (`apply_dirty_region`, 0.25-0.5 ms at 4K) and drew through the partial renderer, to
    repaint the whole window anyway. The renderer remembers such a frame (`partial_stale`);
    the next frame on a surface that draws partially (the software fallback, the Draw with
    setting) clears the partial renderer's caches and repaints whole first, since items
    changed while nothing tracked them. Measured in the real window at 3840x2100 on the GPU
    (3 runs each, medians): every frame 0.2-0.4 ms cheaper (Home's wheel 1.9-2.1 to 1.65-1.8
    ms, the playlist's 2.4 to 2.1, Library's 2.3 to 2.0, Now playing's 1.75-2.5 to 1.45-2.2);
    Home with real-length shelves (15 cards) 2.9 to 2.35 ms, its held refreshes 6.7-16 % to
    1.9-5.6 %; the process at rest on Now playing, playing, 0.46 to 0.33 % of the machine.

Change 34 queues one GPU frame, not two (2026-11-28):

34. `wgpu_30_surface.rs`, `init_with_parts` (marked `featherplay patch (GPU)`): the window's
    surface asks for a frame latency of 1 (`desired_maximum_frame_latency`), not
    `get_default_config`'s 2. wgpu's D3D12 swapchain has one buffer more than the latency
    (`wgpu-hal` 30.0.2, `dx12/mod.rs`, `configure`), so 2 buffers instead of 3: one window-sized
    BGRA image less (9.2 MB at 1920x1200, 32 MB at 3840x2100, by arithmetic) and a frame on the
    screen a refresh sooner. wgpu waits on the swapchain's latency object before handing out the
    next image, so a frame that misses its refresh now holds the next one back a whole refresh
    instead of using the spare buffer; GPU frames are 1.5-2.4 ms at 4K, well inside a 240 Hz
    refresh. To check: the dedicated GPU memory shown (PDH), and frame pacing at 240 Hz while
    Now playing plays and Home's wheel glides (the frame log, held and late refreshes).

Change 35 asks wgpu for no optional feature and for FXC (2026-11-28):

35. `wgpu_30_surface.rs`, `make_prepared` (marked `featherplay patch (GPU)`): the device asks
    for no optional wgpu feature (`required_features` empty), where change 31 had copied
    Slint's "every feature the adapter has". That turned on MAPPABLE_PRIMARY_BUFFERS, with
    wgpu-core's warning about it on a discrete card; Skia draws through D3D12 itself and wgpu
    only clears and transitions the frame, which are core. And the instance's D3D12 shader
    compiler is FXC instead of `Auto`, which loads the first `dxcompiler.dll` on the DLL search
    path (on the machine this was made on, another app's folder on the PATH has one). Skia
    calls FXC itself (`d3dcompiler_47.dll` is in the exe's imports), so nothing more is loaded.
    Device time, debug build, 8 interleaved runs (the `featherplay-gpu` stack whole): the same
    with no features (92-107 ms against 91-102); FXC with wgpu's release flags the same as
    DXC, both while wgpu still compiled its indirect-validation pipelines (change 36).
    Offer the feature change upstream (Slint's `default_device_descriptor` does the same).

Change 36 makes the device without wgpu's indirect-call checks (2026-11-28):

36. `wgpu_30_surface.rs`, `make_prepared` (marked `featherplay patch (GPU)`): the instance's
    flags leave out VALIDATION_INDIRECT_CALL, which wgpu sets in every build. With it, making
    the device compiles wgpu's compute pipelines that check indirect draws and dispatches
    (`wgpu-core` 30.0.2, `device/resource.rs`, `IndirectValidation::new`); nothing here draws
    indirectly through wgpu (Skia draws through D3D12 itself). `request_device` alone, with
    wgpu's release flags, 7 runs each: 26-47 ms with it, 9.4-13 ms without, FXC or DXC alike.
    That's on the `featherplay-gpu` thread, which the window waits for (72-88 ms in 0.8.0).
    Note: `WGPU_VALIDATION_INDIRECT_CALL=0` and wgpu's other `WGPU_*` instance variables do
    nothing in this build (`wgpu-types` without its `std` feature reads no environment), so
    the earlier "no change" with that variable measured nothing. To check: the log's `window
    ready` and `Play taken`, starts n=6.

Change 37 turns off Skia's internal multisampling on D3D12 (2026-11-28):

37. `wgpu_30_surface/dx12.rs`, `make_dx12_context` (marked `featherplay patch (GPU)`): the Skia
    context is made with `internal_multisample_count = 0` instead of Skia's default of 4, so
    Ganesh takes no code path that draws through an MSAA target of its own. Slint sets it only
    for drivers that get it wrong (GL, and Vulkan on Vivante). Checked with offscreen GPU
    snapshots (a temporary hook giving the offscreen window a wgpu surface; 11 pages, dark at
    1568x980 and light at 2x): pixel for pixel the same, and Skia's resource cache held the
    same resources and bytes (Home, the lyrics and the album's menu at 2560x1440, 1.5x), so on
    these pages Skia made no MSAA target either way; the option keeps it from making one
    where a path would. Not taken: `reduced_shader_variations`, which changed 900 to 4,100
    pixels a page (antialiased corners and icon edges, up to 108 of 255 at the title bar's
    maximise square) and didn't make the first frame any quicker. To check: the dedicated
    GPU memory shown (PDH).
Change 38 compiles the first window's pipelines before its first frame (2026-11-28):

38. `wgpu_30_surface/warm.rs` (new), hooked in `wgpu_30_surface.rs` (`mod warm`, `prepare`'s
    thread runs `warm::make_prepared_warm`, `init_with_parts` takes `warm::take(device)` before
    making a context), `lib.rs` `gpu_warm_millis`, `tests/gpu_warm.rs` (all marked
    `featherplay patch (GPU, change 38)`): after change 31's thread makes the device, it makes
    the Skia context as the window would (`Backend::make_context`, so the context options are
    the window's), draws one of each kind of draw the app's pages make into a 256x256
    BGRA8 texture (the format D3D12 surfaces pick), waits for the GPU, purges the scratch
    resources, and keeps the context for the first surface made on that device. Ganesh makes a
    pipeline the first time a kind of draw reaches it, and on D3D12 that's an FXC compile
    inside the frame: 84-110 ms of the first frame's record, 40-63 of the second's (change
    31's notes). The context is `!Send` in skia-safe; the hand-over wraps it (`Warmed`): the
    thread is done with it before it's put down, and its taker is its only user after.
    `FEATHERPLAY_GPU_WARM=0` skips it, to measure without. The app logs the warm-up's time
    after `window ready`. Debug build, RX 9070 XT, no DXBC cache: 98-204 ms on the thread, which
    the window's surface waits for, as it waits for the device.
    Test: `cargo nextest run -p i-slint-renderer-skia -p featherplay --features featherplay/gpu
    --test gpu_warm` (the crate's lib tests don't build outside Slint's repository).

Change 39 draws only what changed on the GPU too (2026-11-28):

39. `wgpu_30_surface.rs` (`KeptFrame`, `kept_for`, `draw_frame`, `frame_texture`, `render`,
    `use_partial_rendering`, `release_buffer`, `frame_damage`, `new_screen`, `read_screen`,
    `GPU_DRAWN_PIXELS`), `wgpu_30_surface/dx12.rs` (`make_dx12_surface`), `lib.rs`
    (`Surface::frame_damage`, `covered_area`, `snapshotting`, `take_snapshot`, `read_screen`),
    all marked `featherplay patch (GPU, change 39)`. A flip-discard swapchain image holds
    nothing of the last frame (age 0, change 29), so every GPU frame drew the whole window: a
    playing mark's step or a lyric's glide recorded the whole scene. The window's surface now
    keeps a window-sized texture of its own (the swapchain's format, made and cleared through
    wgpu on the first frame), draws each frame into it through the partial renderer with age 1
    (only the damage), and copies it whole into the swapchain image with one
    `copy_texture_to_texture`, which also takes the place of the "Slint frame init" clear and
    orders the present after Skia's work; one present a frame, as before. The swapchain asks
    for `COPY_DST` (D3D12 offers it; without it the surface draws as before, past the partial
    renderer, change 33).
    - Age 0, a whole repaint of the kept frame: the first frame, a new size (the texture is
      made again), a new scale factor, after an outdated or lost surface, and after a run of
      frames drawn straight.
    - Straight into the image, as before (no copy, the kept frame then stale): during a live
      resize (change 15's `LIVE_RESIZE`; the kept frame is let go of until the drag ends), and
      after two frames in a row whose own damage covered 90 % of the window or more
      (`frame_damage`, which the renderer tells each surface after `apply_dirty_region`). A
      page's wheel scroll moves the page, 42 % of a 1280x800 window in the test below (at most
      65-85 %, the window less the sidebar, the top bar and the player bar), and stays on the
      kept frame: CPU is what the frame draws, and a straight frame would draw the sidebar and
      the bar too; the copy is GPU work only (a window of reads and writes, ~0.1 ms at 4K on a
      discrete card by bandwidth). The first frame after a straight run repaints the kept frame
      whole.
    - The kept frame goes with `release_buffer` (the first zero `resize` when the window is
      hidden, change 5), and with the surface (the 30 s release, change 29).
    - A snapshot of such a window (`take_snapshot`, on the GPU) goes past the partial
      renderer (`snapshotting`), so it doesn't take the damage the window's next frame needs.
      Software snapshots are as upstream.
    - `make_dx12_surface` takes the state the texture is in: PRESENT for a swapchain image,
      RENDER_TARGET for a texture wgpu made a colour target (the kept frame, and upstream's
      `render_to_texture`, which told Skia PRESENT after making it a colour target).
    - `WGPUSurface::new_screen` (doc-hidden): a surface with no window whose frames go into a
      texture standing in for the swapchain image, kept frame and all; `SkiaRenderer::
      read_screen` reads it back. featherplay's offscreen platform uses it after
      `offscreen::draw_on_gpu` (a `gpu` build).
    Memory: one more window-sized BGRA texture, 9.2 MB at 1920x1200 and 32 MB at 3840x2100 by
    arithmetic, the buffer change 34 took off the swapchain. Checked by
    `apps/featherplay/tests/app/gpu_frames.rs` (`cargo nextest run -p featherplay --features
    gpu gpu_frames`): Home's first frame, a hover, the playlist and Up next opening, two
    seconds of play, a wheel scroll, Now playing, the dark theme, resizes (a run of them goes
    straight), 150 % and a restore after the window was hidden past 30 s each show what a
    whole frame of the scene draws (`take_snapshot`); exactly, but for pixels a level off on
    three steps (up to 10,855 of 1.6 Mpx) where Skia crops a draw to the dirty rectangle
    (with every frame forced to age 0 none differ); and a frame of play draws at most 0.4 %
    of the window. Debug build, RX 9070 XT, 1280x800: a frame of play 3.5 ms of CPU against
    13 ms with every frame whole (the scroll's 5.5 against 15). To measure: shown and playing
    CPU (`shown.ps1`, GPU against processor), frame pacing at 240 Hz on Now playing and Home's
    wheel (the frame log's held and late refreshes), scroll p50/p95 at 4K, dedicated GPU
    memory shown (PDH), the live switch to the processor and back, and a live resize.

Change 40 keeps each cover once on the GPU (2026-11-28):

40. `cached_image.rs` (`Cover`, `keep_covers_once`, `cover_image`, `image_pixels`,
    `is_lost_cover`, `covers_lost`, `covers_on_gpu_bytes`, `leave_gpu`, and `as_skia_image`'s
    `BackendStorage` arm), `lib.rs` (the exports, and `set_surface` and `clear_surface` calling
    `leave_gpu` for a surface that isn't software), all marked `featherplay patch (change 40)`.
    On the GPU a decoded cover was held twice: the `Image`'s pixels (private memory) and the
    texture Skia uploads from them (dedicated), and each image element that showed it made a
    raster image and an upload of its own. While the app says its window draws on the GPU
    (`keep_covers_once`, from its `on_drawing` hook), it makes its covers with `cover_image`:
    an `ImageInner::BackendStorage` of a `Cover` that holds the pixels. The first GPU canvas to
    draw it makes its texture (`texture_from_image` of the same raster image, so Skia uploads
    the same texels in the same frame) and lets go of the pixels; every element and frame after
    draws that one texture. A raster canvas drawing it after that reads it back once and keeps
    both (a recording keeps the texture). `image_pixels` gives the app the pixels as
    `Image::to_rgba8` does, read back if only the GPU has them. When a GPU surface goes (a
    renderer switch, the 30 s release, the window closed) `leave_gpu` reads every texture back
    into pixels and lets it go, so no cover holds the context or device; one it can't read (a
    lost device) is empty, and the app decodes it again (`covers_lost`). A cover made while the
    window draws in software is `Image::from_rgba8` as before, so the processor, Linux and
    the software snapshots draw what they did. Checked by
    `apps/featherplay/tests/app/covers_once.rs` and `gpu_frames.rs` (both with `--features
    gpu`): Home kept once shows what it did kept twice, a quick restore draws from the kept
    textures with nothing read back or decoded, a cover held across the 30 s release comes back
    with the same pixels, and partial frames still match whole ones. To measure: private bytes
    shown on a 4K Home on the GPU (the decoded covers' size less), dedicated GPU memory (PDH,
    about the same or less: one upload a cover, not one an element), the live switch to the
    processor and back (covers still show; the switch reads them back), and the restore after
    5 s and after 35 s hidden.

Change 41 lets go of Skia's spare GPU textures (2026-11-28):

41. `wgpu_30_surface.rs` (`clean_up`, called at the end of `draw_frame`; `UNUSED_FOR_MS`,
    `CLEAN_UP_EVERY`, `GPU_SCRATCH_FREED`, `keep_spare_textures_for`), marked `featherplay
    patch (GPU, change 41)`: at most once a second, a GPU frame lets go of the scratch textures
    Skia has kept for reuse and not used for 15 s (`perform_deferred_cleanup`, scratch only:
    a cover's texture, a layer Slint still caches and an uploaded image stay). Nothing else did:
    Ganesh keeps a texture it no longer uses up to its budget (256 MB, the graphics card's
    memory), and every layer, opacity group and shadow mask of a size the window no longer has
    (after a resize, a maximise, a new scale, a page's items gone) is such a texture. In
    `gpu_frames.rs` (1280x800, then 1600x1000, a resize a step a frame, and 2400x1500 at 150 %)
    the cache grew to 188 MB, 168 MB of it spare; Home at 1280x800 held 35 MB, 25 of them
    spare. Flutter's rasterizer does the same, after 15 s. Cost, debug build (Skia itself is the
    prebuilt optimised library), RX 9070 XT: a cleanup 3 us (median of 26), 93 us when it let go
    of 47 textures; a texture made again later 0.02-0.2 ms of CPU against 0.01-0.04 ms taken
    from the pool, once. A window at rest draws no frames, so what its last frames left stays
    until the next one (while a song plays, the bar's clock draws every second). Test:
    `gpu_frames.rs` shortens the wait to nothing (`keep_spare_textures_for`), checks bytes were
    let go of (`GPU_SCRATCH_FREED`), and that the frames after still match a whole frame. To
    measure: dedicated GPU memory (PDH) 20 s after a resize, a maximise and a move to another
    scale, playing; frame pacing on a page's first open after 15 s elsewhere.

Change 42 lets a hidden GPU window's memory go at once (2026-11-28):

42. `wgpu_30_surface.rs` (`release_buffer`), marked `featherplay patch (GPU, change 42)`: the
    first zero size of a window that shows nothing (change 5) let go of the kept frame
    (change 39) but nothing freed it, nor Skia's textures nothing uses (the layers Slint has
    just let go of; change 41 runs only in frames): Skia and wgpu free what a frame used at a
    later submission, and a hidden window submits nothing. Now `free_gpu_resources` (a
    cover's texture, which the covers kept for a quick restore hold, stays), a synced
    submission and a wgpu poll. Offscreen at 2970x1836 on Home, on the GPU:
    hidden, private bytes 300 to 292 MB before, to 207 MB after (the D3D12 driver gives the
    memory back a few seconds late). A quick restore uploads its glyphs again (a few ms).
    Test: `apps/featherplay/tests/app/gpu_memory.rs` (`--features gpu`).

Change 43 draws a GPU frame of several dirty rectangles without a stencil (2026-11-28):

43. `lib.rs` (`render_to_canvas`: `passes`, `MERGE_SHARE`, `GPU_SPLIT_FRAMES`;
    `gpu_cache_bytes`), `wgpu_30_surface.rs` (`gpu_cache_bytes`), marked `featherplay patch
    (GPU, change 43)`. A partial frame of two or three dirty rectangles (the playing mark and
    the bar's clock; a hover and a fade) clipped the canvas to a path of them, which Ganesh
    draws through a stencil attachment the size of the window, kept in its cache for reuse:
    21 MB at 2970x1836 for as long as such frames came (Skia's cache 57 MB on Home against 36
    without). On a GPU canvas:
    - rectangles whose bounds are at most a quarter larger than their areas together (they
      overlap or touch: a wheel scroll's page and its scroll bar) become those bounds, one
      rectangle clip;
    - others are drawn one at a time, each clipped to its rectangle and with the partial
      renderer's region set to it, so only what reaches into it is drawn.
    A software canvas clips to the path as before (a raster clip needs no stencil). The
    window's rendering notifier runs once. Debug build, RX 9070 XT, 1280x800
    (`gpu_frames.rs`): a frame of play 3.6-3.8 ms of CPU, a wheel scroll's frame 5.9-6.2 ms,
    both as before (drawn a rectangle at a time without the merge, the scroll took 7.5-8 ms).
    A cut through a gradient or a scaled image may round a pixel two levels off where it was
    one (`gpu_frames.rs` allows two). Test: `gpu_memory.rs`.

Change 44 gives back the GPU memory resizes leave behind (2026-11-28):

44. `wgpu_30_surface.rs` (`clean_up`, `GPU_COMPACTIONS`; `make_prepared`'s memory hints),
    marked `featherplay patch (GPU, change 44)`. After a run of resizes (the layers of every
    size the window had) private bytes stayed far above what Skia counts: offscreen at
    2970x1836 on Home, 290 MB at first, 425-455 once change 41 had let the spares go (Skia
    holding 40 MB), until the device went; 0.8.0 did the same. The textures let go of leave
    holes in Skia's D3D12 heaps, kept committed while a cover or the glyph atlas still lives
    in them. When a clean-up lets go of a window's worth or more, the context frees
    everything it holds unused (`free_gpu_resources`) and syncs once: 315-325 MB. The next
    frames upload their glyphs again: hover frames after it took what they took before
    (6.5-10 against 6.7-9 ms, debug). wgpu's own blocks are 4-8 MB (`MemoryHints::Manual`;
    `MemoryUsage` grew them to 64 MB), so a window-sized texture it makes (the kept frame,
    again for each size) has a block of its own and goes back when dropped: 19 MB stayed
    reserved after the resizes before. Test: `gpu_memory.rs`.

Change 45 lets an idle GPU window's kept frame go (2026-11-28):

45. `wgpu_30_surface.rs` (`KEEP_IDLE`, `idle_soon`, `GPU_KEPT_IDLE`; `kept` and `gr_context`
    behind `Rc`s for its timer), marked `featherplay patch (GPU, change 45)`. The kept frame
    (change 39) is a window-sized texture that only partial frames need. A window that has
    drawn nothing into it for 2 s on Slint's clock (paused, nothing moving; a song playing
    draws the bar's clock every second) lets go of it, syncing Skia and polling wgpu so it's
    freed at once. The next frame draws the window whole into a new one, as every GPU frame
    did before change 39, and the frames after draw partially again. A frame pays only for
    a timestamp and, when the timer isn't running, its start. Offscreen at 2970x1836 on Home:
    at rest 285-295 MB against 314-319 drawing (0.8.0 285-293); restored and at rest 222-228
    (0.8.0 222-225). Test: `gpu_frames.rs` (the next frame is whole and shows what a whole
    frame does; the one after is partial) and `gpu_memory.rs`.

Change 46 lets the offscreen tests model the 30 s release, and tells the app which covers were drawn
(2026-11-28):

46. `lib.rs` (`remakes_screen`, `remake_screen_when_let_go`, and `resize`), `wgpu_30_surface.rs`
    (`new_screen`), `cached_image.rs` (`is_cover_on_gpu`), marked `featherplay patch (GPU, change
    46)`:
    - A renderer with no window whose surface is a GPU screen (change 39's `new_screen`, the
      offscreen platform's stand-in for a window) lets it go at a second zero size while parked
      and makes a new one when sized again, as change 29 does for a window, once the app's
      offscreen platform asks (`remake_screen_when_let_go`). `new_screen` takes the stack
      `prepare_gpu` made and its warmed context, as a window's surface does. Before, the
      offscreen window kept its surface and device through the 30 s release, so no test saw
      the way back from it.
    - `is_cover_on_gpu`: whether a cover (change 40) has its texture, that is, a GPU canvas has
      drawn it. The app keeps those (the covers on screen) through the 30 s release, read back
      into pixels as the surface goes, so the first frame back draws them.
    Test: `apps/featherplay/tests/app/restore_frames.rs` (`--features gpu`); `timeline`
    (ignored) prints the restore's first frames.

Changes 47–50 cut per-frame renderer allocations and fix GPU/software cache and alpha isolation (2026-11-29):

47. `itemrenderer.rs` (`GLYPH_SCRATCH` in `draw_glyph_run`): reuses thread-local
    `(Vec<GlyphId>, Vec<Point>)` scratch buffers instead of allocating two fresh `Vec`s per glyph
    run (160–400 heap allocations per text-heavy frame).
48. `itemrenderer.rs` (`SHADOW_MASKS` `is_gpu` key, `draw_border_rectangle`): keys cached shadow
    masks by whether the target canvas is GPU-backed (preventing GPU↔CPU readback collisions when
    software popups share the UI thread with the GPU main window), and skips `draw_cached_ring`
    on GPU canvases where Ganesh strokes rounded rects analytically without offscreen render
    targets.
49. `cached_image.rs` (`FIELD_ATLAS_SCRATCH`, lazy `Field::rows`): reuses thread-local
    `(Vec<RSXform>, Vec<Rect>)` scratch buffers in `draw_field` instead of allocating ~69 KB per
    frame, and builds the 270 per-row `skia_safe::Image`s lazily on first raster draw (GPU
    canvases draw from `Field::whole` via `draw_atlas`).
50. `software_surface.rs` (`SoftwareSurface::render`): selects `AlphaType::Opaque` when the
    window background is opaque and `AlphaType::Premul` when translucent/backdrop, keeping Solid
    software performance unchanged while preserving valid premultiplied alpha for `SaveLayer`
    passes on backdrops.

Change 51 replaces the GPU kept frame with a direct DXGI `FLIP_SEQUENTIAL` swapchain (2026-11-29):

51. `wgpu_30_surface/dx12.rs` (`Dx12Swapchain`, `verify_swapchain_headless`),
    `wgpu_30_surface.rs` (`flip_sequential_enabled`, `OffscreenScreen::FlipSeq`, `Drop`),
    `Cargo.toml` (`Win32_Graphics_DirectComposition`, `Win32_System_Threading`): on Windows
    D3D12 (default unless `FEATHERPLAY_GPU_KEPT_FRAME` is set), creates a 2-buffer
    DirectComposition `IDXGISwapChain3` with `DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL`,
    `DXGI_ALPHA_MODE_PREMULTIPLIED` and `SetMaximumFrameLatency(1)` directly on wgpu's
    `ID3D12CommandQueue`. Skia draws only each backbuffer's damage (`age = 2` once both buffers
    have been drawn) straight into the swapchain image and flushes back to
    `D3D12_RESOURCE_STATE_PRESENT` via `flush_surface_with_access`, eliminating the window-sized
    `KeptFrame` texture (change 39), the per-frame full-window copy, and `wgpu-core`'s
    auto-clear on present. `FEATHERPLAY_GPU_KEPT_FRAME=1` selects change 39's kept-frame path for
    A/B comparison. Tests: `gpu_frames.rs` (`dx12_flip_sequential_swapchain_headless`,
    `flip_sequential_age_2_alternating_buffers_match_whole_frames`), `backdrop_frames.rs`
    (`on_a_backdrop_flip_sequential_age_2_alternating_frames_show_no_ghost`), `gpu_memory.rs`
    (`flip_sequential_has_no_kept_frame_and_frees_skia_cache_on_hide`).

Change 52 adds edge-clamped `BackdropBlur`, GPU Gaussian text glow, and blur shader warm-up (2026-11-29):

52. `itemrenderer.rs` (`draw_backdrop_blur`, `draw_text`, `combine_clip`,
    `platform_text_fill_brush`, `platform_text_stroke_brush`), `wgpu_30_surface/warm.rs` (`draw`),
    all marked `featherplay patch (change 52)`:
    - `draw_backdrop_blur` passes `Some(TileMode::Clamp)` instead of `None` (`Decal`) to
      `image_filters::blur`, eliminating dark transparent edge fringing near window edges,
      rounded clips and `LyricLine` boxes.
    - `draw_text` renders dual-layer GPU-accelerated Gaussian text glow whenever
      `stroke-style == TextStrokeStyle::Outside && stroke-width >= 2px` and the stroke brush is
      non-transparent (normal hairlines such as Light-theme `Center` `0.35px` are unaffected): a
      wide ambient aura layer at `sigma = stroke_width * scale_factor` (`TileMode::Decal`) plus a
      tight `sigma * 0.36` core layer at `0.85` alpha when `sigma >= 6 * scale_factor`, supporting
      both solid colors and linear-gradient brushes via `brush_to_paint`. During glow passes
      `platform_text_fill_brush` returns the glow paint (so `color: transparent` glow-only text
      items still draw) and `combine_clip` bypasses `TextOverflow::Clip` so halos are never cut;
      `suppress_text_stroke` suppresses `platform_text_stroke_brush` across both glow passes and
      the crisp foreground pass.
    - `warm.rs` warms both `TileMode::Clamp` `BackdropBlur` layers (with arithmetic blender) and
      `TileMode::Decal` text-glow blur layers on the `featherplay-gpu` thread so D3D12/FXC
      compiles the Gaussian blur shaders before the first frame.

Changes 53–55 fix persistent-HWND DX12 unload, cache `BottomBar`'s frosted backdrop blur, and
add single-pass group blur / glow for lyrics (2026-11-30):

53. `wgpu_30_surface/dx12.rs` (`Dx12Swapchain::drop`, `verify_swapchain_drop_on_live_hwnd`),
    `wgpu_30_surface.rs` (`WGPUSurface::drop`, `verify_dx12_swapchain_drop_on_live_hwnd`),
    `wgpu_30_surface/warm.rs` (`WARM_VISUAL_EFFECTS`, `set_warm_visual_effects`), `lib.rs`
    (`drop_gpu_on_next_zero_resize`, `warm_visual_effects`, `SkiaRenderer::resize`), all marked
    `featherplay patch (GPU, change 53)`:
    - `Dx12Swapchain::drop` clears backbuffers, detaches DirectComposition (`SetContent(None)`,
      `SetRoot(None)`, `Commit`, `WaitForCommitCompletion`), drops `IDXGISwapChain3`, and closes
      the waitable handle before releasing the DirectComposition interfaces so DWM releases
      swapchain memory immediately even while the hidden `HWND` remains alive across the 30 s
      unload.
    - `WGPUSurface::drop` deterministically drops `kept`/`screen`, stops the idle timer, calls
      `free_gpu_resources()` + `flush_submit_and_sync_cpu()` + `device.poll(wait_indefinitely)`,
      drops `dx12_swapchain` and `surface`, calls `gr_context.release_resources_and_abandon()`,
      and polls the wgpu device one final time before `SharedWgpuState` drops.
    - `drop_gpu_on_next_zero_resize()` sets a thread-local flag consumed by the next zero-size
      `SkiaRenderer::resize`, unconditionally parking the renderer, clearing caches, and dropping
      the GPU surface (bypassing `rendering_first_time` and `parked` races).
    - `warm_visual_effects(on)` gates the blur/glow shader warm-up draws in `warm.rs` on
      whether frosted glass or lyrics effects are enabled in Settings, and warms the single-pass
      group blur and cached bar blur pipelines.
    Tests: `gpu_frames.rs` (`dx12_swapchain_drops_cleanly_on_live_hwnd`), `gpu_memory.rs`.

54. `lib.rs` (`CachedBarBlur`, `ActiveSurfaceGuard`, `snapshot_active_surface`,
    `BAR_BLUR_RECOMPUTES`, `render_components_to_canvas`), `wgpu_30_surface.rs`
    (`ActiveSurfaceGuard` around frame callbacks), `itemrenderer.rs` (`BarBlurState`,
    `draw_cached_bar_blur`, `draw_border_rectangle`), marked `featherplay patch (GPU, change 54)`:
    - A `BorderRectangle` with `border_width >= 2.0` and `border_color == #00000001` skips border
      stroking and instead renders a cached frosted glass backdrop (`sigma = border_width * scale`)
      clipped to `border_radius`, followed by its `background` fill on top.
    - Because it uses no `ItemRef::BackdropBlur`, `i-slint-core` never runs
      `expand_to_backdrop_blurs()` on ticks inside `BottomBar`: 30 Hz seek-bar ticks, 1 Hz clock
      ticks, and bar hovers stay at a tiny dirty rect and blit straight from the cached GPU
      texture with zero blur work (`BAR_BLUR_RECOMPUTES` unchanged).
    - Only when a frame's dirty rect extends outside `cached_bar_blur.device_rect` while
      intersecting `device_rect` (page scroll, page switch, sidebar slide, resize, theme
      toggle) does the renderer union `device_rect` into the dirty region, merge dirty passes
      intersecting `device_rect` into a single bounding pass drawn last, snapshot `device_rect`
      (zero outset, relying on `TileMode::Clamp`) via `ActiveSurfaceGuard`, and blur once into
      `CachedBarBlur`.
    Tests: `gpu_frames.rs` (`frosted_glass_and_lyrics_effects_render_cleanly_on_gpu`,
    `cached_bar_blur_skips_recompute_on_bar_internal_ticks`).

55. `itemrenderer.rs` (`visit_opacity`, `group_blur_sentinel`), marked `featherplay patch
    (change 55)`:
    - Before `Opacity::need_layer`, `visit_opacity` checks for a 0×0 `BasicBorderRectangle` /
      `BorderRectangle` sentinel child with `border_width >= 0.5` and `border_color == #00000001`
      (`is_glow = border_radius > 0.5`).
    - Renders children once into a tight offscreen `skia_safe::Surface` and composites with
      `TileMode::Decal` blur: single pass for lyrics DoF (`!is_glow`), or dual-layer luminous
      glow (`0.56` wide aura + `0.44` `0.36*sigma` core when `sigma >= 6.5 * scale`) for active
      lyrics lines. Replaces per-syllable glow `SaveLayer`s and `BackdropBlur` DoF overlays,
      eliminating kanji overlap blotches, DoF glow seams, cascading dirty rects, and the lyrics
      VRAM spike.

56. `lib.rs` (`discard_prepared_gpu`, `clear_graphics_caches`, `clear_surface`), `wgpu_30_surface.rs`
    (`discard_prepared`, shared-device reuse), `wgpu_30_surface/warm.rs` (`discard`),
    `cached_image.rs` (`clear_field_scratch`), marked `featherplay patch (change 56)`:
    - Discards any unused `PREPARED` / `WARMED` GPU device and Skia context on `clear_surface`
      and shared-device reuse so no orphaned D3D12 device pins ~160–240 MB across repeated
      hide/restore cycles.
    - Frees reusable `FIELD_ATLAS_SCRATCH` buffers and calls `skia_safe::graphics::purge_all_caches()`
      when graphics caches are cleared on hide.
    Tests: `gpu_memory.rs` (`repeated_hide_restore_cycles_never_orphan_prepared_gpu_device`).

57. `lib.rs` (`Surface::has_valid_front_buffer`, empty-dirty-region early return in
    `render_components_to_canvas`, Skia global CPU resource/font cache limits 16 MB / 4 MB),
    `wgpu_30_surface.rs` (`GPU_PRESENTS`, `GPU_RESOURCE_CACHE_LIMIT = 96 MB`,
    `UNUSED_FOR_MS = 8_000`, `kept_presented` / `kept_valid_front`, empty-frame skip in
    `Dx12Swapchain`, `FlipSeqScreen`, and `KeptFrame`), `wgpu_30_surface/dx12.rs`
    (`waitable_acquired`, `has_valid_front`, headless skipped-frame verification),
    `software_surface.rs` (skip `present_with_damage` and `pre_present_callback` on empty
    dirty region when buffer is already painted), marked `featherplay patch (change 57)`:
    - When a surface already displays a valid front buffer and `dirty_region_for_this_frame`
      intersects the window in an empty region, `render_components_to_canvas` returns an empty
      `DirtyRegion` immediately without drawing, flushing, submitting D3D12 work, presenting,
      calling BitBlt, or rotating `dirty_region_history`.
    - `Dx12Swapchain` tracks `waitable_acquired` so skipping `Present()` after
      `WaitForSingleObjectEx` never leaks the DXGI frame-latency semaphore token (avoiding
      `WAIT_TIMEOUT` on the next frame or across `ResizeBuffers`); windowed `KeptFrame` draws
      into its kept texture before calling `surface.get_current_texture()` so skipped frames
      never acquire and discard a wgpu swapchain texture.
    - Caps Skia Ganesh's GPU resource cache at 96 MB (down from 256 MB), lowers `UNUSED_FOR_MS`
      from 15 s to 8 s, and bounds Skia's global CPU resource/font caches at 16 MB / 4 MB.
    Tests: `gpu_frames.rs` (`dx12_flip_sequential_swapchain_headless`), `restore_frames.rs`
    (`a_restore_after_the_gpu_went_settles_to_zero_idle_gpu_work`), `paused_idle.rs`.

58. `itemrenderer.rs` (`brush_to_paint`, `platform_brush_for_color`, `SkiaStops`,
    `draw_border_rectangle`, `draw_image_impl`, `draw_path`, `FROSTED_VIBRANCY_CF`,
    `frosted_vibrancy_filter`, `draw_cached_bar_blur`, `visit_opacity`,
    `render_group_blur_image`), `lib.rs` (`CachedGroupBlur`, `group_blur_cache`),
    `wgpu_30_surface/warm.rs` (`draw`), marked `featherplay patch (change 58)`:
    - Solid-color fast path on GPU canvases in `brush_to_paint`, `platform_brush_for_color`,
      and `draw_path` viewbox fills uses `crate::solid_paint` directly instead of
      heap-allocating an `SkColorShader` per draw (software canvases keep `color_shader` so
      Skia doesn't switch between `SkARGB32_Blitter` and `SkRasterPipelineBlitter` across
      single-rect vs multi-rect `SkRegion` partial clips).
    - Stack-allocated gradient stop buffers (`SkiaStops`, inline up to 8 stops) eliminate two
      `Vec` allocations per gradient draw; `draw_image_impl` iterates `fit` / `fit9slice`
      without collecting into a `Vec`; `draw_path` guards `PathEffect::dash` on a non-empty
      dash array (after reading `stroke_dash_array()` for dirty tracking).
    - `draw_border_rectangle` skips `brush_to_paint` and `draw_rrect` when the canvas clip lies
      strictly inside the hollow inset interior (`border_width * 0.5 + 1.5`), avoiding stroking
      `Theme.glass-rim` and `glass-edge` on interior dirty ticks.
    - `frosted_vibrancy_filter` caches its constant `ColorFilter` in a `thread_local!` and is
      shared with `warm.rs`, which warms both frosted blur sites (including quarter-res bar
      blur with linear upscaling) and a 4-stop dithered linear-gradient stroked `RRect`.
    - `draw_cached_bar_blur` allocates its blur surface at 1/4 resolution for `sigma >= 16`
      (1/2 for `8 <= sigma < 16`) and upscales with `FilterMode::Linear`, cutting 4K bar blur
      VRAM and bandwidth 16×.
    - `visit_opacity` short-circuits `opacity <= 0.0` before walking `group_blur_sentinel`,
      skips off-clip / off-viewport blurred groups via `QuickReject` without evicting entries on
      partial frames, downscales `render_group_blur_image` to half resolution per axis (4× fewer
      pixels) with scaled Gaussian sigma and linear upscaling whenever `sigma >= 2.0`, and caches
      pre-blurred group blur / glow images per item in `group_blur_cache` (cleared on cache clear,
      scale-factor change, component destruction, inactive sentinel, zero alpha, end-of-frame
      eviction when an untouched entry's last visible device rect is repainted or on full-frame
      repaints, and an 8 MB software-mode byte ceiling), turning lyrics fade-outs and reveals into
      single cached texture blits while dropping RAM back to 0 when leaving lyrics.
    Tests: `gpu_warm`, `gpu_frames.rs`, `gpu_memory.rs`, `lyrics_view.rs`.

59. `itemrenderer.rs` (`draw_backdrop_blur`, `visit_opacity`, `SHADOW_MASKS`,
    `render_drop_shadow_mask`, `drop_shadow_mask`, `draw_box_shadow`,
    `render_group_blur_image`), `software_surface.rs` (`SoftwareSurface::render`),
    `cached_image.rs` (`draw_field`), `wgpu_30_surface.rs` (`dx12_idle_cleanup_soon`,
    `clean_up_context`, `schedule_dx12_idle_cleanup`), `lib.rs` (`last_scale_factor_bits`,
    `sweep_group_blur_cache`), `wgpu_30_surface/warm.rs`, marked
    `featherplay patch (change 59)`:
    - `draw_backdrop_blur`: mirrors `draw_cached_bar_blur`'s 1/4 (`sigma >= 16`) and 1/2
      (`8 <= sigma < 16`) downscaled snapshot + `TileMode::Clamp` blur + GPU vibrancy + linear
      upscale path whenever the canvas transform preserves axis alignment (including popover
      `transform-scale`) and `snapshot_active_surface` succeeds, including a `ceil(3 * dev_sigma)`
      blur outset clamped inside surface bounds and exact device-rect blitting; falls back to
      `SaveLayerRec::backdrop` otherwise.
    - `visit_opacity`: when `opacity_item.wraps_backdrop_blur()` is true and `draw_backdrop_blur`
      can snapshot the active root surface directly (`self.bar_blur.is_some() &&
      crate::has_active_surface() && self.canvas.local_to_device_as_3x3().preserves_axis_alignment()`),
      skips `SaveLayerFlags::INIT_WITH_PREVIOUS` and bounds `save_layer` to
      `item_children_bounding_rect`, eliminating the unbounded full-window render-target
      allocation and copy on every fade frame of a frosted popover (such as search suggestions).
    - `SoftwareSurface::render`: installs `ActiveSurfaceGuard` scoped strictly around the frame
      callback (dropping before `surface_borrow` and `with_buffer` return, even on error/panic),
      enabling downscaled backdrop and cached bar blurs in Processor mode.
    - `draw_field`: enables the single-call GPU `draw_atlas` path even when `across == true` by
      horizontally scaling the canvas (`width / fw`), keeping live window resize at 1 GPU draw
      call and 0 per-row texture uploads.
    - `Dx12Swapchain` idle compaction timer: arms `self.idle` (unused by `KeptFrame` in
      `Dx12Swapchain` mode) on presented frames so `clean_up_context` + non-blocking
      `device.poll(Poll)` release unused scratch textures and compact D3D12 heaps after
      `UNUSED_FOR_MS + 500` ms of quiet; stopped on `release_buffer()` and `Drop`.
    - `SHADOW_MASKS` & `RINGS` hardening: clears `SHADOW_MASKS` and `RINGS` on window
      scale-factor change in `lib.rs`, downscales large A8 drop-shadow blurs (`div = 4` for
      `sigma >= 16`, `2` for `8 <= sigma < 16`) with exact `src`/`dst` linear upscaling (warmed
      in `warm.rs`; GPU canvases only since change 61), caps `SHADOW_MASKS` at 10 MB
      oldest-first, and skips caching transient masks during `LIVE_RESIZE` while keeping
      `is_gpu` in the key.
    - Word-timed lyric glow & GPU `group_blur_cache` budget: adds a 16 MB oldest-first GPU byte
      ceiling alongside the 8 MB software cap in `sweep_group_blur_cache`, and renders wide
      `is_glow` ambient auras (`sigma >= 12.0`) at 1/4 res while keeping the tight core at 1/2 res.

60. `lib.rs` (`BehindBarItem`, `BehindBarSnapshot`, `find_bar_blur_item`,
    `walk_behind_bar_items`, `verify_behind_bar_items`, `bar_force_dirty`,
    `render_components_to_canvas`, `mark_dirty_region`), `itemrenderer.rs`
    (`BarBlurRecordState`, `track_behind_bar`, `draw_cached_bar_blur`, `visit_clip`, wrapped
    `ItemRenderer` draw/visit methods), marked `featherplay patch (change 60)`:
    - Fixes stale `CachedBarBlur` when a behind-bar element changes strictly inside
      `cached_bar_blur.device_rect` (row hover, cover load/fade-in, spinner, item
      appear/disappear, window background change, or `mark_dirty_region`) without extending
      outside `device_rect`.
    - During a cached bar blur recompute pass, captures the painter's-order sequence of items
      before `bar_item` intersecting the bar's logical rect (`BehindBarSnapshot::behind_items`),
      the window background brush, and per-item `PropertyTracker<true>`s for behind-bar items
      drawn before `draw_cached_bar_blur` (calling `set_dirty()` on drop so outer
      `PartialRenderer` trackers never lose property subscriptions).
    - When a frame's dirty rects touch `device_rect` without extending outside it, recomputes the
      blur only if the window background, any behind-bar `PropertyTracker`, or the pruned
      back-to-front walk up to `bar_item` changed. Bar-internal updates (seek bar, clock, volume,
      bar buttons) are painted after `bar_item` and keep zero blur recomputations and tiny dirty
      rects.
    Tests: `gpu_frames.rs` (`cached_bar_blur_recomputes_on_behind_bar_change_strictly_inside_bar`,
    `cached_bar_blur_skips_recompute_on_bar_internal_ticks`).

Changes 61–62 win back the software renderer's frame time lost in 0.9.0 (2026-12-02):

61. `itemrenderer.rs` (`render_drop_shadow_mask`), marked `featherplay patch (change 61)`: the
    downscaled drop-shadow masks of change 59 are made only on a GPU canvas; a raster canvas
    keeps the whole A8 mask, as before 0.9.0. Drawing a quarter- or half-size mask scaled up
    with bilinear sampling goes through Skia's raster pipeline on every frame the shadow is
    repainted, where a whole mask is a 1:1 A8 blit; the mask itself is made once and kept in
    `SHADOW_MASKS`. Release, offscreen software at 4K 150 %, against the same build without
    it: the lyrics toggle's worst frame ~12 → ~8 ms (v0.8.1: ~10), the 4K lyrics motion's
    toggle median ~8.2 → ~6.0 ms, the playlist scroll's p95 ~5.85 → ~4.8 ms. Downscaling the
    blur and upscaling it once into a whole cached mask measured the same, so it isn't done.

62. `lib.rs` (`bar_marker_absent`, `render_components_to_canvas`), marked `featherplay patch
    (change 62)`: with no cached frosted bar blur (frosted glass off, which the software
    renderer always is), every frame walked the whole item tree in `find_bar_blur_item`
    (change 60) for a marker that isn't there. After a search finds none, frames skip it
    until a marker is drawn (`bar_blur_used_cell`). A blur made in that frame has no
    behind-bar record, like one made in a whole frame, so the next frame that touches the bar
    makes it again with the search, the bar's rectangle repainted and the record (change 60). Playlist
    scroll at 4K: median ~2.8 → ~2.65 ms on top of change 61.

Change 63 stops the GPU window's redraw at every refresh while DWM shows none of it (2026-12-03):

63. `wgpu_30_surface/dx12.rs` (`Dx12Swapchain::present`, `PresentOutcome::Occluded`,
    `OwnDesktop`, `HiddenHwnd::show`), `wgpu_30_surface.rs` (`GPU_OCCLUDED_PRESENTS`, the DX12
    branch of `WGPUSurface::render`, `verify_dx12_occluded_frames`), marked `featherplay patch
    (change 63)`: a window on a desktop not shown (the measuring scripts' own desktop) or in a
    locked session has `Present` answer `DXGI_STATUS_OCCLUDED`. Change 51 dropped the buffer
    ages on it and ended the frame `DrawOutcome::Occluded`; winit's `draw` asks for a frame
    again on any outcome but `Success`, its frame throttle at every refresh, and with no aged
    buffer and no valid front each of those frames was drawn whole and presented (occluded
    again). On Home, playing, at 240 Hz: 233 frames a second, 491 ms painting, 2.5 % of the
    machine, against 36 for the processor and 0.8.1 (whose wgpu surface, like wgpu-hal, takes
    the status as a success). The status is a success code: the flip happens (the backbuffer
    index moves on) and the buffers keep what was drawn, so an occluded present now counts as
    presented, ages and all, and the frame ends `Success`; frames come only when something
    changes, partial and skipped when empty, as on screen. Frosted glass and change 60 were
    not involved (the same with frosted glass off). Test: `gpu_frames.rs`
    (`occluded_frames_end_drawn_keep_their_ages_and_ask_for_none_again`: a window shown on a
    desktop of its own, its presents occluded; every frame `Success`, ages `[0, 0, 2, 2, 2]`, the
    empty frame presents nothing; before: `frame 0 ended Occluded`), and
    `verify_swapchain_headless` checks the ages whether or not the presents were occluded.

Change 64 lets a start skip the GPU warm-up (2026-12-03):

64. `wgpu_30_surface.rs` (`set_warm_up`), `wgpu_30_surface/warm.rs` (`WARM_UP`,
    `make_prepared_warm`), marked `featherplay patch (GPU, change 64)`: the app can turn off
    change 38's warm-up for a start. It does on every start of a version after the first
    (the app's disk cache of compiled shaders holds a `warmed` mark for it): the window's first
    frame then makes the pipelines it needs from the cached bytecode inside the frame, which
    took 14 ms more there than with the warm-up, where the window had waited 34 ms for the
    warm-up's every kind of draw (release, 2026-12-03). The first opening of the lyrics view
    took the same time either way once its shaders were in the file. The first start of a
    version, and any start after the file started over, still warms up and so fills the file.

Change 65 gives back the GPU heap the full lyrics view kept with its effects on (2026-12-03):

65. `lib.rs` (`seen_gpu_compactions`, `BLURS_LET_GO_AFTER_COMPACTION`,
    `render_components_to_canvas`), marked `featherplay patch (GPU, change 65)`: Skia's D3D12
    allocator (D3D12MA, 64 MB blocks) opens a heap when a page switch needs more than the heaps
    hold, Home's spare textures still kept. Opening the full lyrics view from Home did, and the
    compaction once the spares went (change 44) gave it back with Lyrics glow and depth off but
    not on: the group blurs (change 58) and the bar's blur (change 54), made during the switch,
    were in it, ~1.5 MB of a 64 MB heap. Neither alone held it (each let go of without the other,
    it stayed). The frame after a compaction (`GPU_COMPACTIONS` moved) with group blurs cached
    lets go of both, purges the scratch they leave and syncs, as the compaction does; each is
    made again, the same pixels, the next time its part of the window is drawn (a missing bar
    blur repaints the bar's rectangle). Release, shown at 1920x1245 at 150 % on the measuring
    desktop, playing, full lyrics view: GPU dedicated 166.9 → 102.9 MB, private 297 → 234 MB
    (0.8.1: 113.4 / 250.7); captures of the view paused at the same moment are pixel-identical
    to the build without it (whole window). With frosted glass off the heap stays, the same
    with Lyrics glow and depth off too: another hold, not the effects'. Test: `gpu_memory.rs`
    (then `after_a_compaction_the_lyrics_blurs_go_and_are_made_again_the_same`, since change 67
    `after_a_compaction_the_kept_textures_go_and_the_window_is_drawn_the_same`: the blurs leave
    Skia's cache in the frame after a compaction, 1.2 MB, the lyrics' side is the same pixels
    after they're made again, and it differs from the view without the effects).

Change 66 stops the blurred lyrics lines repainting every frame (2026-12-03):

66. `itemrenderer.rs` (`RenderState::hollow`, the group blur branch of `visit_opacity_inner`
    and an early return at the top of each item's draw call), marked `featherplay patch
    (change 66)`: a group blur (change 55) drawn from its cached image skipped its children,
    so the partial renderer never evaluated their change trackers again. A child drawn through
    it before the group blurred (a lyrics line's text and fill while it was the line playing)
    kept the tracker it had then; the line's next change (its colour, its blur easing in)
    marked it dirty, and as nothing evaluated it again, Slint repainted its rectangle in every
    frame after, for as long as the line stayed blurred: in the full view with Lyrics glow and
    depth on, the lines sung before, merged with the seek line's and the Up next card's into
    one rectangle (2026-12-03: 1.53 Mpx a frame at 1920x1245, all 11 blurred lines blitted).
    Now the group's children are visited "hollow": the partial renderer evaluates their
    trackers, and every draw call (and `visit_clip`, `visit_opacity`, `visit_layer`) returns
    before drawing anything, so nothing of them is drawn twice and the image stays the only
    thing on screen. A child's change still repaints the group: the group's cache tracker,
    read inside the group's own tracker, sees it (change 58). The opacity-0 and alpha-0 paths
    still skip their children (a hidden menu's subtree isn't walked each frame); the full view
    playing has none with a stale tracker. Test: `lyrics_view.rs`
    (`the_playing_full_view_repaints_only_what_moves`: at 4K 150 %, after the lines moved on,
    a frame repaints at most 1 % of the window; 2.76 % at the median without this change).

Change 67 gives back the heap the full lyrics view kept with frosted glass off (2026-12-03):

67. `lib.rs` (the frame after a compaction in `render_components_to_canvas`,
    `BLURS_LET_GO_AFTER_COMPACTION`), `cached_image.rs` (`move_covers`), marked `featherplay
    patch (GPU, change 67)`: change 65 widened. With frosted glass off, opening the full lyrics
    view from Home kept the 64 MB heap with Lyrics glow and depth on or off: change 65 let go
    only of the blurs, and only when there were group blurs, but the heap opened during the
    switch also held covers (their textures, change 40) and the renderer's images, layers and
    shadow masks; which of them landed there changed from run to run (D3D12MA puts a texture in
    the fullest heap with room), and any one kept it. Now the frame after every compaction lets
    go of every texture the renderer keeps (images, layers, box shadows, group blurs, the bar's
    blur, `RINGS` and `SHADOW_MASKS`), frees Skia's resources once the frames in flight are done
    (`free_gpu_resources` between two syncs), copies each cover's texture on the GPU to a new one
    (a render target, drawn with `Src`: the same pixels, covers being opaque) and frees again,
    so the old textures go and every heap left empty with them; D3D12MA keeps one. Reading the
    covers back instead kept a 32 MB read-back heap (shared GPU memory, +34 MB in Task Manager).
    The frame is then drawn whole (`force_screen_refresh`): it makes again what the window shows,
    and every item reads again what it draws, so none whose cache entry went misses its next
    change (dropping a cache entry drops the property tracker its item depended on). Release,
    shown at 1920x1245 at 150 % on the measuring desktop, playing, full lyrics view, frosted glass
    off, three runs each against the published 0.9.0: GPU dedicated 166.9 → 102.9 MB, private
    296.9 → 233.3 MB, Task Manager 159.8 → 159.5 MB; frosted glass on, Home and the processor
    unchanged; the window captured paused 40 s in is pixel-identical (frosted glass on and off).
    Test: `gpu_memory.rs` (`after_a_compaction_the_kept_textures_go_and_the_window_is_drawn_the_same`:
    with frosted glass and the effects off, a frame after a compaction lets go and moves every
    cover, which stays on the GPU, and the lyrics' side is drawn the same; it fails without this
    change, which let go of nothing there).

Change 68 makes a cover's layer again at a new scale (2026-12-04):

68. `lib.rs` (`render_components_to_canvas`, `layer_cache_bytes`), marked `featherplay patch
    (change 68)`: the layer cache (`cache-rendering-hint`: a cover's art at its size, Home's
    band) is cleared when the scale factor changes, as the image, path, shadow and group blur
    caches are (upstream clears those, not this one). A layer is drawn at the scale it was made
    at, and nothing its entry tracks changes when only the scale does: moved to a screen of
    twice the scale with the same logical size, Home kept 2 of its 28 layers at the old scale
    (drawn at half their size, their pixels held beside the new ones). The cache is otherwise
    bounded by what's on screen: covers that take a layer live in `ListView`s and a shelf's
    other pages draw without one (`ui/parts/covers.slint`), so the page shown holds 1-16 layers,
    0.01-5.3 MB at 4K at 150 % (offscreen, software and GPU, 2026-12-04), and a page left
    takes its layers with it. A frame pays one dirty check. Test: `layer_scale.rs`
    (`layer_cache_bytes` counts them).

Change 69 lets go of the fonts nothing draws with (2026-12-04):

69. `font_cache.rs` (`release_fonts`, `font_cache_len`), `lib.rs` (the exports), marked
    `featherplay patch (change 69)`: the app can let go of the typefaces of font files nothing
    draws with any more. `FONT_CACHE` keeps up to 64 typefaces, each holding its file's data and
    DirectWrite's and Skia's structures for it, and never let go of one: a title in another
    script left its fallback fonts (Yu Gothic, Microsoft YaHei, Malgun Gothic, Segoe UI Emoji,
    Nirmala UI...) behind for the rest of the run. `release_fonts` drops a file's typefaces when
    nothing besides this cache holds the file (the shaped text of a live element holds its
    runs' fonts: the text layout cache, change 27) and the app doesn't name it. The app calls it
    once its window has shown nothing for 30 s (`apps/featherplay/src/fonts.rs`, `let_go`),
    naming the UI's own families. Offscreen, software, 1650x1140 at 150 %, debug, two runs each
    (2026-12-04): a title in six scripts played, then a Latin one, hidden 31 s: 16 typefaces to
    6, private 38.3-38.5 to 36.8-36.9 MB; the first frame after the restore the same (278-336
    against 308-312 Mcycles). With the scripts on screen when it hid, all 16 stay and the restore
    is unchanged; dropping them anyway (an earlier version kept only the UI's families) cost the
    first frame back 50-90 ms making them again. Test: `fonts_let_go.rs`.

Change 70 removes the snap in group text blur fades (2026-12-08):

70. `itemrenderer.rs` (`group_blur_sentinel`, `visit_opacity_inner`, `render_group_blur_image`),
    marked `featherplay patch (change 55 & 70)`: lowers the group-blur activation cutoff from
    `0.5 px` to `0.05 px` (with physical `sigma >= 0.05`) so `LyricLine.dof-blur` eases
    continuously from crisp instead of jumping at `0.5 px` (1.0 px physical at 200% DPI), and
    raises the non-glow half-resolution threshold from `sigma >= 2.0` to `sigma >= 4.0` so
    distance-1/2 lines stay full resolution across their entire `0 <-> 1.4 px` transition.
    Test: `lyrics_view.rs`. The second half (the `4.0` threshold) went with change 72.

Change 71 lets go of a hidden window on Wayland (2026-12-10):

71. `lib.rs`, `suspend`, marked `featherplay patch (change 71)`: also drops `window_handles`,
    the handles the GPU patches keep so `resize` can make a surface again. They hold the winit
    window, and on Wayland Slint hides a window by suspending the renderer and dropping that
    window: kept alive, it stayed on screen. Closing to the tray left the window up, and KDE's
    log-out, which closes every window and waits for it to go, waited and then offered "Log Out
    Anyway". `set_window_handle` (a new window) brings new handles. Test: `tests/suspend.rs`.

Change 72 blurs the lyrics' text at half resolution again, its text drawn whole (2026-12-10):

72. `itemrenderer.rs` (`render_group_blur_image`, `blur_at_half_resolution`), `lib.rs`
    (`group_blur_images`), marked `featherplay patch (change 72)`: a text group blur (a lyrics
    line's depth of field) of `sigma >= 2.0` physical px draws its children into a surface of
    its whole size, then shrinks and blurs them into one of half its size per axis (bilinear in,
    `sigma` less `0.75 px^2` of variance for the two resamplings, `TileMode::Decal`); the cached
    half-size image is drawn back bilinear as before. Glows keep drawing their children at half
    size. Before change 70 a text blur drew its children at half size from `sigma 2`: text drawn
    small comes out heavier and sharper (7 % more light than the same text drawn whole and
    shrunk), so an easing blur jumped where it crossed 2 px (4x the change of the frames beside
    it, at 100 %). Change 70 kept text blurs whole up to `sigma 4`, which still jumped there (at
    150 % and 200 %, 3-4x) and made the line changes' blurs 2.3 times the pixels of 0.9.2's,
    the full-resolution Gaussian being the costly pass: the 4K lyrics view painted 104 -> 127.5
    ms/s while a synced song played (`measurements/quiet-1210`). Now a frame changes a blurred
    line at most about twice as much as the frames beside it, as the blur's own ease does
    (offscreen on the GPU, 100/150/200 %), and the half-size blurs are 0.9.2's: at 4K 150 %
    over eight line changes the blur passes cover 31 Mpx whole (the fades' tail under 2 px)
    and 33 Mpx at half, against change 70's 96 and 17 and 0.9.2's 15 and 33; the surfaces the
    text is drawn into come to 164 Mpx against 0.9.2's 49 (glyphs only, no kernel). (Counted
    before `LyricLine.heavy-set`, which leaves out a third of those redraws.) `group_blur_images` lists the kept
    blurs for tests. Test: `lyrics_blur.rs` (`the_depth_blur_eases_without_a_jump_and_rests_at_half_resolution`:
    each kept text blur of 2 px or more is half its size, and no 4 ms frame of a line change
    changes the third to fifth lines more than 2.5 times both frames beside it; change 70
    fails it).

## Dropped on the move to 1.19 (2026-11-25)

- **1.** `wgpu-30` out of the default features: featherplay's `slint` feature is now
  `renderer-skia-software` (1.19), which reaches this crate through winit's
  `renderer-skia-software` with `softbuffer` only; nothing turns the defaults on, so wgpu
  stays out (`cargo tree -i wgpu-core` prints nothing for the Windows and Linux targets).
  The `gpu` feature (change 29) turns them on again, on purpose, for the Windows release.
- **2.** The wgpu stub constructors (`default_direct3d`, `default_wgpu_30`, `default_vulkan`): 1.19's
  winit backend calls them only with a GPU Skia feature on.
- **3.** The destroyed component's layers freed: 1.19's `free_graphics_resources` does it (#13769).
- **20.** Fonts read in place: 1.19 reads them with `Data::new_with_owner` (#14398): no copy, and the
   blob lives as long as Skia's data.
- **21.** The text read in `draw_text`: 1.19's text layout cache updates an entry in place and keeps
   the entries through a sweep, so whatever depended on one keeps being notified.
- **23.** App images read in place (`CachedSkImage`): 1.19 wraps an app's pixel buffer with
   `Data::new_with_owner` (`shared_pixel_data`), one copy and no `unsafe`.

## Platforms

Which changes are Windows-specific (2026-11-11). Only code that is Win32's or would behave
wrongly elsewhere is gated; renderer logic that is the same on every target stays on. The
crate compiles on Linux (x11 and wayland softbuffer, Skia software) with the features
featherplay uses.

| Change | Neutral or Windows | Gated? | Why |
|---|---|---|---|
| 4 `PRESENTED_PIXELS` | Neutral | No | One relaxed atomic add per present; only Windows code reads it, but counting is right everywhere. |
| 5 zero-size `resize` lets go | Neutral | No | Clearing the caches is the same everywhere; the buffer's release is a softbuffer resize to 1×1, which frees Win32's DIB at once and elsewhere at most what softbuffer frees on a resize. Only featherplay calls it. |
| 6 whole-pixel upright clips | Neutral | No | Skia rasterising. |
| 7 layers in the canvas's format, opaque ones copied | Neutral | No | The window's canvas is BGRA on every target (upstream's softbuffer surface). |
| 8 small borders as cached images | Neutral | No | Skia rasterising. |
| 9 `NOTDEF_GLYPHS` | Neutral | No | Counts boxes whatever the font manager. |
| 10 `coalesce_damage` | Neutral | No | Measured on Win32 (one BitBlt a rectangle), but a merge never covers more pixels, so it is never worse on X11 or Wayland; `src/offscreen.rs` uses it too. |
| 11 opacity layer at its children's bounds | Neutral | No | Skia rasterising. |
| 12 kept layer drawn with the opacity's alpha | Neutral | No | Skia rasterising. |
| 13 shadow under an opaque background skipped | Neutral | No | Skia rasterising. |
| 14 variations from the base typeface | Neutral | No | Measured with DirectWrite; `clone_with_arguments` works on FreeType typefaces too. |
| 15 buffer kept through a live resize | Windows | Yes, `cfg!(windows)` in `SoftbufferRenderBuffer` | Win32's DIB per size and WM_ENTERSIZEMOVE; on Wayland a buffer larger than the window would grow it. `LIVE_RESIZE` and `buffer_size` stay for the offscreen surface. |
| 16 no OpenGL surface | Neutral | No | featherplay asks for `skia-software` on every target; without the `opengl` feature no target has the OpenGL surface (since 2026-11-20; before, Windows only). |
| 17 shadows from colourless masks | Neutral | No | Skia rasterising and a cache. |
| 18 no SVG renderer | Neutral | No | A Cargo feature and a `cfg(any())` arm. |
| 19 no layer at alpha 0 | Neutral | No | Skia rasterising. |
| 22 no GPU flush or recording context | Neutral | No, `any(feature = "opengl", skia_backend_wgpu)` | Without wgpu (`renderer-skia-software`) and the OpenGL surface (change 16) no target has a GPU surface, so there's no GPU context to flush or record with. |
| 24 the field drawn from a bank of rows | Neutral | No | Every window surface featherplay draws on is `BGRA8888` (softbuffer on Windows, Wayland and X11, and the offscreen buffer), and the rows are Skia draws. |
| 25 the field's tone as it's copied | Neutral | No | Skia draws. |
| 26 an image's size read only for an SVG | Neutral | No | Property tracking, the same everywhere. |
| 27 text layout cache kept across `clear_graphics_caches` | Neutral | No | Text layout caching is the same everywhere. |
| 28 the "…" in its run's weight | Neutral | No | Text drawing, the same everywhere. |
| 29 the GPU renderer | Windows | By featherplay's `gpu` feature, which only a Windows build may turn on (`apps/featherplay/src/lib.rs`) | The code compiles everywhere and does nothing without a GPU surface factory; Linux keeps software (Vulkan or OpenGL there is untried). |
| 30 a frame's own animations recorded | Neutral | No | Property tracking, the same everywhere. |
| 31 GPU stack prepared ahead, smaller view heap | Windows | By the `gpu` feature, as 29 | `prepare_gpu`'s thread and `WGPUSurface::new`; software has no wgpu device. |
| 32 the field's rows in one draw on the GPU | Neutral | No | Taken only on a GPU canvas; software draws as change 24 does. |
| 33 a GPU frame past the partial renderer | Neutral | No | Taken only on a surface that draws whole frames; software keeps it. |
| 34 one GPU frame queued | Windows | By the `gpu` feature, as 29 | The window's wgpu surface; software has no swapchain. |
| 35 no optional wgpu feature, FXC | Windows | By the `gpu` feature, as 29 | The GPU's device; the compiler option is D3D12's. |
| 36 no indirect-call validation | Windows | By the `gpu` feature, as 29 | The GPU's device. |
| 37 no internal MSAA on D3D12 | Windows | `target_family = "windows"` (the D3D12 module), reached by the `gpu` feature | Skia's D3D12 context. |
| 38 the GPU warm-up | Windows | By the `gpu` feature, as 29 (`prepare_gpu`'s thread) | The GPU's device and Skia's D3D12 context. |
| 39 the GPU's kept frame | Windows | By the `gpu` feature, as 29 | The window's wgpu surface; `frame_damage` and `covered_area` are neutral and do nothing without it. |
| 40 covers kept once on the GPU | Neutral | No | A cover is a `Cover` only while the app says its window draws on the GPU; without a GPU backend it has no texture and draws as `Image::from_rgba8`. |
| 41 Skia's spare GPU textures let go of | Windows | By the `gpu` feature, as 29 | The window's wgpu surface. |
| 42 a hidden GPU window's memory freed | Windows | By the `gpu` feature, as 29 | The window's wgpu surface. |
| 43 a GPU frame's rectangles without a stencil | Neutral | No | Taken only on a GPU canvas; software clips as before. |
| 44 Skia's GPU heaps compacted | Windows | By the `gpu` feature, as 29 | The window's wgpu surface and the GPU's device. |
| 45 an idle GPU window's kept frame let go of | Windows | By the `gpu` feature, as 29 | The window's wgpu surface. |
| 46 offscreen GPU screen remade after release, `is_cover_on_gpu` | Windows | By the `gpu` feature, as 29 | `new_screen` is wgpu's; `is_cover_on_gpu` is neutral and returns false without a GPU texture. |
| 47 `GLYPH_SCRATCH` reused in `draw_glyph_run` | Neutral | No | Per-run glyph scratch buffers, the same everywhere. |
| 48 `SHADOW_MASKS` `is_gpu` key, skip `draw_cached_ring` on GPU | Neutral | No | `is_gpu_canvas` is gated as change 22 and returns false in software-only builds. |
| 49 `FIELD_ATLAS_SCRATCH`, lazy `Field::rows` | Neutral | No | Atlas scratch and lazy raster rows apply cleanly on all platforms. |
| 50 `SoftwareSurface` `AlphaType::Premul` when translucent | Neutral | No | Matches Skia's premultiplied alpha contract on translucent windows everywhere. |
| 51 direct DXGI `FLIP_SEQUENTIAL` swapchain (age 2, no kept frame) | Windows | `target_family = "windows"` and the `gpu` feature | DirectComposition + DXGI `IDXGISwapChain3`; offscreen age-2 screen compiles under `gpu` only. |
| 52 `BackdropBlur` `TileMode::Clamp`, GPU text glow, blur warm-up | Neutral (`warm.rs` Windows GPU) | `warm.rs` under the `gpu` feature; `itemrenderer.rs` un-gated | Skia `image_filters::blur` works identically on GPU and software canvases; warm-up runs only in `wgpu_30_surface/warm.rs`. |
| 53 persistent-HWND DX12 detach, deterministic `WGPUSurface::drop`, forced zero-resize drop, gated blur warm-up | Windows (GPU) / Neutral (`lib.rs` hook) | `dx12.rs` & `wgpu_30_surface.rs` under `gpu`/Windows; `lib.rs` hooks un-gated | DirectComposition detach is Windows D3D12 only; `drop_gpu_on_next_zero_resize` and `warm_visual_effects` compile everywhere as no-ops without `wgpu-30`. |
| 54 cached frosted bar backdrop (`CachedBarBlur`, `ActiveSurfaceGuard`) | Neutral | `ActiveSurfaceGuard` wired in `wgpu_30_surface.rs` and `lib.rs` | Captures strictly `device_rect` (zero outset above the bar) with `TileMode::Clamp` and merges dirty passes intersecting the bar into a single bounding pass; falls back cleanly to plain `background` when no active surface is present. |
| 55 single-pass group blur / glow (`visit_opacity` sentinel) | Neutral | No | Standard Skia `new_surface` + `image_filters::blur` (`TileMode::Decal`), identical on GPU and software canvases. |
| 56 `discard_prepared_gpu`, `clear_field_scratch`, `purge_all_caches` | Windows (GPU) / Neutral | `discard_prepared` under `wgpu-30`; cache purges un-gated | Discards any unused `PREPARED` / `WARMED` GPU device on `clear_surface` and shared-device reuse so no orphaned D3D12 device pins RAM across repeated hides; purges Skia CPU caches and atlas scratch on hide. |
| 57 skip empty-dirty-region frames & presents, `waitable_acquired`, cache budgets (96 MB GPU / 8 s scratch / 16 MB CPU) | Neutral (`dx12.rs` Windows GPU) | `dx12.rs` & `wgpu_30_surface.rs` under `gpu`/Windows; `lib.rs` & `software_surface.rs` un-gated | Avoids D3D12 submission/Present and GDI BitBlt when nothing in the window changed; prevents DXGI waitable semaphore leak on skipped frames; bounds Skia GPU/CPU cache ceilings. |
| 58 solid-color fast path, stack stops, hollow-border culling, zero-alloc image fit / dash guard, cached vibrancy & group blur, quarter-res bar blur, `warm.rs` alignment | Neutral (`warm.rs` Windows GPU) | `warm.rs` under `gpu`; `itemrenderer.rs` & `lib.rs` un-gated | Pure Skia rendering and `ItemCache` optimizations that behave identically on GPU and software canvases. |
| 59 downscaled `BackdropBlur` & A8 drop shadows, bounded frosted-popover `visit_opacity`, software `ActiveSurfaceGuard`, `across` GPU `draw_atlas`, `Dx12Swapchain` idle compaction timer, `SHADOW_MASKS`/`group_blur_cache` byte budgets, quarter-res wide lyric glow aura | Neutral (`Dx12Swapchain` timer & `warm.rs` Windows GPU) | `dx12_idle_cleanup_soon` & `warm.rs` under `target_family = "windows"` / `gpu`; renderer & software paths un-gated | Skia raster/GPU blur downscaling, bounded frosted-popover layers, cache budgets, and `ActiveSurfaceGuard` apply on every platform; the `Dx12Swapchain` compaction timer is Windows DX12 only. |
| 60 behind-bar invalidation for `CachedBarBlur` (`BehindBarSnapshot`, `BarBlurRecordState`, painter's-order walk & per-item trackers) | Neutral | No | Pure Slint item-tree traversal and `PropertyTracker` checks, identical on GPU and software surfaces. |
| 63 an occluded DX12 present counts as presented | Windows | `target_family = "windows"` and the `gpu` feature, as 51 | `DXGI_STATUS_OCCLUDED` from the DirectComposition swapchain; the test's own desktop is Win32's. |
| 65 the frame after a compaction lets go of the group blurs and the bar blur | Neutral (GPU) | `skia_backend_wgpu` (the counter it reads is `wgpu_30_surface`'s) | The heap it gives back is D3D12MA's on Windows; on Vulkan and Metal it costs one remake of the blurs after a compaction. |
| 66 a cached group blur's children visited hollow | Neutral | No | Slint's partial renderer and `PropertyTracker`s, the same on every surface; nothing is drawn. |
| 68 layers cleared on a new scale factor | Neutral | No | Slint's item caches, the same everywhere. |
| 69 typefaces of unused font files let go of | Neutral | No | Skia's typefaces and fontique's blobs; on Linux FreeType's structures instead of DirectWrite's. |
| 70 smooth group-blur cutoff (0.05 px) and DoF half-res threshold (4.0 px) | Neutral | No | Pure Skia blur rendering thresholds, identical on GPU and software canvases. |
| 71 `suspend` drops the window handles | Neutral | No | Only Wayland (or `SLINT_DESTROY_WINDOW_ON_HIDE`) hides through `suspend`; elsewhere it runs when a window goes for good. |

## Why

The renderer's own code is what these changes are in, so the copy stays for as long as they do.
Several are offered upstream (see the 1.19 upgrade's notes): 6, 7, 10, 11, 12, 13, 14, 16
with 22, 18, 19, 28. Without 18 (and the winit copy's change 3) about 1.5 MB of SVG code comes back;
without 16 and 22, Skia's GPU backend (about 1.8 MB) in a build without the `gpu` feature.

Licence: unchanged, see `LICENSES/` (featherplay uses Slint under the Royalty-free 2.0
licence, which allows modified copies).

## Redo it on a Slint upgrade

1. Copy the new `i-slint-renderer-skia-<version>/` from the cargo registry
   (`$CARGO_HOME/registry/src/index.crates.io-*/`) over this folder, keeping this file.
   Delete `.cargo-ok` and `Cargo.lock` (a path dependency's lock file is never read).
2. Port the `featherplay patch` blocks: a three-way merge per file works well (base: the old
   published crate; ours: this folder before the copy; theirs: the new crate;
   `git merge-file`), then each conflict by hand.
3. Keep change 4 (or an equivalent the frame log can read), change 5, changes 6–8 and 10–15
   unless the new renderer already does the same (then check `scroll_frames.rs` still passes
   optimised), change 16 (the exe's size shows whether Skia's GPU backend came back), change 17
   unless the new box shadow cache leaves the colour out of its key (`memory.rs`' glow test
   shows it), change 18 (the exe's size shows whether resvg came back), change 19 unless the
   new `visit_opacity` already skips a layer at alpha 0 (`render_surface.rs` checks the
   frames), and change 22: find every use of the GPU context (`gr_context`,
   `recording_context()`, `direct_context()`, `DirectContext`) the new `lib.rs` and
   `itemrenderer.rs` make outside the OpenGL and wgpu surfaces and gate it the same way (the
   exe's size shows whether Ganesh came back); and change 24, unless the new renderer draws a
   scaled image at a copy's cost (`what_the_field_costs` in `src/follow/backdrop.rs` shows
   it), with change 25 (`home_field.rs` checks the dimmed band), and change 26 unless the new
   `draw_image_impl` no longer reads `target_size` for images that aren't SVG (`scroll_frames.rs`
   checks Related at rest), and change 27 unless the new text layout cache keeps its
   dependents notified across `clear_all` (`text_sizes.rs` checks it), and change 28 unless the
   new `draw_text` draws the ellipsis with its run's variations (`elision_weight.rs` checks it),
   and change 29 (`drawing.rs` checks the app's side; a `gpu` build run with the perf
   harness's `renderer` and `minimize` steps checks the switch and the release), change 30
   (`desktop_lyrics.rs` reads it offscreen; the winit copy's change 7 is withdrawn), change 31
   (`prepare_gpu`, smaller view heap and `FEATHERPLAY_GPU_FAIL`), change 32 (one `draw_atlas`
   for the field on a GPU canvas), change 33 (skip the partial renderer when a GPU surface
   draws whole frames), changes 34–37 unless upstream sets frame latency 1, asks for no
   optional wgpu features with FXC on D3D12, leaves out `VALIDATION_INDIRECT_CALL` and turns
   off Skia's internal MSAA on D3D12, change 38 (`wgpu_30_surface/warm.rs`, checked by
   `cargo nextest run -p i-slint-renderer-skia -p featherplay --features featherplay/gpu --test gpu_warm`),
   change 39 unless the new wgpu surface draws partially itself (`gpu_frames.rs` with
   `--features gpu` checks it), change 40 unless the new image cache lets a renderer drop an
   image's pixels once it's on the GPU (`covers_once.rs` with `--features gpu` checks it),
   change 41 unless the new wgpu surface purges Skia's unused resources itself (`gpu_frames.rs`
   checks it), changes 42–45 (hidden GPU memory freed on hide, multi-rect partial GPU frames
   without a stencil, GPU heap compaction and `MemoryHints::Manual`, idle kept frame released
   after 2 s; `gpu_memory.rs` and `gpu_frames.rs` with `--features gpu` check them), and
   change 46 (offscreen GPU screen remade after the 30 s release and `is_cover_on_gpu`;
   `restore_frames.rs` with `--features gpu` checks it), changes 47–50 (reused glyph/atlas
   scratch buffers, `is_gpu` shadow-mask key, lazy raster `Field::rows`, `AlphaType::Premul` on
   translucent software windows), change 51 (direct DXGI `FLIP_SEQUENTIAL` swapchain with
   buffer age 2 and `FEATHERPLAY_GPU_KEPT_FRAME=1` fallback; `gpu_frames.rs`, `backdrop_frames.rs`
   and `gpu_memory.rs` with `--features gpu` check it), change 52 (`BackdropBlur`
   `TileMode::Clamp`, `draw_text` dual-layer Gaussian glow for `Outside` stroke `>= 2px`, and blur
   shader warm-up in `warm.rs`), and changes 53–60 (persistent-HWND DX12 detach & deterministic
   `WGPUSurface::drop`, cached quarter-res frosted bar backdrop with exact behind-bar
   invalidation, cached single-pass group
   blur/glow, `discard_prepared_gpu` & cache purges on hide, empty-dirty-region frame skipping
   with `waitable_acquired` and cache budgets, solid-color fast path, stack gradient stops,
   hollow-border culling, zero-alloc image fit & dash guard, cached vibrancy filter, `warm.rs`
   alignment, downscaled `BackdropBlur` & A8 drop shadows, bounded frosted-popover
   `visit_opacity`, software `ActiveSurfaceGuard`, `across` GPU `draw_atlas`, `Dx12Swapchain`
   idle compaction timer, `SHADOW_MASKS` 10 MB and GPU `group_blur_cache` 16 MB budgets, and
   quarter-res wide lyric glow aura; `gpu_warm`,
   `gpu_frames.rs`, `gpu_memory.rs`, `restore_frames.rs`, `paused_idle.rs` and `lyrics_view.rs`
   check them), change 63 (an occluded DX12 present counts as presented; `gpu_frames.rs`
   with `--features gpu` checks it), changes 65 and 67 (the textures let go of and the
   covers moved after a compaction, then a whole frame; `gpu_memory.rs` with `--features gpu`
   checks it), and change 66 unless the new renderer
   draws a cached group's children through the partial renderer some other way
   (`lyrics_view.rs` checks the repainted share), change 68 unless the new renderer clears the
   layer cache on a scale change (`layer_scale.rs` checks it), change 69 unless the new font cache
   lets go of unused typefaces itself (`fonts_let_go.rs` checks it).
4. Bump the `=x.y.z` pins in the workspace `Cargo.toml`, check `cargo tree -i wgpu-core`
   prints nothing without the `gpu` feature, build (Windows and Linux, see Platforms) and measure the release exe.

If Slint ever takes these changes upstream, delete this folder and the `[patch.crates-io]`
entry.
