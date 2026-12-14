//! Compiles the Slint UI, renders the Tri-vane logo into `featherplay.ico` and its light
//! variant into `featherplay-light.ico` in `OUT_DIR` (`chrome::set_icon` picks one at runtime
//! by the taskbar's theme) and embeds the dark `.ico` into the exe as its icon resource,
//! which Explorer shows, with the exe's manifest (`MANIFEST`). Both logos also go to `installer-small{,-light}.png` and
//! `installer-panel{,-light}.png`, the installer's wizard images. For Linux the dark logo
//! goes to `hicolor/<size>.png` as well, the icons the Linux packages install.
//!
//! The translations in `po/<lang>/LC_MESSAGES/featherplay.po` are bundled twice: Slint
//! compiles them into the UI's `@tr` strings, and `catalog.rs` in `OUT_DIR` holds them for
//! the strings Rust shows (`featherplay_core::i18n`, loaded by `src/language.rs`), those
//! alone. Only a debug build has the test language's strings, in both.
#![allow(
    clippy::print_stdout,
    reason = "cargo reads a build script's instructions from its stdout"
)]

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};

/// The test language (`src/language.rs`), every string in brackets, for the tests and
/// Settings' list in debug builds.
const PSEUDO: &str = "qps-ploc";

/// Icon sizes and the drawing each one is rendered from: the 16 and 24 px drawings are
/// tuned for their size; 20 px uses the 24 px drawing, 32 px and up the master.
const SIZES: [(u32, &str); 6] = [
    (16, "-16"),
    (20, "-24"),
    (24, "-24"),
    (32, ""),
    (48, ""),
    (256, ""),
];

/// The exe's manifest: every heap of the process, the CRT's that Skia, DirectWrite and the
/// driver allocate from included, is a segment heap (Windows 10 2004 and later; older ones
/// ignore it), which keeps less free memory committed than the default heap. Nothing else:
/// the DPI awareness stays winit's call at start, and no `supportedOS` changes what Windows
/// tells the app about its version.
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings xmlns:ws2020="http://schemas.microsoft.com/SMI/2020/WindowsSettings">
      <ws2020:heapType>SegmentHeap</ws2020:heapType>
    </windowsSettings>
  </application>
</assembly>
"#;

/// The Linux icon's sizes (the hicolor theme's usual ones), drawn the same way: 22 px from
/// the 24 px drawing.
const LINUX_SIZES: [(u32, &str); 9] = [
    (16, "-16"),
    (22, "-24"),
    (24, "-24"),
    (32, ""),
    (48, ""),
    (64, ""),
    (128, ""),
    (256, ""),
    (512, ""),
];

