use super::*;
use crate::accepted_work::AcceptedWork;
use crate::error::MutationDisposition;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

// Exercises the boundary used by commands/island.rs: the whole island mutation
// (service.request(..) plus operation.finish) runs inside AcceptedWork::run_mutation.
// A fresh registry is used on purpose so a test never closes the process-global
// accepted_work::global() and poisons every other test.
//
// The service (and its reqwest client) is built and dropped on the calling
// thread outside any Tokio runtime, matching the existing Island tests, because
// reqwest's blocking runtime cannot be dropped from within an async context.
struct FakeApi {
    address: SocketAddr,
    stopping: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl FakeApi {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let thread = thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut bytes = Vec::new();
                while !bytes.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    bytes.push(byte[0]);
                }
                let request = String::from_utf8(bytes).unwrap();
                let target = request.split_whitespace().nth(1).unwrap();
                let body = if target == "/api/info" {
                    serde_json::json!({"version": "2.0.22", "pid": 42})
                } else {
                    serde_json::json!({"data": []})
                }
                .to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 Fixture\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        Self {
            address,
            stopping,
            thread: Some(thread),
        }
    }

    fn api(&self) -> IslandApi {
        api::test_api(&format!("http://{}", self.address))
    }
}

impl Drop for FakeApi {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.address);
        self.thread.take().unwrap().join().unwrap();
    }
}

fn enabled_service(server: &FakeApi) -> Arc<IslandService> {
    let service = Arc::new(IslandService::default());
    {
        let mut cache = lock(&service.cache);
        cache.enabled = true;
        cache.generation = 7;
        cache.start_actions();
        cache.api = Some(server.api());
    }
    service
}

#[test]
fn accepted_island_mutation_survives_caller_disconnect_and_joins() {
    let server = FakeApi::new();
    let work = Arc::new(AcceptedWork::default());
    let service = enabled_service(&server);
    let (entered, entered_rx) = tokio::sync::oneshot::channel();
    let (release, release_rx) = tokio::sync::oneshot::channel::<()>();
    let finished = Arc::new(AtomicBool::new(false));

    tauri::async_runtime::block_on(async move {
        let runner = {
            let work = work.clone();
            let finished = finished.clone();
            let service = service.clone();
            tokio::spawn(async move {
                work.run_mutation(async move {
                    let operation = crate::logging::operation(LogType::Island, "island_send");
                    // The stub action stands in for api.send: it only needs to be
                    // observably in flight, then complete, for the permit lifecycle.
                    let result = service
                        .request(
                            7,
                            move |_| async move {
                                entered.send(()).unwrap();
                                let _ = release_rx.await;
                                finished.store(true, Ordering::SeqCst);
                                Ok::<(), AppError>(())
                            },
                            true,
                        )
                        .await;
                    operation.finish(&result);
                    result
                })
                .await
            })
        };

        entered_rx.await.unwrap();
        runner.abort();
        assert!(runner.await.unwrap_err().is_cancelled());

        // Accepted worker outlives its caller and still holds the permit.
        assert_eq!(work.active(), 1);
        work.close();
        let rejected = work.run(async {}).await.unwrap_err();
        assert_eq!(
            rejected.outcome.unwrap().disposition,
            MutationDisposition::NotDispatched
        );
        assert!(tokio::time::timeout(Duration::from_millis(30), work.join())
            .await
            .is_err());

        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(2), work.join())
            .await
            .unwrap();
        assert_eq!(work.active(), 0);
        assert!(finished.load(Ordering::SeqCst));
        assert_eq!(work.dispositions(), [0, 0, 1, 0, 0]);
    });
}

#[test]
fn closed_admission_does_not_dispatch_new_island_mutation() {
    let server = FakeApi::new();
    let work = Arc::new(AcceptedWork::default());
    let service = enabled_service(&server);
    let dispatched = Arc::new(AtomicBool::new(false));
    let flag = dispatched.clone();

    let work_clone = work.clone();
    let error = tauri::async_runtime::block_on(async move {
        work_clone.close();
        work_clone
            .run({
                let service = service.clone();
                async move {
                    service
                        .request(
                            7,
                            move |_| {
                                flag.store(true, Ordering::SeqCst);
                                async { Ok::<(), AppError>(()) }
                            },
                            true,
                        )
                        .await
                }
            })
            .await
            .unwrap_err()
    });

    assert_eq!(
        error.outcome.unwrap().disposition,
        MutationDisposition::NotDispatched
    );
    // The mutation body never ran, so nothing was dispatched upstream.
    assert!(!dispatched.load(Ordering::SeqCst));
    assert_eq!(work.active(), 0);
}
