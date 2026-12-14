//! A disk cache of the shaders Skia compiles for the GPU renderer, in front of FXC
//! (`d3dcompiler_47.dll`'s `D3DCompile`).
//!
//! Skia's Direct3D 12 backend turns each pipeline's shaders into HLSL and compiles them with
//! FXC, a few ms each, inside the frame that first needs them: the first frames after a start
//! and the first open of each page. Its own persistent cache would keep the HLSL only, and
//! FXC would still run. The bytecode (DXBC) doesn't depend on the GPU or its driver, only on
//! the source, the options and the compiler, so it's kept here, keyed by a hash of those, in
//! one file read at the first compile: a start after the first finds its shaders compiled.
//! The app's exe defines `D3DCompile` itself, which Skia's call then reaches instead of the
//! DLL's, and passes it to [`d3d_compile`].
//!
//! The file's header and each record's framing (lengths and DXBC header) are checked as it's
//! read: from the first bad record on, it's as if it ended there, and it's cut there. Each
//! record's checksum is verified lazily when [`Cache::get`] reads it back. A file for another
//! compiler version, or over [`MAX_FILE`], starts over.

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::windows::fs::FileExt;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use sha2::{Digest, Sha256};
use windows::Win32::Foundation::{E_FAIL, HMODULE};
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{HRESULT, Interface, PCWSTR, s, w};

/// The file's size limit: a few hundred shaders take about 1 MB.
const MAX_FILE: u64 = 8 << 20;

/// The cache's file, in the folder [`set_dir`] gave.
const FILE_NAME: &str = "shaders.dxbc";

/// Beside the cache's file: the version of featherplay whose GPU warm-up last drew every kind
/// of draw through this cache ([`mark_warmed`]).
const WARMED_FILE: &str = "warmed";

/// The file's first 8 bytes; the last two are the format's version.
const MAGIC: &[u8; 8] = b"FPDXBC01";
const HEADER: usize = 16;
/// A record's key, length and sum before its bytecode.
const RECORD_HEAD: usize = 16 + 4 + 8;
/// No shader comes near this; a length over it is a broken record.
const MAX_BLOB: usize = 1 << 20;

/// A shader's key: the first 16 bytes of the SHA-256 of its source, macros, entry point,
/// target and flags.
type Key = [u8; 16];

/// Where the cache's file goes (the app's `{cache}/shaders`). Until it's set, every compile
/// goes to FXC.
pub fn set_dir(dir: PathBuf) {
    let _ = DIR.set(dir);
}

static DIR: OnceLock<PathBuf> = OnceLock::new();

/// Whether featherplay `version`'s GPU warm-up (the renderer's change 38, a draw of each kind
/// before the first frame) has run through this cache before, so its shaders are in the file:
/// the next starts' frames then take them from there, and the warm-up can be skipped. False
/// before [`set_dir`], after another version's warm-up, and once the file has started over.
pub fn warmed_for(version: &str) -> bool {
    DIR.get().is_some_and(|dir| warmed_in(dir, version))
}

/// Records that featherplay `version`'s GPU warm-up has run through this cache ([`warmed_for`]).
pub fn mark_warmed(version: &str) -> std::io::Result<()> {
    let dir = DIR.get().ok_or(std::io::ErrorKind::NotFound)?;
    mark_in(dir, version)
}

fn warmed_in(dir: &std::path::Path, version: &str) -> bool {
    let has_shaders = std::fs::metadata(dir.join(FILE_NAME)).is_ok_and(|m| m.len() > HEADER as u64);
    has_shaders && std::fs::read_to_string(dir.join(WARMED_FILE)).is_ok_and(|v| v == version)
}

fn mark_in(dir: &std::path::Path, version: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(WARMED_FILE), version)
}

/// `D3DCompile`'s signature.
type CompileFn = unsafe extern "system" fn(
    *const c_void,
    usize,
    *const c_char,
    *const Macro,
    *mut c_void,
    *const c_char,
    *const c_char,
    u32,
    u32,
    *mut *mut c_void,
    *mut *mut c_void,
) -> HRESULT;
type CreateBlobFn = unsafe extern "system" fn(usize, *mut *mut c_void) -> HRESULT;
/// What `GetProcAddress` finds.
type Export = unsafe extern "system" fn() -> isize;

