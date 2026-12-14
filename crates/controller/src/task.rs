//! Tasks nobody waits for, on tokio, and the UI's saves, in order.

use std::any::Any;
use std::future::Future;
use std::pin::Pin;
use std::sync::OnceLock;
use std::sync::mpsc::{self, SendError, Sender};

use tokio::runtime::Handle;
use tokio::task::{JoinError, JoinHandle};

/// `tokio::spawn` for a task nobody waits for, on the current runtime. Boxed, so tokio's
/// task code is compiled once for all of them rather than once for each (~2 KB apiece).
pub fn spawn_detached(task: impl Future<Output = ()> + Send + 'static) {
    spawn_boxed(task);
}

/// `tokio::spawn`, boxed as `spawn_detached` is, for a task whose handle is kept.
pub fn spawn_boxed(task: impl Future<Output = ()> + Send + 'static) -> JoinHandle<()> {
    tokio::spawn(Box::pin(task) as Pin<Box<dyn Future<Output = ()> + Send>>)
}

/// `spawn_blocking` on `rt` for work nobody waits for, boxed as `spawn_detached` is.
pub fn blocking_detached(rt: &tokio::runtime::Handle, work: impl FnOnce() + Send + 'static) {
    rt.spawn_blocking(Box::new(work) as Box<dyn FnOnce() + Send>);
}

/// A blocking job's result, its type erased (`blocking`).
type Erased = Box<dyn Any + Send>;

/// `tokio::task::spawn_blocking(work)`, awaited: started at once on the current runtime's
/// blocking pool, its result when awaited, or the `JoinError` if it panicked or the runtime
/// shut down. Boxed with its result, so tokio's task code is compiled once for every job
/// awaited rather than once for each (~1.5-2 KB apiece).
pub fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> impl Future<Output = Result<T, JoinError>> + Send {
    typed(tokio::task::spawn_blocking(erase(work)))
}

/// `blocking` on `rt`.
pub fn blocking_on<T, F>(
    rt: &Handle,
    work: F,
) -> impl Future<Output = Result<T, JoinError>> + Send + use<T, F>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    typed(rt.spawn_blocking(erase(work)))
}

/// `rt.spawn(task)`, awaited: started at once, boxed with its result as `blocking`'s jobs
/// are, so tokio's task code isn't compiled again for each kind of task.
pub fn spawn_on<T, F>(
    rt: &Handle,
    task: F,
) -> impl Future<Output = Result<T, JoinError>> + Send + use<T, F>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    let erased: Pin<Box<dyn Future<Output = Erased> + Send>> =
        Box::pin(async move { Box::new(task.await) as Erased });
    typed(rt.spawn(erased))
}

fn erase<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Box<dyn FnOnce() -> Erased + Send> {
    Box::new(move || Box::new(work()) as Erased)
}

async fn typed<T: 'static>(job: JoinHandle<Erased>) -> Result<T, JoinError> {
    // Always a `T`: `erase` made it.
    job.await
        .map(|value| *value.downcast::<T>().expect("a blocking job's own type"))
}

type Write = Box<dyn FnOnce() + Send>;

/// Runs `write`, a save nobody waits for, off the calling thread and after every save given
/// before it: on one thread kept for them, started by the first. Two quick saves of one file
/// (a copy of the state each) land in the order they were made, so an older copy never
/// overwrites a newer one, as it could from two threads. When that thread can't start, or
/// has stopped (a save panicked), the save runs here.
pub fn write_in_order(write: impl FnOnce() + Send + 'static) {
    write_boxed(Box::new(write));
}

/// `write_in_order`, compiled once rather than for each save.
fn write_boxed(write: Write) {
    static WRITER: OnceLock<Option<Sender<Write>>> = OnceLock::new();
    let writer = WRITER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Write>();
        std::thread::Builder::new()
            .name("featherplay-writes".into())
            .spawn(move || rx.into_iter().for_each(|write| write()))
            .ok()
            .map(|_| tx)
    });
    match writer {
        Some(tx) => {
            if let Err(SendError(write)) = tx.send(write) {
                write();
            }
        }
        None => write(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, mpsc};

    use super::{blocking, blocking_on, spawn_on, write_in_order};

    /// A job's own value comes back through the box; a job that panics is the `JoinError`.
    #[tokio::test]
    async fn a_blocking_job_hands_back_its_value_or_its_panic() {
        assert_eq!(blocking(|| vec![1u8, 2]).await.unwrap(), [1, 2]);
        let rt = tokio::runtime::Handle::current();
        assert_eq!(blocking_on(&rt, || "on").await.unwrap(), "on");
        let failed = blocking(|| -> u32 { panic!("a job that fails") }).await;
        assert!(failed.unwrap_err().is_panic());
        assert_eq!(spawn_on(&rt, async { 7u64 }).await.unwrap(), 7);
    }

    /// Saves given one after another run in that order, off this thread: the last one given
    /// is the last to run.
    #[test]
    fn saves_run_in_the_order_given() {
        let done = Arc::new(Mutex::new(Vec::new()));
        for i in 0..200 {
            let done = done.clone();
            write_in_order(move || done.lock().unwrap().push(i));
        }
        let (tx, rx) = mpsc::channel();
        write_in_order(move || tx.send(()).unwrap());
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .expect("the saves ran within 10 s");
        assert_eq!(*done.lock().unwrap(), (0..200).collect::<Vec<_>>());
    }
}