fn main() {
    let out = std::env::var("OUT_DIR").expect("OUT_DIR");
    let debug = std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some();
    // No default context: a string means one thing wherever it's used, unless its `@tr`
    // names a context (`"verb" => "Like"`); `po/update.sh` extracts them the same way.
    // Slint always gets a bundle: with none, each `@tr` compiles to a call that builds its
    // strings at runtime, and the exe came out 188 KB larger than with the bundle's string
    // table (2026-11-07). A release build never selects the test language (its catalogue
    // below leaves it out), so its bundle has every other language and the test language
    // with no strings.
    let po = if debug {
        PathBuf::from("po")
    } else {
        stub_po(Path::new(&out))
    };
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_bundled_translations(po)
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config).expect("compile ui/app.slint");

    println!("cargo:rerun-if-changed=ui/logo");
    println!("cargo:rerun-if-changed=po");
    // The catalogue is what `language` offers and picks from, so a release build leaves the
    // test language out of it.
    let languages = languages(Path::new("po"), debug);
    std::fs::write(Path::new(&out).join("catalog.rs"), catalog(&languages))
        .expect("write catalog.rs");
    let ico = Path::new(&out).join("featherplay.ico");
    std::fs::write(&ico, icon("tri-vane")).expect("write icon");
    let light = Path::new(&out).join("featherplay-light.ico");
    std::fs::write(&light, icon("tri-vane-light")).expect("write light icon");
    // The installer's wizard images (packaging/windows/featherplay.iss): the small one for
    // the top corner, and the logo centred on a clear 164:314 panel for the finish page
    // (the size Inno recommends for 200 % scaling). The light logo for Windows' light mode,
    // the dark one for dark mode, as for the taskbar.
    for (name, svg) in [("", "tri-vane"), ("-light", "tri-vane-light")] {
        let master = Path::new("ui/logo").join(format!("{svg}.svg"));
        let small = Path::new(&out).join(format!("installer-small{name}.png"));
        std::fs::write(&small, render(&master, 256)).expect("write installer-small.png");
        let panel = Path::new(&out).join(format!("installer-panel{name}.png"));
        std::fs::write(&panel, render_on(&master, (430, 824), 192))
            .expect("write installer-panel.png");
    }

    // Linux: the icon at the freedesktop sizes, `hicolor/<size>.png`, which
    // packaging/linux/build-linux.sh installs into share/icons/hicolor beside the SVG.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        let dir = Path::new(&out).join("hicolor");
        std::fs::create_dir_all(&dir).expect("create hicolor");
        for (size, drawing) in LINUX_SIZES {
            let svg = format!("ui/logo/tri-vane{drawing}.svg");
            std::fs::write(
                dir.join(format!("{size}.png")),
                render(Path::new(&svg), size),
            )
            .expect("write a hicolor icon");
        }
    }

    let target = |key: &str| std::env::var(key).unwrap_or_default();

    // Windows, GPU build: Direct3D's DLLs (Skia's imports) load at the first call into them,
    // so a window drawn by the processor never loads them. FXC (`d3dcompiler_47.dll`) isn't
    // imported at all: the exe's own `D3DCompile` (main.rs) loads it at the first compile.
    if target("CARGO_CFG_TARGET_ENV") == "msvc" && std::env::var_os("CARGO_FEATURE_GPU").is_some() {
        for dll in ["d3d12.dll", "dxgi.dll"] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}");
        }
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }

    // Release: fold identical functions into one. rustc passes /OPT:REF,NOICF to link.exe
    // by default on MSVC, so /OPT:ICF turns ICF back on; Linux x86_64 uses rust-lld
    // (0.3 MB less, 2026-11-13), whereas aarch64 links with the system's ld, which has no
    // `--icf`.
    if target("CARGO_CFG_TARGET_ENV") == "msvc" && target("PROFILE") == "release" {
        println!("cargo:rustc-link-arg-bins=/OPT:ICF");
    }
    if target("CARGO_CFG_TARGET_OS") == "linux"
        && target("CARGO_CFG_TARGET_ARCH") == "x86_64"
        && target("PROFILE") == "release"
    {
        println!("cargo:rustc-link-arg-bins=-Wl,--icf=all");
    }

    // Resource ID 1 is the first icon group, the one Explorer and the shell pick; type 24 ID 1
    // is the exe's manifest, which Windows reads as the process starts.
    let rc = Path::new(&out).join("featherplay.rc");
    let manifest = Path::new(&out).join("featherplay.manifest");
    std::fs::write(&manifest, MANIFEST).expect("write manifest");
    let path = |p: &Path| p.display().to_string().replace('\\', "/");
    let (ico_path, manifest_path) = (path(&ico), path(&manifest));
    std::fs::write(
        &rc,
        format!("1 ICON \"{ico_path}\"\n1 24 \"{manifest_path}\"\n"),
    )
    .expect("write rc");
    embed_resource::compile_for(&rc, ["featherplay"], embed_resource::NONE)
        .manifest_optional()
        .expect("compile the icon and manifest resources");
}

/// Per (context, id): the plural id ("" for none) and the forms in each language (`None`
/// where it isn't translated).
type Entries = BTreeMap<(String, String), (String, Vec<Option<Vec<String>>>)>;

