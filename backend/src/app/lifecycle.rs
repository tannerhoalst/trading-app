//! Ownership and failure monitoring for application workers.
use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use tokio::{sync::watch, task::JoinHandle};

#[derive(Clone)]
pub struct TaskSupervisor {
    inner: Arc<Inner>,
}
struct Inner {
    shutdown: watch::Sender<bool>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    failed: AtomicBool,
}
impl Default for TaskSupervisor {
    fn default() -> Self {
        Self::new()
    }
}
impl TaskSupervisor {
    pub fn new() -> Self {
        let (shutdown, _) = watch::channel(false);
        Self {
            inner: Arc::new(Inner {
                shutdown,
                tasks: Mutex::new(Vec::new()),
                failed: AtomicBool::new(false),
            }),
        }
    }
    pub fn subscribe(&self) -> watch::Receiver<bool> {
        self.inner.shutdown.subscribe()
    }
    pub fn trigger(&self) {
        self.inner.shutdown.send_replace(true);
    }
    /// Propagate a supervised child-session failure to the application owner.
    pub(crate) fn fail(&self) {
        self.inner.failed.store(true, Ordering::Release);
        self.trigger();
    }
    pub fn failed(&self) -> bool {
        self.inner.failed.load(Ordering::Acquire)
    }
    /// Register a long-running root service, which must handle graceful shutdown itself.
    pub fn register(&self, name: &'static str, handle: JoinHandle<()>) {
        self.track(name, handle, true);
    }
    /// Let workers finish their current state update and observe shutdown at a safe boundary.
    pub fn graceful_service(
        &self,
        name: &'static str,
        future: impl Future<Output = ()> + Send + 'static,
    ) {
        if *self.inner.shutdown.borrow() {
            return;
        }
        self.register(name, tokio::spawn(future));
    }
    fn track(&self, name: &'static str, handle: JoinHandle<()>, required: bool) {
        let owner = self.clone();
        let monitor = tokio::spawn(async move {
            let result = handle.await;
            if result.is_err() || (required && !*owner.inner.shutdown.borrow()) {
                tracing::error!(
                    task = name,
                    ?result,
                    "application worker failed; shutting down"
                );
                owner.inner.failed.store(true, Ordering::Release);
                owner.trigger();
            }
        });
        let mut tasks = self.inner.tasks.lock().unwrap();
        tasks.retain(|task| !task.is_finished());
        tasks.push(monitor);
    }
    /// Run cancellable work. Finite recovery jobs may finish normally.
    pub fn spawn(&self, name: &'static str, future: impl Future<Output = ()> + Send + 'static) {
        self.start(name, future, false);
    }
    pub fn service(&self, name: &'static str, future: impl Future<Output = ()> + Send + 'static) {
        self.start(name, future, true);
    }
    fn start(
        &self,
        name: &'static str,
        future: impl Future<Output = ()> + Send + 'static,
        required: bool,
    ) {
        let mut shutdown = self.subscribe();
        if *shutdown.borrow() {
            return;
        }
        self.track(
            name,
            tokio::spawn(async move {
                tokio::select! {
                    biased;
                    () = wait_for_shutdown(&mut shutdown) => {},
                    () = future => {},
                }
            }),
            required,
        );
    }
    /// Drain parents and any children registered before they stopped.
    pub async fn join(&self) {
        loop {
            let tasks = std::mem::take(&mut *self.inner.tasks.lock().unwrap());
            if tasks.is_empty() {
                break;
            }
            for task in tasks {
                let _ = task.await;
            }
        }
    }
}
pub async fn wait_for_shutdown(receiver: &mut watch::Receiver<bool>) {
    while !*receiver.borrow() {
        if receiver.changed().await.is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn failure_in_any_worker_stops_the_service() {
        let tasks = TaskSupervisor::new();
        tasks.service("pending", std::future::pending());
        tasks.service("failed", async { panic!("test worker failure") });
        tokio::time::timeout(
            std::time::Duration::from_secs(1),
            wait_for_shutdown(&mut tasks.subscribe()),
        )
        .await
        .unwrap();
        tasks.join().await;
        assert!(tasks.failed());
    }
    #[tokio::test]
    async fn finite_jobs_and_shutdown_are_not_failures() {
        let tasks = TaskSupervisor::new();
        tasks.spawn("recovery", async {});
        tasks.service("collector", std::future::pending());
        tasks.trigger();
        tasks.join().await;
        assert!(!tasks.failed());
    }
    #[tokio::test]
    async fn an_unexpected_normal_service_exit_is_a_failure() {
        let tasks = TaskSupervisor::new();
        tasks.service("ended", async {});
        wait_for_shutdown(&mut tasks.subscribe()).await;
        tasks.join().await;
        assert!(tasks.failed());
    }
    #[tokio::test]
    async fn shutdown_joins_a_graceful_writer_before_returning() {
        let tasks = TaskSupervisor::new();
        let finished = Arc::new(AtomicBool::new(false));
        let written = finished.clone();
        let mut shutdown = tasks.subscribe();
        tasks.graceful_service("writer", async move {
            wait_for_shutdown(&mut shutdown).await;
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            written.store(true, Ordering::Release);
        });
        tasks.trigger();
        tasks.join().await;
        assert!(finished.load(Ordering::Acquire));
        assert!(!tasks.failed());
    }
}
