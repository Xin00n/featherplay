//! Boxed tokio spawns and blocking jobs, so tokio's task code is compiled once across the
//! crate (and folded with the controller's identical erased types under LTO).

use std::any::Any;
use std::future::Future;
use std::io;
use std::pin::Pin;

use tokio::task::{JoinError, JoinHandle};

type Erased = Box<dyn Any + Send>;

pub(crate) fn spawn_boxed(task: impl Future<Output = ()> + Send + 'static) -> JoinHandle<()> {
    tokio::spawn(Box::pin(task) as Pin<Box<dyn Future<Output = ()> + Send>>)
}

pub(crate) fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> impl Future<Output = Result<T, JoinError>> + Send {
    typed(tokio::task::spawn_blocking(erase(work)))
}

pub(crate) async fn on_disk<T: Send + 'static>(
    op: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    blocking(op)
        .await
        .unwrap_or_else(|_| Err(io::Error::other("background task failed")))
}

fn erase<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Box<dyn FnOnce() -> Erased + Send> {
    Box::new(move || Box::new(work()) as Erased)
}

async fn typed<T: 'static>(job: JoinHandle<Erased>) -> Result<T, JoinError> {
    job.await
        .map(|value| *value.downcast::<T>().expect("a blocking job's own type"))
}
