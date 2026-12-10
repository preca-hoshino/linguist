#![allow(
    clippy::missing_docs_in_private_items,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::type_complexity
)]

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};

use super::{BYTE_PERMIT_GRANULARITY, RuntimeAdmission, RuntimeAdmissionPermit};

struct TestJob {
    reply: oneshot::Sender<()>,
    permit: RuntimeAdmissionPermit,
    started: oneshot::Sender<()>,
    release: oneshot::Receiver<()>,
    exited: oneshot::Sender<()>,
    discarded: oneshot::Sender<()>,
}

async fn test_worker(mut jobs: mpsc::Receiver<TestJob>) {
    while let Some(job) = jobs.recv().await {
        if job.reply.is_closed() {
            let TestJob { discarded, .. } = job;
            let _ = discarded.send(());
            continue;
        }
        let TestJob {
            reply,
            permit,
            started,
            release,
            exited,
            discarded: _,
        } = job;
        let _ = started.send(());
        let _ = release.await;
        let _ = reply.send(());
        drop(permit);
        let _ = exited.send(());
    }
}

fn job(
    permit: RuntimeAdmissionPermit,
) -> (
    TestJob,
    oneshot::Receiver<()>,
    oneshot::Receiver<()>,
    oneshot::Sender<()>,
    oneshot::Receiver<()>,
    oneshot::Receiver<()>,
) {
    let (reply, reply_rx) = oneshot::channel();
    let (started, started_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel();
    let (exited, exited_rx) = oneshot::channel();
    let (discarded, discarded_rx) = oneshot::channel();
    (
        TestJob {
            reply,
            permit,
            started,
            release: release_rx,
            exited,
            discarded,
        },
        reply_rx,
        started_rx,
        release_tx,
        exited_rx,
        discarded_rx,
    )
}

#[tokio::test]
async fn active_and_queued_jobs_share_one_bounded_capacity() {
    let admission = Arc::new(RuntimeAdmission::with_capacities(
        2,
        2,
        0,
        1024 * 1024,
        Duration::from_secs(1),
    ));
    let (tx, rx) = mpsc::channel(2);
    let worker = tokio::spawn(test_worker(rx));

    let (first, first_reply, first_started, release_first, first_exited, _) =
        job(admission.foreground(1).await.unwrap());
    tx.send(first).await.unwrap();
    first_started.await.unwrap();

    let (second, second_reply, mut second_started, release_second, second_exited, _) =
        job(admission.foreground(1).await.unwrap());
    tx.send(second).await.unwrap();
    assert_eq!(admission.stats().active_total, 2);
    assert_eq!(admission.stats().active_foreground, 2);
    assert_eq!(admission.total.available_permits(), 0);
    assert!(
        second_started.try_recv().is_err(),
        "second job remains queued behind the first"
    );

    assert!(admission.try_foreground(1).is_none());
    release_first.send(()).unwrap();
    first_reply.await.unwrap();
    first_exited.await.unwrap();
    second_started.await.unwrap();
    release_second.send(()).unwrap();
    second_reply.await.unwrap();
    second_exited.await.unwrap();
    assert_eq!(admission.stats().active_total, 0);
    drop(tx);
    worker.await.unwrap();
}

#[tokio::test]
async fn queued_cancelled_job_is_discarded_before_execution() {
    let admission = Arc::new(RuntimeAdmission::with_capacities(
        2,
        2,
        0,
        1024 * 1024,
        Duration::from_secs(1),
    ));
    let (tx, rx) = mpsc::channel(2);
    let worker = tokio::spawn(test_worker(rx));
    let (first, first_reply, first_started, release_first, first_exited, _) =
        job(admission.foreground(1).await.unwrap());
    tx.send(first).await.unwrap();
    first_started.await.unwrap();

    let (second, second_reply, second_started, _release_second, second_exited, second_discarded) =
        job(admission.foreground(1).await.unwrap());
    tx.send(second).await.unwrap();
    drop(second_reply);
    release_first.send(()).unwrap();
    first_reply.await.unwrap();
    first_exited.await.unwrap();
    second_discarded.await.unwrap();
    assert!(
        second_started.await.is_err(),
        "cancelled queued work must not start"
    );
    assert!(second_exited.await.is_err());
    assert_eq!(admission.stats().active_total, 0);
    drop(tx);
    worker.await.unwrap();
}

#[tokio::test]
async fn running_job_keeps_capacity_until_execution_exits_after_caller_cancels() {
    let admission = Arc::new(RuntimeAdmission::with_capacities(
        1,
        1,
        0,
        1024 * 1024,
        Duration::from_secs(1),
    ));
    let (tx, rx) = mpsc::channel(1);
    let worker = tokio::spawn(test_worker(rx));
    let (running, caller_reply, started, release, exited, _) =
        job(admission.foreground(1).await.unwrap());
    tx.send(running).await.unwrap();
    started.await.unwrap();
    drop(caller_reply);
    assert_eq!(admission.stats().active_total, 1);
    assert!(admission.try_foreground(1).is_none());
    release.send(()).unwrap();
    exited.await.unwrap();
    assert_eq!(admission.stats().active_total, 0);
    drop(tx);
    worker.await.unwrap();
}

#[tokio::test]
async fn oversized_estimated_payload_is_rejected_before_admission() {
    let admission =
        RuntimeAdmission::with_capacities(2, 2, 0, BYTE_PERMIT_GRANULARITY, Duration::from_secs(1));
    assert!(
        admission
            .foreground(BYTE_PERMIT_GRANULARITY + 1)
            .await
            .is_err()
    );
    assert_eq!(admission.stats().rejected, 1);
    assert_eq!(admission.stats().active_total, 0);
}

#[tokio::test]
async fn billing_waits_out_transient_byte_pressure_without_rejection() {
    let foreground_wait = Duration::from_millis(10);
    let admission =
        RuntimeAdmission::with_capacities(2, 1, 1, BYTE_PERMIT_GRANULARITY, foreground_wait);
    let foreground = admission.foreground(1).await.unwrap();
    let mut billing = std::pin::pin!(admission.billing(1));
    assert!(
        tokio::time::timeout(foreground_wait * 3, billing.as_mut())
            .await
            .is_err()
    );
    assert_eq!(admission.stats().rejected, 0);
    assert_eq!(admission.stats().admitted, 1);

    drop(foreground);
    let permit = tokio::time::timeout(Duration::from_secs(1), billing)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(admission.stats().active_billing, 1);
    assert_eq!(admission.stats().admitted, 2);
    drop(permit);
    assert_eq!(admission.stats().active_estimated_bytes, 0);
}

#[tokio::test]
async fn billing_reserve_does_not_consume_foreground_capacity() {
    let admission = RuntimeAdmission::with_capacities(3, 2, 1, 1024 * 1024, Duration::from_secs(1));
    let _billing = admission.billing(1).await.unwrap();
    let _first = admission.foreground(1).await.unwrap();
    let _second = admission.foreground(1).await.unwrap();
    assert_eq!(admission.stats().active_total, 3);
    assert_eq!(admission.stats().active_billing, 1);
    assert_eq!(admission.stats().active_foreground, 2);
}