/// A `po` folder in `out` for a release build's UI: every language under `po` as it is, and
/// the test language with no translations (so the folder never lacks the one language Slint
/// needs to make a bundle).
///
/// Slint has cargo rerun this script when a file it read is newer than the script's last
/// run, and these files are read. Written anew on every run, each would be newer than that
/// run's start, so every release build after it reran the script and recompiled the crate
/// (~6 min with fat LTO). So a file is only written when its contents change, and is dated
/// like what it comes from: its language's `.po`, or this script for the stub.
fn stub_po(out: &Path) -> PathBuf {
    let po = out.join("po-release");
    let languages = languages(Path::new("po"), false);
    if let Ok(entries) = std::fs::read_dir(&po) {
        for entry in entries.filter_map(|e| e.ok()) {
            let name = entry.file_name();
            if name != PSEUDO && !languages.iter().any(|l| l.file_name() == Some(&name)) {
                std::fs::remove_dir_all(entry.path()).expect("clear a language from po-release");
            }
        }
    }
    for lang in &languages {
        let source = lang.join("LC_MESSAGES/featherplay.po");
        let data = std::fs::read(&source).expect("read a featherplay.po");
        let dir = po.join(lang.file_name().expect("name")).join("LC_MESSAGES");
        write_dated(&dir.join("featherplay.po"), &data, &source);
    }
    let header = format!(
        "msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\
         \"Language: {PSEUDO}\\n\"\n\"Plural-Forms: nplurals=2; plural=(n != 1);\\n\"\n"
    );
    let stub = po.join(PSEUDO).join("LC_MESSAGES/featherplay.po");
    write_dated(&stub, header.as_bytes(), Path::new("build.rs"));
    po
}

/// Writes `data` to `path` unless it holds them already, dated as `like` is.
fn write_dated(path: &Path, data: &[u8], like: &Path) {
    if std::fs::read(path).is_ok_and(|old| old == data) {
        return;
    }
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("create po-release");
    std::fs::write(path, data).expect("write a featherplay.po");
    let date = std::fs::metadata(like)
        .and_then(|m| m.modified())
        .expect("date a featherplay.po");
    std::fs::File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(date))
        .expect("date a featherplay.po");
}

/// The language folders under `po`, sorted by name as Slint orders them; the test
/// language only `with_pseudo`.
fn languages(po: &Path, with_pseudo: bool) -> Vec<PathBuf> {
    let mut dirs: Vec<_> = std::fs::read_dir(po)
        .expect("read po/")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.join("LC_MESSAGES/featherplay.po").exists())
        .filter(|p| with_pseudo || !p.ends_with(PSEUDO))
        .collect();
    dirs.sort();
    dirs
}

/// The (context, id) of every string the Rust side marks (`tr!`, `trn!`), from where the
/// template says each is used: the strings only the window's `@tr` uses (more than 40 % of
/// them) are Slint's bundle's alone, as nothing could look them up here. The template is
/// kept up to date by `po/update.sh` (the test `the_pot_holds_every_marked_string`).
fn rust_strings(pot: &Path) -> std::collections::BTreeSet<(String, String)> {
    let file = rspolib::pofile(pot).unwrap_or_else(|e| panic!("parse {}: {e}", pot.display()));
    file.entries
        .iter()
        .filter(|e| e.occurrences.iter().any(|(f, _)| f.ends_with(".rs")))
        .map(|e| (e.msgctxt.clone().unwrap_or_default(), e.msgid.clone()))
        .collect()
}

