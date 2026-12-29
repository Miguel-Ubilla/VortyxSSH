//! Reconnect timing of the metrics poller, exercised by way of `MetricsScheduler`.
//!
//! The listener takes a TCP connection and discards it, so each SSH connect
//! fails just as an unreachable host would — sufficient to test the backoff
//! with no SSH server involved.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::mpsc;

use vortyx_engine::notices::EngineEvent;
use vortyx_engine::ssh::entry::{HostEntry, LinkState, WatchMode};
use vortyx_engine::ssh::scheduler::MetricsScheduler;

/// Tallies the connections, replying to none of them.
async fn dead_listener() -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local addr").port();
    let dials = Arc::new(AtomicUsize::new(0));

    let counter = Arc::clone(&dials);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            counter.fetch_add(1, Ordering::SeqCst);
            drop(stream);
        }
    });

    (port, dials)
}

fn unreachable_host(port: u16) -> HostEntry {
    HostEntry {
        name: String::from("probe"),
        hostname: String::from("127.0.0.1"),
        port,
        ..HostEntry::default()
    }
}

/// Consumes events, so a full channel can never block the poller being tested.
fn drain(mut rx: mpsc::Receiver<EngineEvent>) {
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
}

/// Blocks until `dials` hits `target`, or until `limit` of the test clock has passed.
/// Polling instead of sleeping for a fixed span keeps the count off the critical
/// path: the listener bumps it from its own task.
async fn wait_for_dials(dials: &AtomicUsize, target: usize, limit: Duration) -> bool {
    tokio::time::timeout(limit, async {
        while dials.load(Ordering::SeqCst) < target {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .is_ok()
}

#[tokio::test(start_paused = true)]
async fn case_refresh_signal_does_not_shorten_the_reconnect_backoff() {
    let (port, dials) = dead_listener().await;
    let (tx, rx) = mpsc::channel(64);
    drain(rx);

    let manager =
        MetricsScheduler::launch(vec![unreachable_host(port)], tx, Duration::from_secs(30));
    assert!(
        wait_for_dials(&dials, 1, Duration::from_secs(60)).await,
        "the poller never dialled at all"
    );

    // Twelve nudges over two minutes — this reproduces the GUI's refresh timer when set
    // to its shortest interval.
    for _ in 0..12 {
        manager.nudge_all();
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
    manager.halt();

    // The backoff goes 30, 60, 120: at most four dials in the 120 s after the
    // first one. If the signals were honoured, each of them would dial.
    let dialled = dials.load(Ordering::SeqCst);
    assert!(
        dialled <= 4,
        "expected the backoff schedule to hold, got {dialled} dials"
    );
}

#[tokio::test(start_paused = true)]
async fn case_unreachable_host_keeps_retrying_on_its_own_schedule() {
    let (port, dials) = dead_listener().await;
    let (tx, rx) = mpsc::channel(64);
    drain(rx);

    let manager =
        MetricsScheduler::launch(vec![unreachable_host(port)], tx, Duration::from_secs(30));
    let retried = wait_for_dials(&dials, 2, Duration::from_secs(300)).await;
    manager.halt();

    // A host that no longer answers gets retried rather than abandoned.
    assert!(retried, "the poller stopped retrying an unreachable host");
}

// This one uses the real clock, unlike the tests next to it: a paused clock advances on its
// own whenever the runtime is idle, which happens while the loopback connect sits in the IO
// driver — so `REACH_TIMEOUT` passes in virtual time and the open port looks dead.
#[tokio::test]
async fn case_reachability_host_is_probed_without_an_ssh_session() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local addr").port();
    tokio::spawn(async move { while listener.accept().await.is_ok() {} });

    let host = HostEntry {
        monitoring: WatchMode::TcpPort,
        // The probe port takes precedence over the SSH port, which is dead on purpose here.
        port: 1,
        monitor_port: Some(port),
        ..unreachable_host(port)
    };
    let (tx, mut rx) = mpsc::channel(64);
    let manager = MetricsScheduler::launch(vec![host], tx, Duration::from_secs(30));

    // Limited in time: the poller never closes the channel, so waiting without a bound would
    // hang rather than fail once the expected status stops arriving. These are real seconds,
    // well beyond `REACH_TIMEOUT`: a budget equal to it would run out on the very dial
    // it is supposed to watch retry.
    let reachable = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(event) = rx.recv().await {
            if let EngineEvent::LinkStateChanged(_, LinkState::Online) = event {
                return true;
            }
        }
        false
    })
    .await;
    assert_eq!(
        reachable,
        Ok(true),
        "the probe never reported the port as reachable"
    );

    // The probe has stabilised, so the clock can be paused from here on: sitting through
    // the cycles below in real seconds would turn this into a two-minute test. A dial that
    // now times out against the virtual clock merely reports a status, and that is
    // something this half tolerates in any case.
    tokio::time::pause();

    // During the cycles that follow, it reports status alone — metrics would be
    // made up. The test passes if time runs out without any metrics event.
    let stray_metrics = tokio::time::timeout(Duration::from_secs(120), async {
        while let Some(event) = rx.recv().await {
            if matches!(event, EngineEvent::MetricsSampled(..)) {
                return true;
            }
        }
        false
    })
    .await;
    manager.halt();

    assert_ne!(
        stray_metrics,
        Ok(true),
        "a tcp-probed host must not report metrics"
    );
}

#[tokio::test(start_paused = true)]
async fn case_reachability_host_reports_a_closed_port_as_failed() {
    // Port 1 is closed, and nothing else can bind it again during the test.
    let port = 1;

    let host = HostEntry {
        monitoring: WatchMode::TcpPort,
        ..unreachable_host(port)
    };
    let (tx, mut rx) = mpsc::channel(64);
    let manager = MetricsScheduler::launch(vec![host], tx, Duration::from_secs(30));

    let failed = tokio::time::timeout(Duration::from_secs(60), async {
        while let Some(event) = rx.recv().await {
            if let EngineEvent::LinkStateChanged(_, LinkState::Down(_)) = event {
                return true;
            }
        }
        false
    })
    .await;
    manager.halt();

    assert_eq!(
        failed,
        Ok(true),
        "a closed port was not reported as unreachable"
    );
}

#[tokio::test(start_paused = true)]
async fn case_reachability_host_behind_a_bastion_says_so_instead_of_probing_direct() {
    let host = HostEntry {
        monitoring: WatchMode::TcpPort,
        proxy_jump: Some(String::from("bastion")),
        ..unreachable_host(22)
    };
    let (tx, mut rx) = mpsc::channel(64);
    let manager = MetricsScheduler::launch(vec![host], tx, Duration::from_secs(30));

    let explained = tokio::time::timeout(Duration::from_secs(60), async {
        while let Some(event) = rx.recv().await {
            if let EngineEvent::LinkStateChanged(_, LinkState::Down(message)) = event {
                // Probing the target address directly would report on whatever
                // else replies there, which is worse than saying nothing.
                return message.contains("ProxyJump");
            }
        }
        false
    })
    .await;
    manager.halt();

    assert_eq!(explained, Ok(true), "a bastion host was probed direct");
}
