//! Private bytes and heap compaction.

/// This process's memory footprint (`ri_phys_footprint` of `proc_pid_rusage`): what
/// Activity Monitor's Memory column shows, the nearest macOS has to Windows' private bytes. 0
/// if the kernel didn't say, as on Windows.
pub fn private_bytes() -> u64 {
    // SAFETY: an all-zero `rusage_info_v2` is a valid value of the plain C struct.
    let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    // SAFETY: this process's own pid and a buffer of the flavour's struct.
    let got = unsafe {
        libc::proc_pid_rusage(
            std::process::id() as libc::c_int,
            libc::RUSAGE_INFO_V2,
            (&raw mut info).cast(),
        )
    };
    if got != 0 {
        return 0;
    }
    info.ri_phys_footprint
}

/// Nothing to tune: macOS's allocator gives big blocks back as they're freed.
pub fn tune_allocator() {}

unsafe extern "C" {
    /// `<malloc/malloc.h>`: asks the zones (all of them, for a null zone) to give back what
    /// they can, keeping `goal` bytes; returns the bytes given back.
    fn malloc_zone_pressure_relief(zone: *mut libc::c_void, goal: libc::size_t) -> libc::size_t;
}

/// Gives the allocator's free pages back to the system, as the app does when its window is
/// hidden.
pub fn compact_heaps() {
    // SAFETY: the system allocator's own call; a null zone means every zone, 0 keeps none.
    unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
}

/// The process's commit charge now and at its peak. `None`: macOS has no such count.
#[cfg(feature = "perf")]
pub fn commit_charge() -> Option<(usize, usize)> {
    None
}

/// The allocator's allocated bytes and the bytes it holds from the system. Not read on
/// macOS: the footprint stands for both.
#[cfg(feature = "perf")]
pub fn heap_summary() -> (usize, usize) {
    let bytes = private_bytes() as usize;
    (bytes, bytes)
}

/// The private bytes of each mapping. Not read on macOS: empty.
#[cfg(feature = "perf")]
pub fn private_allocations() -> Vec<usize> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_footprint_is_read() {
        assert!(private_bytes() > 0);
        compact_heaps();
    }
}
