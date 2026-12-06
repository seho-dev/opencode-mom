use super::common::*;
use serde_json::json;

#[tokio::test(flavor = "current_thread")]
async fn queued_unit_close_rechecks_generation_before_selecting_target() {
    let server = TestServer::start(1).await;
    let session = server.legacy_session().await;
    let generation = server.proxy.generation();
    let process_id = session.process_id();
    let update = server.proxy.updates.lock().await;
    let mut closing = Box::pin(server.proxy.close_unit(&process_id, generation));
    assert!(futures::poll!(&mut closing).is_pending());
    tokio::task::yield_now().await;
    server
        .proxy
        .generation
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let mut snapshot = Box::pin(server.proxy.process_snapshot());
    assert!(futures::poll!(&mut snapshot).is_pending());
    drop(update);

    assert_eq!(
        closing.await.unwrap_err().code,
        crate::error::ErrorCode::ValidationFailed
    );
    let (next_generation, processes) = snapshot.await;
    assert_eq!(next_generation, generation + 1);
    assert_eq!(processes.len(), 1);
    assert_eq!(processes[0].summary().0, process_id);
    assert!(!session.is_process_closed());
    assert_eq!(server.legacy_sessions.active_count().await, 1);
    assert_eq!(server.budget.available_permits(), 0);
    server.close().await;
}
#[tokio::test(flavor = "current_thread")]
async fn final_cleanup_waits_for_pending_session_handoff() {
    let server = TestServer::start(1).await;
    let service = server.proxy.config().await.services[0].clone();
    let epoch = server.proxy.request_token().await;
    let proxy_token = server.proxy.request_token().await;
    let pending = server
        .legacy_sessions
        .create_session(
            &service,
            server.budget.try_acquire().unwrap(),
            300,
            server.proxy.admission.clone(),
            epoch.clone(),
            proxy_token.clone(),
        )
        .await
        .unwrap();
    let session = pending.session().clone();
    let proxy = server.proxy.clone();
    let joining = tokio::spawn(async move { proxy.join_cleanup().await });
    tokio::task::yield_now().await;
    assert!(!joining.is_finished());
    drop(pending);
    tokio::time::timeout(DEADLINE, joining)
        .await
        .unwrap()
        .unwrap();
    assert!(session.is_process_closed());
    assert_eq!(server.legacy_sessions.active_count().await, 0);
    server.close().await;
}
#[tokio::test(flavor = "current_thread")]
async fn unit_close_waits_for_actual_cleanup_after_timeout() {
    let mut server = TestServer::start(1).await;
    let work = Arc::new(crate::accepted_work::AcceptedWork::default());
    Arc::get_mut(&mut server.proxy).unwrap().accepted_work = work.clone();
    let session = server.legacy_session().await;
    let process_id = session.process_id();
    let generation = server.proxy.generation();
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let blocking = tokio::task::spawn_blocking(move || {
        entered_tx.send(()).unwrap();
        release_rx.recv().unwrap();
        Ok(())
    });
    entered_rx.await.unwrap();
    let previous = session.task.lock().await.replace(blocking).unwrap();
    previous.abort();
    let _ = previous.await;
    let error = server
        .proxy
        .close_unit(&process_id, generation)
        .await
        .unwrap_err();
    assert!(error.message.contains("timed out"));
    assert!(!server.proxy.cleanup_failed());
    assert_eq!(work.active(), 1);
    assert!(tokio::time::timeout(Duration::from_millis(30), work.join())
        .await
        .is_err());
    release_tx.send(()).unwrap();
    tokio::time::timeout(DEADLINE, work.join()).await.unwrap();
    assert_eq!(server.legacy_sessions.active_count().await, 0);
    assert!(session.is_process_closed());
    assert_eq!(server.budget.available_permits(), 1);
    server.close().await;
}
#[tokio::test(flavor = "current_thread")]
async fn cancelled_process_close_waiter_still_cleans_the_legacy_session() {
    let server = TestServer::start(1).await;
    let session = server.legacy_session().await;
    let process_id = session.process_id();
    let update = server.proxy.updates.lock().await;
    let mut closing = Box::pin(
        server
            .proxy
            .close_unit(&process_id, server.proxy.generation()),
    );
    assert!(futures::poll!(&mut closing).is_pending());
    drop(closing);
    drop(update);
    tokio::time::timeout(DEADLINE, async {
        while server.legacy_sessions.active_count().await != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("unit teardown must outlive its caller");
    assert!(session.is_process_closed());
    assert!(session.task.lock().await.is_none());
    assert!(session
        .create_standalone_stream()
        .await
        .is_err());
    assert_eq!(server.budget.available_permits(), 1);
    server.close().await;
}
#[tokio::test(flavor = "current_thread")]
async fn cancelled_legacy_close_waiter_still_reaps_after_bridge_join() {
    let server = TestServer::start(1).await;
    let session = server.legacy_session().await;
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let blocking = tokio::task::spawn_blocking(move || {
        let _ = entered_tx.send(());
        release_rx.recv().unwrap();

        Ok(())
    });
    entered_rx.await.unwrap();
    let previous = session.task.lock().await.replace(blocking).unwrap();
    // Keep the original bridge from closing the owner naturally.
    previous.abort();
    let _ = previous.await;
    let mut close = Box::pin(session.close());
    assert!(futures::poll!(&mut close).is_pending());
    tokio::task::yield_now().await;
    drop(close);
    release_tx.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while !session.is_process_closed() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("session cleanup must outlive its waiter");
    assert_eq!(server.budget.available_permits(), 1);
    server.close().await;
}
#[tokio::test]
async fn legacy_bridge_join_failure_is_visible_after_owner_cleanup() {
    let server = TestServer::start(2).await;
    let session = server.legacy_session().await;
    let failed = tokio::spawn(async { panic!("fake bridge panic") });
    let previous = session.task.lock().await.replace(failed).unwrap();
    previous.abort();
    let _ = previous.await;
    tokio::task::yield_now().await;
    let outcome = session.close().await;
    assert!(
        format!("{outcome:?}").contains("panic"),
        "cleanup error was lost: {outcome:?}"
    );
    assert!(session.is_process_closed());
    assert_eq!(server.budget.available_permits(), 2);
    let second = server.legacy_session().await;
    assert!(server.proxy.shutdown(DEADLINE).await.is_err());
    assert!(second.is_process_closed());
    assert_eq!(server.budget.available_permits(), 2);
    assert_eq!(server.legacy_sessions.active_count().await, 0);
    server.http.shutdown(DEADLINE).await.unwrap();
}
#[tokio::test(flavor = "current_thread")]
async fn cancelled_bulk_cleanup_still_finishes_every_session() {
    let server = TestServer::start(2).await;
    let mut sessions = Vec::new();
    for _ in 0..2 {
        sessions.push(server.legacy_session().await);
    }

    let mut closing = Box::pin(server.legacy_sessions.close_all());
    assert!(futures::poll!(&mut closing).is_pending());
    drop(closing);
    tokio::time::timeout(DEADLINE, async {
        loop {
            if server.legacy_sessions.active_count().await == 0
                && sessions.iter().all(|session| session.is_process_closed())
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(server.budget.available_permits(), 2);
    server.close().await;
}
#[tokio::test(flavor = "current_thread")]
async fn concurrent_bulk_cleanup_waits_for_the_same_drained_sessions() {
    let server = TestServer::start(1).await;
    let session = server.legacy_session().await;
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let blocking = tokio::task::spawn_blocking(move || {
        let _ = entered_tx.send(());
        release_rx.recv().unwrap();

        Ok(())
    });
    entered_rx.await.unwrap();
    let previous = session.task.lock().await.replace(blocking).unwrap();
    previous.abort();
    let _ = previous.await;
    let mut first = Box::pin(server.legacy_sessions.close_all());
    assert!(futures::poll!(&mut first).is_pending());
    while server.legacy_sessions.active_count().await != 0 {
        tokio::task::yield_now().await;
    }

    let mut second = Box::pin(server.legacy_sessions.close_all());
    assert!(futures::poll!(&mut second).is_pending());
    tokio::task::yield_now().await;
    let still_waiting = futures::poll!(&mut second).is_pending();
    release_tx.send(()).unwrap();
    first.await.unwrap();
    assert!(
        still_waiting,
        "concurrent cleanup returned before the drained bridge finished"
    );
    second.await.unwrap();
    assert_eq!(server.budget.available_permits(), 1);
    server.close().await;
}
