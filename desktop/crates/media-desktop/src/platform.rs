#[cfg(not(target_arch = "wasm32"))]
pub use tokio::{runtime::Runtime, task::JoinHandle};

#[cfg(not(target_arch = "wasm32"))]
pub trait TaskBound: Send {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Send> TaskBound for T {}

#[cfg(target_arch = "wasm32")]
pub trait TaskBound {}
#[cfg(target_arch = "wasm32")]
impl<T> TaskBound for T {}

#[cfg(target_arch = "wasm32")]
pub use browser::{JoinHandle, Runtime};

#[cfg(target_arch = "wasm32")]
mod browser {
    use std::{cell::Cell, future::Future, rc::Rc};

    use futures_util::future::{AbortHandle, Abortable};

    pub struct Runtime;

    pub struct JoinHandle<T> {
        abort: AbortHandle,
        finished: Rc<Cell<bool>>,
        output: std::marker::PhantomData<T>,
    }

    impl<T> JoinHandle<T> {
        pub fn abort(&self) {
            self.abort.abort();
        }

        pub fn is_finished(&self) -> bool {
            self.finished.get()
        }
    }

    impl Runtime {
        pub fn new() -> std::io::Result<Self> {
            Ok(Self)
        }

        pub fn spawn(&self, task: impl Future<Output = ()> + 'static) -> JoinHandle<()> {
            let (abort, registration) = AbortHandle::new_pair();
            let finished = Rc::new(Cell::new(false));
            let completion = finished.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let _ = Abortable::new(task, registration).await;
                completion.set(true);
            });
            JoinHandle {
                abort,
                finished,
                output: std::marker::PhantomData,
            }
        }
    }
}
