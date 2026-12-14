//! Boxed tokio spawns and blocking jobs, so tokio's task code is compiled once for the
//! crate's network tasks and file writes (and folded with the controller's and the streams
//! crate's identical types under LTO) rather than once for each kind. A spawn costs one
//! allocation, a blocking job two more (its closure and its result).

use std::any::Any;
use std::future::Future;
use std::io;
use std::pin::Pin;

use tokio::runtime::Handle;
use tokio::task::JoinHandle;

/// A blocking job's result, its type erased (`on_disk`).
type Erased = Box<dyn Any + Send>;

/// `rt.spawn(task)`, boxed.
pub(crate) fn spawn_boxed(
    rt: &Handle,
    task: impl Future<Output = ()> + Send + 'static,
) -> JoinHandle<()> {
    rt.spawn(Box::pin(task) as Pin<Box<dyn Future<Output = ()> + Send>>)
}

/// `tokio::task::spawn_blocking(op)`, awaited, for file I/O; a job that panicked or a runtime
/// shutting down is the error `write task: …`.
pub(crate) async fn on_disk<T: Send + 'static>(
    op: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let job: Box<dyn FnOnce() -> Erased + Send> = Box::new(move || Box::new(op()) as Erased);
    let done = tokio::task::spawn_blocking(job)
        .await
        .map_err(|e| io::Error::other(format!("write task: {e}")))?;
    *done
        .downcast::<io::Result<T>>()
        .expect("a blocking job's own type")
}
