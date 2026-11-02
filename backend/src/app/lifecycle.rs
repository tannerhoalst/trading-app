//! Ownership and failure monitoring for application workers.
use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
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
    incomplete: AtomicBool,
    policy: ShutdownPolicy,
}
/// Network work can be cancelled; writers get a longer drain deadline and are never aborted.
#[derive(Clone, Copy)]
struct ShutdownPolicy {
    warn_after: Duration,
    cancel_after: Duration,
    drain_after: Duration,
}
impl Default for ShutdownPolicy {
    fn default() -> Self {
        Self {
            warn_after: Duration::from_secs(5),
            cancel_after: Duration::from_secs(10),
            drain_after: Duration::from_secs(120),
        }
    }
}

impl Default for TaskSupervisor {
    fn default() -> Self {
        Self::new()
    }
}
impl TaskSupervisor {
    pub fn new() -> Self {
        Self::with_policy(ShutdownPolicy::default())
    }
    fn with_policy(policy: ShutdownPolicy) -> Self {
        let (shutdown, _) = watch::channel(false);
        Self {
            inner: Arc::new(Inner {
                shutdown,
                tasks: Mutex::new(Vec::new()),
                failed: AtomicBool::new(false),
                incomplete: AtomicBool::new(false),
                policy,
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
        self.track(name, handle, true, false);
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
        self.register_writer(name, tokio::spawn(future));
    }
    /// Finite persistence work may finish normally and must drain once admitted.
    pub fn spawn_writer(
        &self,
        name: &'static str,
        future: impl Future<Output = ()> + Send + 'static,
    ) {
        if *self.inner.shutdown.borrow() {
            return;
        }
        self.track(name, tokio::spawn(future), false, true);
    }
    pub fn register_writer(&self, name: &'static str, handle: JoinHandle<()>) {
        self.track(name, handle, true, true);
    }
    pub(crate) fn incomplete_shutdown(&self) {
        self.inner.incomplete.store(true, Ordering::Release);
        self.fail();
    }
    fn track(&self, name: &'static str, mut handle: JoinHandle<()>, required: bool, drain: bool) {
        let owner = self.clone();
        let mut shutdown = self.subscribe();
        let policy = self.inner.policy;
        let monitor = tokio::spawn(async move {
            let result = tokio::select! {
                result = &mut handle => Some(result),
                () = wait_for_shutdown(&mut shutdown) => {
                    let started = tokio::time::Instant::now();
                    let deadline = started + if drain { policy.drain_after } else { policy.cancel_after };
                    let result = match tokio::time::timeout(policy.warn_after, &mut handle).await {
                        Ok(result) => Some(result),
                        Err(_) => {
                            tracing::warn!(event = "task.shutdown_slow", task = name, draining = drain,
                                elapsed_ms = started.elapsed().as_millis() as u64, "waiting for worker shutdown");
                            match tokio::time::timeout_at(deadline, &mut handle).await {
                                Ok(result) => Some(result),
                                Err(_) if !drain => {
                                    tracing::error!(event = "task.shutdown_timeout", task = name, "cancelling worker after shutdown deadline");
                                    owner.fail();
                                    handle.abort();
                                    let _ = handle.await;
                                    None
                                }
                                Err(_) => {
                                    // Dropping the handle detaches rather than aborting an in-flight write.
                                    // The caller must stop without taking a final checkpoint or starting a new market.
                                    tracing::error!(event = "task.shutdown_incomplete", task = name,
                                        "writer drain deadline exceeded; final checkpoint is unsafe");
                                    owner.incomplete_shutdown();
                                    None
                                }
                            }
                        }
                    };
                    tracing::debug!(event = "task.stopped", task = name, elapsed_ms = started.elapsed().as_millis() as u64,
                        completed = result.is_some(), "worker shutdown observed");
                    result
                }
            };
            if let Some(result) = result {
                if result.is_err() || (required && !*owner.inner.shutdown.borrow()) {
                    tracing::error!(
                        task = name,
                        ?result,
                        "application worker failed; shutting down"
                    );
                    owner.fail();
                }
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
            false,
        );
    }
    /// Bound the final persistence phase without aborting an underlying blocking write.
    pub async fn finish_write<T>(
        &self,
        name: &'static str,
        future: impl Future<Output = T>,
    ) -> Result<T, &'static str> {
        tokio::pin!(future);
        let started = tokio::time::Instant::now();
        if let Ok(value) = tokio::time::timeout(self.inner.policy.warn_after, &mut future).await {
            return Ok(value);
        }
        tracing::warn!(
            event = "task.shutdown_slow",
            task = name,
            "waiting for final persistence"
        );
        match tokio::time::timeout_at(started + self.inner.policy.drain_after, future).await {
            Ok(value) => Ok(value),
            Err(_) => {
                self.incomplete_shutdown();
                tracing::error!(
                    event = "task.shutdown_incomplete",
                    task = name,
                    "final persistence deadline exceeded"
                );
                Err("final persistence deadline exceeded")
            }
        }
    }

    /// Drain parents and any children registered before they stopped.
    pub async fn join(&self) -> Result<(), &'static str> {
        loop {
            let tasks = std::mem::take(&mut *self.inner.tasks.lock().unwrap());
            if tasks.is_empty() {
                return if self.inner.incomplete.load(Ordering::Acquire) {
                    Err("shutdown incomplete: writer drain deadline exceeded")
                } else {
                    Ok(())
                };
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
        tasks.join().await.unwrap();
        assert!(tasks.failed());
    }
    #[tokio::test]
    async fn finite_jobs_and_shutdown_are_not_failures() {
        let tasks = TaskSupervisor::new();
        tasks.spawn("recovery", async {});
        tasks.service("collector", std::future::pending());
        tasks.trigger();
        tasks.join().await.unwrap();
        assert!(!tasks.failed());
    }
    #[tokio::test]
    async fn an_unexpected_normal_service_exit_is_a_failure() {
        let tasks = TaskSupervisor::new();
        tasks.service("ended", async {});
        wait_for_shutdown(&mut tasks.subscribe()).await;
        tasks.join().await.unwrap();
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
        tasks.join().await.unwrap();
        assert!(finished.load(Ordering::Acquire));
        assert!(!tasks.failed());
    }
    fn short_policy() -> ShutdownPolicy {
        ShutdownPolicy {
            warn_after: Duration::from_millis(5),
            cancel_after: Duration::from_millis(15),
            drain_after: Duration::from_millis(30),
        }
    }
    #[tokio::test]
    async fn stuck_network_worker_is_aborted_at_its_deadline() {
        let tasks = TaskSupervisor::with_policy(short_policy());
        let handle = tokio::spawn(std::future::pending());
        let abort = handle.abort_handle();
        tasks.register("stuck socket", handle);
        tasks.trigger();
        tokio::time::timeout(Duration::from_secs(1), tasks.join())
            .await
            .unwrap()
            .unwrap();
        assert!(abort.is_finished());
        assert!(tasks.failed());
    }
    #[tokio::test]
    async fn writer_timeout_reports_incomplete_without_aborting_the_write() {
        let tasks = TaskSupervisor::with_policy(short_policy());
        let (release, wait) = tokio::sync::oneshot::channel();
        let (finished, completion) = tokio::sync::oneshot::channel();
        tasks.graceful_service("delayed writer", async move {
            wait.await.unwrap();
            finished.send(()).unwrap();
        });
        tasks.trigger();
        assert!(tokio::time::timeout(Duration::from_secs(1), tasks.join())
            .await
            .unwrap()
            .is_err());
        assert!(tasks.failed());
        release.send(()).unwrap();
        completion.await.unwrap();
    }
    #[tokio::test]
    async fn final_write_deadline_returns_an_error_instead_of_reporting_a_saved_checkpoint() {
        let tasks = TaskSupervisor::with_policy(short_policy());
        assert!(tasks
            .finish_write("final checkpoint", std::future::pending::<()>())
            .await
            .is_err());
        assert!(tasks.join().await.is_err());
    }
}
