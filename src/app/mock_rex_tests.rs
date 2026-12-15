//! A localhost mock Rex server on a thread of its own, stopped and joined when its owner drops
//! (#404), so a test that fails before a worker connects leaves no thread or socket behind.
use std::{
    future::Future,
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// How long dropping a mock waits for its thread. Stopping lands at the server's next await,
/// so this is only reached by a server stuck outside one; its thread is then left to the
/// process, and the drop still returns.
const JOIN_LIMIT: Duration = Duration::from_secs(5);

pub(super) struct MockRex {
    /// `http://127.0.0.1:<port>`, for a host worker.
    pub endpoint: String,
    /// Dropped to stop the server wherever it is waiting.
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl MockRex {
    /// Bind a localhost port and run `serve` with its listener on a thread and runtime of its
    /// own, until `serve` returns (a worker's close frame) or this is dropped.
    pub fn serve<F, S>(serve: S) -> Self
    where
        S: FnOnce(tokio::net::TcpListener) -> F + Send + 'static,
        F: Future<Output = ()>,
    {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                tokio::select! {
                    () = serve(listener) => {}
                    _ = stopped => {}
                }
            });
        });
        Self {
            endpoint,
            stop: Some(stop),
            thread: Some(thread),
        }
    }
}

impl Drop for MockRex {
    fn drop(&mut self) {
        drop(self.stop.take());
        let Some(thread) = self.thread.take() else {
            return;
        };
        let deadline = Instant::now() + JOIN_LIMIT;
        while !thread.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        // A server that panicked has already said so on stderr, as it did before it was
        // joined; its test fails on what the worker never got.
        if thread.is_finished() {
            let _ = thread.join();
        } else {
            eprintln!("mock Rex server thread did not stop within {JOIN_LIMIT:?}; left detached");
        }
    }
}

/// A mock that no client ever reaches stops at once when dropped: its thread ends, which drops
/// what the server held, and its port no longer takes connections.
#[test]
fn a_mock_dropped_before_any_client_connects_joins_promptly() {
    let held = std::sync::Arc::new(());
    let mine = held.clone();
    let (ready, waiting) = std::sync::mpsc::sync_channel(1);
    let rex = MockRex::serve(move |listener| async move {
        let _mine = mine;
        ready.send(()).unwrap();
        let _ = listener.accept().await;
    });
    // Time only the stop of an accept already waiting, not the thread's start.
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    let address = rex.endpoint.strip_prefix("http://").unwrap().to_owned();
    let started = Instant::now();
    drop(rex);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(std::sync::Arc::strong_count(&held), 1, "the server is gone");
    let refused = std::net::TcpStream::connect(&address).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::ConnectionRefused);
}
