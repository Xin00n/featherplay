//! Thread priority and thread CPU time. macOS schedules threads by their quality-of-service
//! class, which any thread may set for itself: the decoders ask for user-interactive, the
//! background scans for utility. CoreAudio runs its own render thread in the real-time band
//! already, so the output needs nothing of ours.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The output thread in the real-time class. Never made: CoreAudio's render thread, which
/// calls cpal's callback, is real-time already.
pub struct ProAudio {}

/// `None`: CoreAudio's render thread is real-time already, and stays as it is.
pub fn pro_audio() -> Option<ProAudio> {
    None
}

/// Sets this thread's quality-of-service class. `false` if the kernel refused it; the first
/// refusal is logged.
fn set_qos(class: libc::qos_class_t, logged: &AtomicBool) -> bool {
    // SAFETY: plain values; the call only changes this thread's own class.
    let set = unsafe { libc::pthread_set_qos_class_self_np(class, 0) };
    if set == 0 {
        return true;
    }
    if !logged.swap(true, Ordering::Relaxed) {
        log::info!(
            "QoS class {class:?} refused, the thread stays as it was: {}",
            std::io::Error::from_raw_os_error(set)
        );
    }
    false
}

/// Raises the calling thread above ordinary threads (user-interactive). For the decoders.
pub fn raise_priority() -> bool {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    set_qos(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, &LOGGED)
}

/// Lowers the calling thread below ordinary threads (utility): background work (skip
/// silence's scan) that every ordinary thread, the UI's included, goes ahead of.
pub fn lower_priority() -> bool {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    set_qos(libc::qos_class_t::QOS_CLASS_UTILITY, &LOGGED)
}

/// This thread's CPU time so far (`CLOCK_THREAD_CPUTIME_ID`), all counted as user time:
/// macOS gives the split only through Mach's thread info. `None` if the kernel didn't say.
/// For the frame log (`FEATHERPLAY_FRAME_LOG`).
pub fn user_and_kernel_time() -> Option<(Duration, Duration)> {
    thread_cpu_time().map(|t| (t, Duration::ZERO))
}

fn thread_cpu_time() -> Option<Duration> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid out pointer to a local.
    if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) } != 0 {
        return None;
    }
    Some(Duration::new(
        ts.tv_sec.max(0) as u64,
        ts.tv_nsec.max(0) as u32,
    ))
}

/// This thread's CPU time so far.
#[cfg(feature = "perf")]
pub fn cpu_time() -> Option<Duration> {
    thread_cpu_time()
}

/// The cycles this thread has run so far. `None`: not read on macOS.
#[cfg(feature = "perf")]
pub fn cycles() -> Option<u64> {
    None
}

/// The cycles this process has run so far. `None`: not read on macOS.
#[cfg(feature = "perf")]
pub fn process_cycles() -> Option<u64> {
    None
}

/// Would raise this whole process's priority. Leaves it as it is.
#[cfg(feature = "perf")]
pub fn raise_process_priority() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_threads_cpu_time_grows_and_its_class_changes() {
        std::thread::spawn(|| {
            assert!(lower_priority());
            let before = user_and_kernel_time().expect("a time");
            let t = std::time::Instant::now();
            let mut x = 0u64;
            while t.elapsed() < Duration::from_millis(30) {
                x = std::hint::black_box(x.wrapping_add(1));
            }
            let after = user_and_kernel_time().expect("a time");
            assert!(after.0 > before.0, "{before:?} -> {after:?}");
            assert!(raise_priority());
            assert!(pro_audio().is_none());
        })
        .join()
        .unwrap();
    }
}