/// The Rust source of a `featherplay_core::i18n::Catalog` with the languages in `dirs` and
/// every translated string the Rust side marks (`rust_strings`), sorted by (context, id) for
/// the lookups' binary search.
fn catalog(dirs: &[PathBuf]) -> String {
    use rspolib::prelude::*;

    let mut languages = String::new();
    let mut entries = Entries::new();
    let rust = rust_strings(Path::new("po/featherplay.pot"));
    for (i, dir) in dirs.iter().enumerate() {
        let code = dir
            .file_name()
            .expect("name")
            .to_string_lossy()
            .into_owned();
        let path = dir.join("LC_MESSAGES/featherplay.po");
        let file = rspolib::pofile(path.as_path())
            .unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
        let name = file.metadata.get("X-Language-Name").unwrap_or(&code);
        let plural = file
            .metadata
            .get("Plural-Forms")
            .and_then(|h| h.split(';').find_map(|p| p.trim().strip_prefix("plural=")))
            .unwrap_or("n != 1");
        writeln!(
            languages,
            "    Language {{ code: {code:?}, name: {name:?}, plural: {plural:?} }},"
        )
        .expect("write");
        for e in file
            .entries
            .iter()
            .filter(|e| e.translated() && !e.msgid.is_empty())
        {
            let forms = match e.msgid_plural {
                Some(_) => e.msgstr_plural.clone(),
                None => vec![e.msgstr.clone().unwrap_or_default()],
            };
            let key = (e.msgctxt.clone().unwrap_or_default(), e.msgid.clone());
            if !rust.contains(&key) {
                continue;
            }
            let slot = entries.entry(key).or_insert_with(|| {
                (
                    e.msgid_plural.clone().unwrap_or_default(),
                    vec![None; dirs.len()],
                )
            });
            slot.1[i] = Some(forms);
        }
    }
    let mut out = String::from("use featherplay_core::i18n::{Catalog, Entry, Language};\n");
    writeln!(
        out,
        "static LANGUAGES: [Language; {}] = [\n{languages}];",
        dirs.len()
    )
    .expect("write");
    writeln!(out, "static ENTRIES: [Entry; {}] = [", entries.len()).expect("write");
    for ((context, id), (plural, forms)) in &entries {
        let forms: Vec<String> = forms
            .iter()
            .map(|f| match f {
                Some(f) => format!("Some(&{f:?})"),
                None => "None".into(),
            })
            .collect();
        writeln!(
            out,
            "    Entry {{ context: {context:?}, id: {id:?}, plural: {plural:?}, forms: &[{}] }},",
            forms.join(", ")
        )
        .expect("write");
    }
    out.push_str("];\n");
    out.push_str(
        "pub static CATALOG: Catalog = Catalog { languages: &LANGUAGES, entries: &ENTRIES };\n",
    );
    out
}

/// An ICO with one PNG entry per size (Vista and later read PNG entries at every size),
/// rendered from `ui/logo/<name>{,-24,-16}.svg`.
fn icon(name: &str) -> Vec<u8> {
    let pngs: Vec<(u32, Vec<u8>)> = SIZES
        .iter()
        .map(|&(size, drawing)| {
            let svg = format!("ui/logo/{name}{drawing}.svg");
            (size, render(Path::new(&svg), size))
        })
        .collect();
    let mut ico = Vec::new();
    ico.extend_from_slice(&[0, 0, 1, 0]);
    ico.extend_from_slice(&(pngs.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * pngs.len() as u32;
    for (size, png) in &pngs {
        // 256 is stored as 0.
        let dim = if *size >= 256 { 0 } else { *size as u8 };
        ico.extend_from_slice(&[dim, dim, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes()); // colour planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in &pngs {
        ico.extend_from_slice(png);
    }
    ico
}

fn render(svg: &Path, size: u32) -> Vec<u8> {
    render_on(svg, (size, size), size)
}

/// The drawing `size` px wide, centred on a transparent canvas.
fn render_on(svg: &Path, (width, height): (u32, u32), size: u32) -> Vec<u8> {
    let data = std::fs::read(svg).unwrap_or_else(|e| panic!("read {}: {e}", svg.display()));
    let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default())
        .unwrap_or_else(|e| panic!("parse {}: {e}", svg.display()));
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height).expect("pixmap");
    let scale = size as f32 / tree.size().width();
    let x = (width as f32 - tree.size().width() * scale) / 2.0;
    let y = (height as f32 - tree.size().height() * scale) / 2.0;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, x, y),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().expect("encode png")
}