/// `D3D_SHADER_MACRO`: an array of them ends with a null name.
#[repr(C)]
struct Macro {
    name: *const c_char,
    definition: *const c_char,
}

/// FXC, from System32.
struct Compiler {
    compile: CompileFn,
    create_blob: CreateBlobFn,
    /// The DLL's file version, `major.minor` in the high half.
    version: u64,
}

fn compiler() -> Option<&'static Compiler> {
    static COMPILER: OnceLock<Option<Compiler>> = OnceLock::new();
    COMPILER
        .get_or_init(|| {
            // SAFETY: System32's own DLL, loaded once and never freed, so the functions stay.
            let module = unsafe {
                LoadLibraryExW(w!("d3dcompiler_47.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            };
            let module = module
                .inspect_err(|e| log::warn!("shader cache: FXC: {e}"))
                .ok()?;
            // SAFETY: the module is loaded; the names are FXC's exports, whose signatures
            // are `CompileFn` and `CreateBlobFn` (d3dcompiler.h).
            let (compile, create_blob) = unsafe {
                (
                    GetProcAddress(module, s!("D3DCompile"))?,
                    GetProcAddress(module, s!("D3DCreateBlob"))?,
                )
            };
            Some(Compiler {
                // SAFETY: as above.
                compile: unsafe { std::mem::transmute::<Export, CompileFn>(compile) },
                // SAFETY: as above.
                create_blob: unsafe { std::mem::transmute::<Export, CreateBlobFn>(create_blob) },
                version: file_version(module).unwrap_or(0),
            })
        })
        .as_ref()
}

/// `module`'s file version.
fn file_version(module: HMODULE) -> Option<u64> {
    let mut path = [0u16; 512];
    // SAFETY: a loaded module and a buffer of the length passed.
    let n = unsafe { GetModuleFileNameW(Some(module), &mut path) } as usize;
    let path = path.get(..n + 1).filter(|_| n > 0 && n < 511)?;
    let path = PCWSTR(path.as_ptr());
    // SAFETY: a null-terminated path.
    let size = unsafe { GetFileVersionInfoSizeW(path, None) };
    let mut data = vec![0u8; size as usize];
    // SAFETY: `data` is `size` bytes.
    unsafe { GetFileVersionInfoW(path, None, size, data.as_mut_ptr().cast()) }.ok()?;
    let mut info: *mut c_void = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: the block GetFileVersionInfoW filled; the root block is a VS_FIXEDFILEINFO.
    let found = unsafe { VerQueryValueW(data.as_ptr().cast(), w!("\\"), &mut info, &mut len) };
    if !found.as_bool() || info.is_null() || (len as usize) < size_of::<VS_FIXEDFILEINFO>() {
        return None;
    }
    // SAFETY: checked non-null and long enough above; it points into `data`.
    let info = unsafe { info.cast::<VS_FIXEDFILEINFO>().read_unaligned() };
    Some(u64::from(info.dwFileVersionMS) << 32 | u64::from(info.dwFileVersionLS))
}

/// `D3DCompile`, through the cache: what FXC compiled before for the same key comes from the
/// file; anything else is compiled and kept. A compile with an include handler isn't kept
/// (its includes aren't in the key).
///
/// # Safety
/// The arguments are valid for `D3DCompile` (d3dcompiler.h).
#[allow(clippy::too_many_arguments)]
pub unsafe fn d3d_compile(
    source: *const c_void,
    source_len: usize,
    source_name: *const c_char,
    defines: *const c_void,
    include: *mut c_void,
    entry: *const c_char,
    target: *const c_char,
    flags1: u32,
    flags2: u32,
    code: *mut *mut c_void,
    errors: *mut *mut c_void,
) -> HRESULT {
    let Some(compiler) = compiler() else {
        return E_FAIL;
    };
    let defines = defines.cast::<Macro>();
    let fxc = || {
        // SAFETY: the caller's arguments, as given.
        unsafe {
            (compiler.compile)(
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
    };
    if include.is_null() && !code.is_null() && !source.is_null() && DIR.get().is_some() {
        // SAFETY: as the caller promises.
        let key = unsafe {
            key(
                source,
                source_len,
                source_name,
                defines,
                entry,
                target,
                flags1,
                flags2,
            )
        };
        let cached = with_cache(compiler.version, |cache| cache.get(&key)).flatten();
        if let Some(blob) = cached.and_then(|record| {
            // SAFETY: `compiler` is live FXC, and `Cache::get` returns a full record starting
            // with `RECORD_HEAD`.
            unsafe { new_blob(compiler, &record[RECORD_HEAD..]) }
        }) {
            // SAFETY: `code` is non-null; the blob's reference goes to the caller.
            unsafe { *code = blob };
            if !errors.is_null() {
                // SAFETY: non-null, as checked.
                unsafe { *errors = std::ptr::null_mut() };
            }
            return HRESULT(0);
        }
        let started = Instant::now();
        let hr = fxc();
        // SAFETY: `code` is non-null; FXC put a blob there or left it null.
        let blob = unsafe { *code };
        if hr.is_ok() && !blob.is_null() {
            // SAFETY: a live ID3DBlob, borrowed.
            let bytes = unsafe { blob_bytes(blob) };
            let ms = started.elapsed().as_secs_f32() * 1000.;
            let counts = with_cache(compiler.version, |cache| {
                cache.put(key, bytes);
                (cache.compiled, cache.hits)
            });
            if let Some((compiled, hits)) = counts {
                // SAFETY: a null-terminated string or null, as the caller promises.
                let target = unsafe { text(target) };
                log::info!(
                    "shader cache: compiled a {target} shader in {ms:.1} ms ({compiled} \
                     compiled, {hits} from the cache)"
                );
            }
        }
        return hr;
    }
    fxc()
}

/// The shader's key.
///
/// # Safety
/// As [`d3d_compile`]'s.
#[allow(clippy::too_many_arguments)]
unsafe fn key(
    source: *const c_void,
    source_len: usize,
    source_name: *const c_char,
    mut defines: *const Macro,
    entry: *const c_char,
    target: *const c_char,
    flags1: u32,
    flags2: u32,
) -> Key {
    let mut hash = Sha256::new();
    let mut part = |bytes: &[u8]| {
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    };
    // SAFETY: `source_len` bytes at `source`, as the caller promises.
    part(unsafe { std::slice::from_raw_parts(source.cast::<u8>(), source_len) });
    // SAFETY: null-terminated strings or null.
    unsafe {
        part(text(source_name).as_bytes());
        part(text(entry).as_bytes());
        part(text(target).as_bytes());
    }
    part(&flags1.to_le_bytes());
    part(&flags2.to_le_bytes());
    // SAFETY: null, or an array that ends with a null name.
    while let Some(m) = unsafe { defines.as_ref() }.filter(|m| !m.name.is_null()) {
        // SAFETY: as above.
        unsafe {
            part(text(m.name).as_bytes());
            part(text(m.definition).as_bytes());
            defines = defines.add(1);
        }
    }
    let digest = hash.finalize();
    let mut key = [0; 16];
    key.copy_from_slice(&digest[..16]);
    key
}

/// The string at `p`, empty for null.
///
/// # Safety
/// `p` is null or null-terminated.
unsafe fn text<'a>(p: *const c_char) -> std::borrow::Cow<'a, str> {
    if p.is_null() {
        return "".into();
    }
    // SAFETY: null-terminated, as the caller promises.
    unsafe { CStr::from_ptr(p) }.to_string_lossy()
}

/// A new blob holding `bytes`, owned by the caller; `None` if FXC can't make one.
///
/// # Safety
/// None beyond FXC's own: `create_blob` is `D3DCreateBlob`.
unsafe fn new_blob(compiler: &Compiler, bytes: &[u8]) -> Option<*mut c_void> {
    let mut blob = std::ptr::null_mut();
    // SAFETY: an out pointer for a blob of that size.
    let hr = unsafe { (compiler.create_blob)(bytes.len(), &mut blob) };
    if hr.is_err() || blob.is_null() {
        return None;
    }
    // SAFETY: a live blob of `bytes.len()` bytes, just made.
    unsafe {
        let view = ID3DBlob::from_raw_borrowed(&blob)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), view.GetBufferPointer().cast(), bytes.len());
    }
    Some(blob)
}

/// A copy of the blob's bytes.
///
/// # Safety
/// `blob` is a live `ID3DBlob`.
unsafe fn blob_bytes(blob: *mut c_void) -> Vec<u8> {
    // SAFETY: as the caller promises; the bytes are copied before it can go.
    unsafe {
        let Some(blob) = ID3DBlob::from_raw_borrowed(&blob) else {
            return Vec::new();
        };
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
            .to_vec()
    }
}

static CACHE: Mutex<Option<Option<Cache>>> = Mutex::new(None);

/// The cache, opened at the first compile; `None` when its file can't be opened.
fn with_cache<T>(version: u64, f: impl FnOnce(&mut Cache) -> T) -> Option<T> {
    let mut slot = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = slot.get_or_insert_with(|| {
        Cache::open(version)
            .inspect_err(|e| log::warn!("shader cache: {e}"))
            .ok()
    });
    cache.as_mut().map(f)
}

/// The open file and where its records are.
struct Cache {
    file: File,
    index: HashMap<Key, (u64, u32)>,
    /// The end of the last good record, where the next goes.
    end: u64,
    hits: u32,
    compiled: u32,
}

impl Cache {
    fn open(version: u64) -> Result<Cache, String> {
        let dir = DIR.get().ok_or("no folder")?;
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = dir.join(FILE_NAME);
        let started = Instant::now();
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut bytes = Vec::new();
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        if len <= MAX_FILE {
            file.read_to_end(&mut bytes)
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        let read = parse(&bytes, version);
        let (index, end) = match read {
            Some(read) => (read.index, read.end as u64),
            None => {
                // Another compiler's or format's file, or none: what a warm-up put in it is
                // gone, so the next start warms up again (`warmed_for`).
                let _ = std::fs::remove_file(dir.join(WARMED_FILE));
                write_at(&file, &header(version), 0).map_err(|e| e.to_string())?;
                (HashMap::new(), HEADER as u64)
            }
        };
        if end != len {
            file.set_len(end).map_err(|e| e.to_string())?;
        }
        log::info!(
            "shader cache: {} shaders, {} KB, read in {:.1} ms",
            index.len(),
            end / 1024,
            started.elapsed().as_secs_f32() * 1000.
        );
        Ok(Cache {
            file,
            index,
            end,
            hits: 0,
            compiled: 0,
        })
    }

    /// The record kept for `key`, read again and checked (framing and checksum); the bytecode
    /// starts at `RECORD_HEAD`.
    fn get(&mut self, key: &Key) -> Option<Vec<u8>> {
        let &(at, len) = self.index.get(key)?;
        let mut record = vec![0; RECORD_HEAD + len as usize];
        let ok = read_at(&self.file, &mut record, at).is_ok()
            && parse_record(&record)
                .is_some_and(|(k, blob)| k == *key && blob.len() == record.len() - RECORD_HEAD);
        if !ok {
            self.index.remove(key);
            return None;
        }
        self.hits += 1;
        Some(record)
    }

    /// Keeps `blob` for `key`, unless the file would go over [`MAX_FILE`].
    fn put(&mut self, key: Key, blob: Vec<u8>) {
        self.compiled += 1;
        let Some(record) = record(&key, &blob) else {
            return;
        };
        if self.end + record.len() as u64 > MAX_FILE {
            return;
        }
        match write_at(&self.file, &record, self.end) {
            Ok(()) => {
                self.index.insert(key, (self.end, blob.len() as u32));
                self.end += record.len() as u64;
            }
            Err(e) => log::warn!("shader cache: {e}"),
        }
    }
}

fn write_at(file: &File, mut bytes: &[u8], mut at: u64) -> std::io::Result<()> {
    while !bytes.is_empty() {
        let n = file.seek_write(bytes, at)?;
        if n == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        bytes = &bytes[n..];
        at += n as u64;
    }
    Ok(())
}

fn read_at(file: &File, mut bytes: &mut [u8], mut at: u64) -> std::io::Result<()> {
    while !bytes.is_empty() {
        let n = file.seek_read(bytes, at)?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        bytes = &mut bytes[n..];
        at += n as u64;
    }
    Ok(())
}

/// The file's header for FXC `version`.
fn header(version: u64) -> [u8; HEADER] {
    let mut header = [0; HEADER];
    header[..8].copy_from_slice(MAGIC);
    header[8..].copy_from_slice(&version.to_le_bytes());
    header
}

/// A record of `blob` under `key`: `None` for a blob that isn't DXBC.
fn record(key: &Key, blob: &[u8]) -> Option<Vec<u8>> {
    if !is_dxbc(blob) {
        return None;
    }
    let mut record = Vec::with_capacity(RECORD_HEAD + blob.len());
    record.extend_from_slice(key);
    record.extend_from_slice(&(blob.len() as u32).to_le_bytes());
    record.extend_from_slice(&sum(key, blob));
    record.extend_from_slice(blob);
    Some(record)
}

/// What [`parse`] found.
#[derive(Debug, PartialEq, Eq)]
struct Records {
    /// Each key's record: its offset and its bytecode's length.
    index: HashMap<Key, (u64, u32)>,
    /// The end of the last good record.
    end: usize,
}

/// The records of a cache file for FXC `version`, up to the first record with bad framing
/// (lengths or DXBC header); `None` when the file is for another version or another format
/// (or empty). Record checksums are checked lazily by [`Cache::get`].
fn parse(bytes: &[u8], version: u64) -> Option<Records> {
    if bytes.get(..HEADER)? != header(version) {
        return None;
    }
    let mut index = HashMap::new();
    let mut at = HEADER;
    while let Some((key, _, blob)) = parse_record_framing(&bytes[at..]) {
        index.insert(key, (at as u64, blob.len() as u32));
        at += RECORD_HEAD + blob.len();
    }
    Some(Records { index, end: at })
}

/// The record at the start of `bytes`, framing checked (key, length, DXBC container header)
/// without hashing the payload.
fn parse_record_framing(bytes: &[u8]) -> Option<(Key, [u8; 8], &[u8])> {
    let key: Key = bytes.get(..16)?.try_into().ok()?;
    let len = u32::from_le_bytes(bytes.get(16..20)?.try_into().ok()?) as usize;
    let stored: [u8; 8] = bytes.get(20..RECORD_HEAD)?.try_into().ok()?;
    let blob = bytes.get(RECORD_HEAD..RECORD_HEAD.checked_add(len)?)?;
    is_dxbc(blob).then_some((key, stored, blob))
}

/// The record at the start of `bytes`, framing and checksum checked: its key and bytecode.
fn parse_record(bytes: &[u8]) -> Option<(Key, &[u8])> {
    let (key, stored, blob) = parse_record_framing(bytes)?;
    (sum(&key, blob) == stored).then_some((key, blob))
}

/// Whether `blob` is a whole DXBC container: its magic, and the size its header gives.
fn is_dxbc(blob: &[u8]) -> bool {
    blob.len() <= MAX_BLOB
        && blob.get(..4) == Some(b"DXBC")
        && blob.get(24..28).is_some_and(|size| {
            u32::from_le_bytes([size[0], size[1], size[2], size[3]]) as usize == blob.len()
        })
}

fn sum(key: &Key, blob: &[u8]) -> [u8; 8] {
    let digest = Sha256::new()
        .chain_update(key)
        .chain_update(blob)
        .finalize();
    let mut sum = [0; 8];
    sum.copy_from_slice(&digest[..8]);
    sum
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// A DXBC-shaped blob of `len` bytes (at least 32).
    fn dxbc(len: usize, fill: u8) -> Vec<u8> {
        let mut blob = vec![fill; len.max(32)];
        blob[..4].copy_from_slice(b"DXBC");
        let len = blob.len() as u32;
        blob[24..28].copy_from_slice(&len.to_le_bytes());
        blob
    }

    fn file(version: u64, records: &[(Key, Vec<u8>)]) -> Vec<u8> {
        let mut bytes = header(version).to_vec();
        for (key, blob) in records {
            bytes.extend(record(key, blob).expect("DXBC"));
        }
        bytes
    }

    #[test]
    fn records_read_back_and_another_compiler_starts_over() {
        let records = [([1; 16], dxbc(40, 7)), ([2; 16], dxbc(100, 9))];
        let bytes = file(10, &records);
        let read = parse(&bytes, 10).expect("this version");
        assert_eq!(read.end, bytes.len());
        assert_eq!(
            read.index[&[2; 16]],
            ((HEADER + RECORD_HEAD + 40) as u64, 100)
        );
        assert_eq!(parse(&bytes, 11), None, "another FXC");
        assert_eq!(parse(&[], 10), None, "a new file");
        assert_eq!(record(&[3; 16], b"not a shader"), None);
    }

    struct TestDir(PathBuf);
    impl Drop for TestDir {
        fn drop(&mut self) {
            // Close the cached file handle so Windows can remove the folder.
            *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// An empty folder of this test's own, under the test home.
    fn test_dir() -> TestDir {
        use std::path::Path;
        use std::sync::atomic::{AtomicU64, Ordering};

        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = std::env::var_os("FEATHERPLAY_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| option_env!("CARGO_TARGET_TMPDIR").map(PathBuf::from))
            .or_else(|| {
                std::env::var_os("CARGO_TARGET_DIR")
                    .filter(|v| !v.is_empty())
                    .map(|d| PathBuf::from(d).join("tmp"))
            })
            .unwrap_or_else(|| {
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .parent()
                    .and_then(|p| p.parent())
                    .expect("workspace root")
                    .join("target")
                    .join("tmp")
            });
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = TestDir(base.join(format!("test-shader-cache-{}-{seq}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        dir
    }

    /// Through FXC: compiled once, the shader comes from the cache the second time, the same
    /// bytes, and its file holds it for the next start. A file started over drops the warm-up's
    /// mark, which then holds for its version once set again.
    #[test]
    fn a_shader_compiled_once_comes_from_the_file_after() {
        let dir = test_dir();
        set_dir(dir.0.clone());
        mark_warmed("1.0.0").expect("the mark");
        let source = b"float4 main(float4 p : SV_Position) : SV_Target { return p * 0.5; }";
        let compile = || {
            let (mut code, mut errors) = (std::ptr::null_mut(), std::ptr::null_mut());
            // SAFETY: a source of that length, null-terminated strings, out pointers.
            let hr = unsafe {
                d3d_compile(
                    source.as_ptr().cast(),
                    source.len(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    c"main".as_ptr(),
                    c"ps_5_0".as_ptr(),
                    0,
                    0,
                    &mut code,
                    &mut errors,
                )
            };
            assert!(hr.is_ok() && !code.is_null(), "{hr:?}");
            // SAFETY: the blob FXC or the cache made, ours to release.
            unsafe {
                let bytes = blob_bytes(code);
                drop(ID3DBlob::from_raw(code));
                bytes
            }
        };
        let first = compile();
        assert_eq!(compile(), first);
        let version = compiler().expect("FXC").version;
        assert_ne!(version, 0, "FXC's version");
        let counts = with_cache(version, |cache| (cache.compiled, cache.hits));
        assert_eq!(counts, Some((1, 1)));
        let bytes = std::fs::read(dir.0.join(FILE_NAME)).expect("the file");
        assert_eq!(parse(&bytes, version).expect("records").index.len(), 1);
        assert!(!warmed_for("1.0.0"), "the new file dropped the old mark");
        mark_warmed("1.0.0").expect("the mark");
        assert!(warmed_for("1.0.0"));
        assert!(!warmed_for("1.0.1"), "another version warms up again");
    }

    /// The warm-up's mark counts only beside a file holding shaders.
    #[test]
    fn the_warm_up_mark_needs_shaders_beside_it() {
        let dir = test_dir();
        mark_in(&dir.0, "1.0.0").expect("the mark");
        assert!(!warmed_in(&dir.0, "1.0.0"), "no file");
        std::fs::write(dir.0.join(FILE_NAME), header(10)).expect("an empty cache");
        assert!(!warmed_in(&dir.0, "1.0.0"), "no shaders in it");
        std::fs::write(dir.0.join(FILE_NAME), file(10, &[([1; 16], dxbc(40, 7))])).expect("one");
        assert!(warmed_in(&dir.0, "1.0.0"));
    }

    #[test]
    fn a_flipped_byte_ends_the_file_at_its_record() {
        let records = [
            ([1; 16], dxbc(40, 7)),
            ([2; 16], dxbc(40, 9)),
            ([3; 16], dxbc(40, 1)),
        ];
        let mut bytes = file(10, &records);
        let second = HEADER + RECORD_HEAD + 40;
        // Corrupting the DXBC header framing ends the file at this record on `open()`.
        bytes[second + RECORD_HEAD] ^= 1;
        let read = parse(&bytes, 10).expect("header");
        assert_eq!(read.end, second);
        assert_eq!(read.index.len(), 1);
    }

    #[test]
    fn a_flipped_payload_byte_is_rejected_lazily_on_get() {
        let records = [
            ([1; 16], dxbc(40, 7)),
            ([2; 16], dxbc(40, 9)),
            ([3; 16], dxbc(40, 1)),
        ];
        let mut bytes = file(10, &records);
        let second = HEADER + RECORD_HEAD + 40;
        let second_len = RECORD_HEAD + 40;
        bytes[second + RECORD_HEAD + 30] ^= 1;
        // Framing stays intact during `open()`, avoiding hashing every payload up front.
        let read = parse(&bytes, 10).expect("header");
        assert_eq!(read.end, bytes.len());
        assert_eq!(read.index.len(), 3);
        // Checksum verification catches the flipped payload byte lazily on read-back.
        assert!(parse_record(&bytes[HEADER..second]).is_some());
        assert!(parse_record(&bytes[second..second + second_len]).is_none());
        assert!(parse_record(&bytes[second + second_len..]).is_some());
    }

    proptest! {
        /// Cut anywhere or with any bytes after it, a file gives a prefix of its records, and
        /// never reads past what it holds.
        #[test]
        fn a_cut_or_padded_file_keeps_its_whole_records(
            lens in proptest::collection::vec(0usize..200, 0..6),
            cut in any::<prop::sample::Index>(),
            tail in proptest::collection::vec(any::<u8>(), 0..64),
        ) {
            let records: Vec<(Key, Vec<u8>)> =
                lens.iter().enumerate().map(|(i, &n)| ([i as u8; 16], dxbc(n, i as u8))).collect();
            let whole = file(5, &records);
            let mut bytes = whole[..HEADER + cut.index(whole.len() - HEADER + 1)].to_vec();
            bytes.extend(&tail);
            let read = parse(&bytes, 5).expect("header");
            prop_assert!(read.end <= bytes.len());
            // The records it keeps are the first ones, whole.
            let mut at = HEADER;
            for (key, blob) in &records {
                if at + RECORD_HEAD + blob.len() > read.end { break }
                prop_assert_eq!(read.index[key], (at as u64, blob.len() as u32));
                at += RECORD_HEAD + blob.len();
            }
            prop_assert_eq!(read.index.len(), records.iter().filter(|(k, _)| read.index.contains_key(k)).count());
        }

        /// Any bytes after a good header read without a panic, and the end stays inside them.
        #[test]
        fn any_bytes_read_without_a_panic(tail in proptest::collection::vec(any::<u8>(), 0..512)) {
            let mut bytes = header(1).to_vec();
            bytes.extend(&tail);
            let read = parse(&bytes, 1).expect("header");
            prop_assert!(read.end >= HEADER && read.end <= bytes.len());
        }
    }
}
