//! Pool that polls metrics in the background.
//!
//! Every host is served by a dedicated, long-lived tokio task, which looks after
//! its SSH connection and gathers metrics on a configurable interval.
//!
//! Design:
//! - [`MetricsScheduler`] — built by the main app; it holds the abort handles.
//! - A `HostPoller` task per host — it loops forever, until it gets aborted.
//! - Connection failures are met with exponential backoff.
//! - A single SSH connection per host, shared by every poll.
//! - Everything is delivered to the main event loop through `mpsc::Sender<CoreEvent>`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time;

use crate::notices::{EngineEvent, HostSample, TopProcess};
use crate::ssh::entry::{HostEntry, LinkState, WatchMode};
use crate::ssh::keyring;
use crate::ssh::remote::{RemoteSession, describe_io_error, needs_passphrase, pending_login};
use crate::ssh::sampling::{
    read_cpu_cp_time, read_cpu_macos, read_cpu_proc_stat, read_cpu_top, read_disk_df,
    read_load_from_uptime, read_loadavg, read_ram_free, read_ram_sysctl, read_ram_vmstat,
    read_top_processes, read_uptime,
};
use crate::ssh::secrets;

// ---------------------------------------------------------------------------
// Retry timing table
// ---------------------------------------------------------------------------

const RETRY_SECS: [u64; 4] = [30, 60, 120, 300];

// ---------------------------------------------------------------------------
// Commands used to gather metrics
// ---------------------------------------------------------------------------

// The output of these commands is parsed by machine, hence the locale must be fixed:
// a server configured for a comma-decimal language prints "99,1 id" and "Speicher:",
// and the parsers then read garbage, or nothing. We go through `env` instead of a
// `VAR=value cmd` prefix, since that form is not valid csh/tcsh syntax.
const CMD_CPU: &str = "env LC_ALL=C top -bn1 2>/dev/null | head -5";
// `free` and `vm_stat` do not exist on FreeBSD; the page counters for it are placed
// last, so that no other host has to pay for them.
const CMD_MEM: &str = "env LC_ALL=C free -b 2>/dev/null || env LC_ALL=C vm_stat 2>/dev/null || \
     env LC_ALL=C sysctl hw.pagesize vm.stats.vm.v_page_count vm.stats.vm.v_free_count \
     vm.stats.vm.v_inactive_count vfs.bufspace kstat.zfs.misc.arcstats.size \
     kstat.zfs.misc.arcstats.c_min 2>/dev/null";
const CMD_DISK: &str = "env LC_ALL=C df -k / 2>/dev/null";
const CMD_UPTIME: &str = "env LC_ALL=C uptime 2>/dev/null";
const CMD_CPU_DARWIN: &str = "env LC_ALL=C top -l 1 -n 0 2>/dev/null | grep 'CPU usage'";
// On FreeBSD, top accepts neither `-bn1` nor `-l`, and its first screen is an average
// since boot: so the tick counters are sampled one second apart instead. This is done
// only there, because OpenBSD also has the counters, in a different form, and would
// wait for no reason.
const CMD_CPU_BSD: &str = "env LC_ALL=C sysctl -n kern.ostype 2>/dev/null | grep -qx FreeBSD && \
     env LC_ALL=C sysctl -n kern.cp_time 2>/dev/null && sleep 1 && \
     env LC_ALL=C sysctl -n kern.cp_time 2>/dev/null";
// What `ps` prints is shown to the user, so the host's LC_CTYPE is kept: with a full
// `LC_ALL=C`, GNU ps swaps each non-ASCII byte of a process name for '?'.
const CMD_LOCALE_PREFIX: &str = "env LC_ALL= LC_NUMERIC=C LC_MESSAGES=C";

struct RetryClock {
    step: usize,
}

impl RetryClock {
    fn new() -> Self {
        Self { step: 0 }
    }

    fn pause_for(&mut self) -> Duration {
        let secs = RETRY_SECS[self.step];
        self.step = (self.step + 1).min(RETRY_SECS.len() - 1);
        Duration::from_secs(secs)
    }

    fn rewind(&mut self) {
        self.step = 0;
    }
}

// ---------------------------------------------------------------------------
// PollManager — held by App, it drives every HostPoller task
// ---------------------------------------------------------------------------

/// Coordinates the background metric polling of every host.
///
/// Dropping this struct aborts all the poller tasks.
#[derive(Debug)]
pub struct MetricsScheduler {
    task_handles: Vec<JoinHandle<()>>,
    /// One channel per host, used to signal an immediate refresh.
    refresh_txs: HashMap<String, mpsc::Sender<()>>,
}

impl MetricsScheduler {
    /// Start a poller task for each host.
    pub fn launch(
        hosts: Vec<HostEntry>,
        tx: mpsc::Sender<EngineEvent>,
        poll_interval: Duration,
    ) -> Self {
        let mut task_handles = Vec::with_capacity(hosts.len());
        let mut refresh_txs = HashMap::with_capacity(hosts.len());

        for host in hosts {
            let (refresh_tx, refresh_rx) = mpsc::channel::<()>(4);
            refresh_txs.insert(host.name.clone(), refresh_tx);

            let event_tx = tx.clone();
            let interval = poll_interval;
            let handle = tokio::spawn(poll_host(host, event_tx, interval, refresh_rx));
            task_handles.push(handle);
        }

        Self {
            task_handles,
            refresh_txs,
        }
    }

    /// Force a poll right away on every host (invoked when `r` is pressed).
    pub fn nudge_all(&self) {
        for (name, tx) in &self.refresh_txs {
            if tx.try_send(()).is_err() {
                tracing::debug!(host = %name, "refresh signal dropped — channel full or closed");
            }
        }
    }

    /// Aborts every poller task; it runs when the app exits so shutdown is clean.
    /// The SSH sessions get dropped within the tasks, and that makes
    /// russh disconnect gracefully.
    pub fn halt(self) {
        for handle in &self.task_handles {
            handle.abort();
        }
    }
}

// ---------------------------------------------------------------------------
// Poller task for each host
// ---------------------------------------------------------------------------

async fn poll_host(
    host: HostEntry,
    tx: mpsc::Sender<EngineEvent>,
    poll_interval: Duration,
    refresh_rx: mpsc::Receiver<()>,
) {
    match host.monitoring {
        WatchMode::Ssh => poll_ssh(host, tx, poll_interval, refresh_rx).await,
        WatchMode::TcpPort => poll_tcp(host, tx, poll_interval, refresh_rx).await,
    }
}

/// Time a reachability probe allows the port to respond.
const REACH_TIMEOUT: Duration = Duration::from_secs(5);

/// Poller that only checks reachability: a single TCP connect each cycle, with no SSH
/// session and no authentication, so a device unable to serve metrics never gets a login.
/// It emits status alone — a host in this mode reports no metrics.
async fn poll_tcp(
    host: HostEntry,
    tx: mpsc::Sender<EngineEvent>,
    poll_interval: Duration,
    mut refresh_rx: mpsc::Receiver<()>,
) {
    // A plain TCP dial is unable to pass through a bastion, and probing the target
    // address directly would quietly report on whatever else replies there.
    if host.proxy_jump.is_some() {
        report_link(
            &tx,
            &host.name,
            LinkState::Down(String::from(
                "a port check cannot reach a host behind ProxyJump - use SSH monitoring",
            )),
        )
        .await;
        return;
    }

    let port = host.monitor_port.filter(|&p| p != 0).unwrap_or(host.port);
    let addr = format!("{}:{}", host.hostname, port);
    let mut backoff = RetryClock::new();
    let mut last: Option<LinkState> = None;

    loop {
        if last.is_none()
            && tx
                .send(EngineEvent::LinkStateChanged(
                    host.name.clone(),
                    LinkState::Dialing,
                ))
                .await
                .is_err()
        {
            return; // The app has been shut down.
        }

        let status = match time::timeout(REACH_TIMEOUT, TcpStream::connect(&addr)).await {
            Ok(Ok(_)) => LinkState::Online,
            Ok(Err(e)) => LinkState::Down(describe_io_error(&e)),
            Err(_) => LinkState::Down(format!("no answer from {addr}")),
        };
        let reachable = matches!(status, LinkState::Online);

        // Send only when something changed: announcing on every cycle makes the card
        // flicker between reachable and checking, and moves the host to another bucket
        // in the status bar.
        if last.as_ref() != Some(&status) {
            if tx
                .send(EngineEvent::LinkStateChanged(
                    host.name.clone(),
                    status.clone(),
                ))
                .await
                .is_err()
            {
                return;
            }
            last = Some(status);
        }

        if reachable {
            backoff.rewind();
            sleep_or_nudge(poll_interval, &mut refresh_rx).await;
        } else {
            // Same discipline as the SSH poller: a device that is down must not
            // be dialled again on each refresh tick.
            let delay = backoff.pause_for().max(poll_interval);
            sleep_retry(delay, &mut refresh_rx).await;
        }
    }
}

async fn poll_ssh(
    host: HostEntry,
    tx: mpsc::Sender<EngineEvent>,
    poll_interval: Duration,
    mut refresh_rx: mpsc::Receiver<()>,
) {
    let mut backoff = RetryClock::new();
    let mut session: Option<RemoteSession> = None;
    let mut discovery_done = false; // Remembers whether Quick Scan already ran

    loop {
        // Make sure a live session exists.
        if session.is_none() {
            report_link(&tx, &host.name, LinkState::Dialing).await;
            match RemoteSession::establish(&host).await {
                Ok(s) => {
                    report_link(&tx, &host.name, LinkState::Online).await;
                    session = Some(s);
                    discovery_done = false; // Clear the discovery flag for the new connection
                }
                Err(e) => {
                    // We keep the full error chain, since "SSH connection failed" by itself
                    // does not tell whether the port was closed, the name failed to
                    // resolve or the host key changed.
                    let reason = format!("{e:#}");
                    tracing::debug!(host = %host.name, error = %reason, "connection failed");
                    report_link(&tx, &host.name, LinkState::Down(reason)).await;
                    let delay = backoff.pause_for();
                    let Some(login) = pending_login(&e).map(str::to_owned) else {
                        // Wait using backoff, but let a refresh cut it short.
                        sleep_retry(delay, &mut refresh_rx).await;
                        continue;
                    };
                    // Pollers only ever request a passphrase, never a password.
                    // What changes the outcome is unlocking the key, or entering the
                    // password somewhere else (a terminal), so either one ends the wait.
                    let locked = needs_passphrase(&e).map(str::to_owned);
                    if let Some(path) = &locked {
                        keyring::request_passphrase_once(&tx, &host.name, path).await;
                    }
                    tokio::select! {
                        () = sleep_retry(delay, &mut refresh_rx) => {}
                        () = secrets::stashed(&login) => {}
                        () = async {
                            match &locked {
                                Some(path) => keyring::await_unlock(path).await,
                                None => std::future::pending().await,
                            }
                        } => {}
                    }
                    continue;
                }
            }
        }

        // Quick Scan runs a single time per connection (without blocking the UI)
        // It takes place just after connecting, ahead of the first metrics poll
        if !discovery_done && let Some(sess) = &session {
            // Discovery runs asynchronously
            // The session is cloned because Handle is Arc-based, so cloning is cheap
            let sess_clone = sess.clone();
            let host_name = host.name.clone();
            let tx_clone = tx.clone();
            tokio::spawn(async move {
                match crate::ssh::inspect::scan_services(
                    &sess_clone,
                    host_name.clone(),
                    tx_clone.clone(),
                )
                .await
                {
                    Ok(()) => {
                        tracing::debug!(host = %host_name, "quick scan completed successfully");
                    }
                    Err(e) => {
                        tracing::warn!(host = %host_name, error = %e, "quick scan failed");
                        let _ = tx_clone
                            .send(EngineEvent::ServiceScanFailed(host_name, e.to_string()))
                            .await;
                    }
                }
            });
            discovery_done = true;
        }

        // Gather metrics over the live session.
        // SAFETY: this point is reachable only once the session has been set to Some earlier on
        // (freshly connected, or kept from the previous iteration).
        // The loop is async and runs in a single task, with no concurrent mutation,
        // so the expect always holds.
        let sess = session.as_ref().expect("session is Some here");
        match sample_host(sess, &host.name).await {
            Ok(metrics) => {
                // A cycle that yields data shows the host can be polled. Resetting at
                // connect time would instead leave a host that authenticates but cannot
                // run commands (a network appliance) stuck at the first backoff step.
                backoff.rewind();
                if tx
                    .send(EngineEvent::MetricsSampled(host.name.clone(), metrics))
                    .await
                    .is_err()
                {
                    break; // The app has been shut down.
                }
            }
            Err(e) => {
                tracing::debug!(host = %host.name, error = %e, "metric collection failed");
                // The session is broken — discard it and reconnect on the next iteration.
                session.take();
                report_link(&tx, &host.name, LinkState::Down(e.to_string())).await;
                let delay = backoff.pause_for();
                sleep_retry(delay, &mut refresh_rx).await;
                continue;
            }
        }

        // Sleep until the next poll interval, or until a manual refresh signal arrives.
        sleep_or_nudge(poll_interval, &mut refresh_rx).await;
    }
}

/// Wait out `delay`, returning sooner if a refresh signal comes in.
async fn sleep_or_nudge(delay: Duration, refresh_rx: &mut mpsc::Receiver<()>) {
    let sleep = tokio::time::sleep(delay);
    tokio::pin!(sleep);
    tokio::select! {
        () = &mut sleep => {}
        signal = refresh_rx.recv() => {
            // `None` means all senders have gone away. Returning here would make the
            // caller's loop spin, so the delay is served in full instead.
            if signal.is_none() {
                sleep.await;
            }
        }
    }
}

/// Sleep for all of `delay`, ignoring refresh signals.
///
/// No reconnect attempt may dial faster than the backoff schedule allows: the GUI
/// calls `nudge_all` from its own timer, which looks the same as a keypress
/// here, so a failing host would otherwise be retried every few seconds.
async fn sleep_retry(delay: Duration, refresh_rx: &mut mpsc::Receiver<()>) {
    let sleep = tokio::time::sleep(delay);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            () = &mut sleep => return,
            signal = refresh_rx.recv() => {
                // `None` means all senders have gone, and `recv` will yield it
                // instantly from here on — stop selecting on it, otherwise the task
                // spins and never yields.
                if signal.is_none() {
                    sleep.await;
                    return;
                }
            }
        }
    }
}

async fn report_link(tx: &mpsc::Sender<EngineEvent>, name: &str, status: LinkState) {
    let _ = tx
        .send(EngineEvent::LinkStateChanged(name.to_string(), status))
        .await;
}

// ---------------------------------------------------------------------------
// Gathering metrics
// ---------------------------------------------------------------------------

/// Execute every metric command and produce a [`HostSample`] snapshot.
///
/// Linux commands are attempted first. Should the output not match the expected
/// format, it falls back to the macOS/BSD variants (graceful degradation).
///
/// Gives `Err` when all the commands fail at once — that points to a dead
/// session and should lead the caller to reconnect.
async fn sample_host(session: &RemoteSession, host_name: &str) -> anyhow::Result<HostSample> {
    // All commands run concurrently, for speed.
    let (cpu_out, mem_out, disk_out, uptime_out, loadavg_out) = tokio::join!(
        session.run_line(CMD_CPU),
        session.run_line(CMD_MEM),
        session.run_line(CMD_DISK),
        session.run_line(CMD_UPTIME),
        session.run_line("cat /proc/loadavg 2>/dev/null"),
    );

    // When all the commands failed, the session is almost surely dead — give back an
    // error so that the poller discards the session and reconnects.
    if cpu_out.is_err()
        && mem_out.is_err()
        && disk_out.is_err()
        && uptime_out.is_err()
        && loadavg_out.is_err()
    {
        let err = cpu_out
            .err()
            .unwrap_or_else(|| anyhow::anyhow!("all metric commands failed"));
        return Err(anyhow::anyhow!(
            "all metric commands failed (session may be dead): {err}"
        ));
    }

    // Each command failure is logged at debug level, which lets operators tell
    // "metric unavailable on this OS" apart from "command errored".
    let cpu_str = cpu_out
        .inspect_err(|e| tracing::debug!(host = %host_name, error = %e, "cpu command failed"))
        .unwrap_or_default();
    let mem_str = mem_out
        .inspect_err(|e| tracing::debug!(host = %host_name, error = %e, "mem command failed"))
        .unwrap_or_default();
    let disk_str = disk_out
        .inspect_err(|e| tracing::debug!(host = %host_name, error = %e, "disk command failed"))
        .unwrap_or_default();
    let uptime_str = uptime_out
        .inspect_err(|e| tracing::debug!(host = %host_name, error = %e, "uptime command failed"))
        .unwrap_or_default();
    let loadavg_str = loadavg_out
        .inspect_err(|e| tracing::debug!(host = %host_name, error = %e, "loadavg command failed"))
        .unwrap_or_default();

    let cpu_percent = read_cpu_block(&cpu_str, session).await;

    let ram_percent = read_ram_block(&mem_str, session).await;

    let disk_percent = read_disk_df(&disk_str).or_else(|| {
        if !disk_str.is_empty() {
            tracing::debug!(host = %host_name, "disk output present but parse failed");
        }
        None
    });

    let uptime = read_uptime(&uptime_str);

    let load_avg = read_loadavg(&loadavg_str).or_else(|| read_load_from_uptime(&uptime_str));

    let top_processes = sample_top(session).await;

    Ok(HostSample {
        cpu_percent,
        ram_percent,
        disk_percent,
        uptime,
        load_avg,
        os_info: None, // OS info comes from discovery rather than from metrics polling
        top_processes,
        last_updated: Instant::now(),
    })
}

/// Gathers the 3 processes that use the most CPU.
///
/// GNU `ps` (Linux) with a server-side sort is attempted first, and BSD `ps`
/// (macOS, FreeBSD) is the fallback. Yields `None` if neither variant gives usable output.
async fn sample_top(session: &RemoteSession) -> Option<Vec<TopProcess>> {
    // Linux: GNU ps sorting by CPU on the server side; the empty `=` headers hide the titles.
    let linux_out = session
        .run_line(&top_command(
            "-eo pid=,ppid=,pcpu=,pmem=,comm= --sort=-pcpu",
        ))
        .await
        .unwrap_or_default();
    if let Some(procs) = read_top_processes(&linux_out) {
        return Some(procs);
    }
    // macOS and FreeBSD: BSD ps ordered by CPU usage (-r). Each column gets its own `-o`:
    // FreeBSD takes all text after the first `=` as the header of that column.
    let bsd_out = session
        .run_line(&top_command(
            "-Ac -o pid= -o ppid= -o pcpu= -o pmem= -o comm= -r",
        ))
        .await
        .unwrap_or_default();
    read_top_processes(&bsd_out)
}

/// Produces the remote shell command that lists the top CPU processes, leaving out
/// the process chain of the monitoring connection itself. `ps_args` chooses
/// the OS-specific `ps` columns and the sort order.
///
/// The pipeline executes in a shell spawned by SSH, and that shell's processes — plus
/// the `sshd` hosting the connection — would otherwise dominate the snapshot on an
/// idle server. The `awk` filter removes them strictly by PID:
///
/// - `s` (`$$`) — the shell, along with everything it forked (`ps`, `awk`, `head`);
/// - `p` (`$PPID`) — the `sshd` of the connection, and its children;
/// - `g` — the privileged `sshd` one level above (parent of `$PPID`).
///
/// The filter uses PID only, never the process name, so a truly busy SSH
/// session of another user still shows up. The single exception is
/// FreeBSD's kernel `idle` (parent 0), to which `ps` attributes all idle time.
/// The syntax is POSIX-sh: under a non-Bourne login shell it simply yields no output,
/// and the panel falls back to "process data unavailable".
fn top_command(ps_args: &str) -> String {
    format!(
        "g=$({CMD_LOCALE_PREFIX} ps -o ppid= -p $PPID 2>/dev/null | tr -d ' '); \
         {CMD_LOCALE_PREFIX} ps {ps_args} 2>/dev/null | \
         awk -v s=$$ -v p=$PPID -v g=\"$g\" \
         '$1!=s && $1!=p && $1!=g && $2!=s && $2!=p && !($2==0 && $5==\"idle\") \
         {{$1=\"\";$2=\"\";sub(/^[ \\t]+/,\"\");print}}' | \
         head -n 3"
    )
}

async fn read_cpu_block(top_out: &str, session: &RemoteSession) -> Option<f64> {
    // Start with the Linux top format.
    if let Some(v) = read_cpu_top(top_out) {
        return Some(v);
    }
    // Then the macOS top format.
    let macos_out = session.run_line(CMD_CPU_DARWIN).await.unwrap_or_default();
    if let Some(v) = read_cpu_macos(&macos_out) {
        return Some(v);
    }
    let freebsd_out = session.run_line(CMD_CPU_BSD).await.unwrap_or_default();
    if let Some(v) = read_cpu_cp_time(&freebsd_out) {
        return Some(v);
    }
    // As a last resort, use /proc/stat.
    let stat_out = session
        .run_line("head -1 /proc/stat 2>/dev/null")
        .await
        .unwrap_or_default();
    read_cpu_proc_stat(&stat_out)
}

async fn read_ram_block(mem_out: &str, session: &RemoteSession) -> Option<f64> {
    // Start with the output of Linux free -b.
    if let Some(v) = read_ram_free(mem_out) {
        return Some(v);
    }
    // vm_stat output (macOS) — sysctl hw.memsize is needed as well.
    if mem_out.contains("Mach Virtual Memory") {
        let memsize_out = session
            .run_line("sysctl hw.memsize 2>/dev/null")
            .await
            .unwrap_or_default();
        return read_ram_vmstat(mem_out, &memsize_out);
    }
    read_ram_sysctl(mem_out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_backoff_escalates_and_only_a_reset_returns_it_to_the_first_step() {
        let mut backoff = RetryClock::new();
        let steps: Vec<u64> = (0..5).map(|_| backoff.pause_for().as_secs()).collect();
        assert_eq!(steps, vec![30, 60, 120, 300, 300]);

        backoff.rewind();
        assert_eq!(backoff.pause_for().as_secs(), 30);
    }

    #[tokio::test(start_paused = true)]
    async fn verifies_wait_backoff_ignores_refresh_signals() {
        let (tx, mut rx) = mpsc::channel::<()>(4);
        for _ in 0..4 {
            tx.try_send(()).expect("channel has room");
        }

        let start = tokio::time::Instant::now();
        sleep_retry(Duration::from_secs(300), &mut rx).await;

        assert_eq!(start.elapsed(), Duration::from_secs(300));
    }

    #[tokio::test(start_paused = true)]
    async fn verifies_wait_backoff_serves_out_its_delay_once_every_sender_is_gone() {
        let (tx, mut rx) = mpsc::channel::<()>(4);
        drop(tx);

        let start = tokio::time::Instant::now();
        sleep_retry(Duration::from_secs(300), &mut rx).await;

        assert_eq!(start.elapsed(), Duration::from_secs(300));
    }

    #[tokio::test(start_paused = true)]
    async fn verifies_wait_or_refresh_serves_out_its_delay_once_every_sender_is_gone() {
        let (tx, mut rx) = mpsc::channel::<()>(4);
        drop(tx);

        let start = tokio::time::Instant::now();
        sleep_or_nudge(Duration::from_secs(300), &mut rx).await;

        assert_eq!(start.elapsed(), Duration::from_secs(300));
    }

    #[tokio::test(start_paused = true)]
    async fn verifies_wait_or_refresh_still_returns_early() {
        let (tx, mut rx) = mpsc::channel::<()>(4);
        tx.try_send(()).expect("channel has room");

        let start = tokio::time::Instant::now();
        sleep_or_nudge(Duration::from_secs(300), &mut rx).await;

        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn verifies_metric_commands_pin_the_locale() {
        for cmd in [
            CMD_CPU,
            CMD_MEM,
            CMD_DISK,
            CMD_UPTIME,
            CMD_CPU_DARWIN,
            CMD_CPU_BSD,
        ] {
            assert!(cmd.starts_with("env LC_ALL=C "), "unpinned command: {cmd}");
        }
        // The prefix is also required by each `||` fallback and by both samples.
        assert_eq!(CMD_MEM.matches("env LC_ALL=C ").count(), 3);
        assert_eq!(CMD_CPU_BSD.matches("env LC_ALL=C ").count(), 3);
    }

    #[test]
    fn verifies_top_processes_command_pins_numbers_but_keeps_the_host_ctype() {
        let cmd = top_command("-eo pcpu=");

        // The two `ps` invocations are both pinned, so a comma-decimal host still parses.
        assert_eq!(cmd.matches(CMD_LOCALE_PREFIX).count(), 2);
        // LC_ALL gets cleared instead of set: it takes precedence over LC_NUMERIC, so
        // keeping the host's own LC_ALL would undo the pin. LC_CTYPE still passes
        // through to the host, so process names arrive at the user unchanged.
        assert!(cmd.contains("LC_ALL="));
        assert!(!cmd.contains("LC_ALL=C"));
        assert!(!cmd.contains("LC_CTYPE"));
    }

    #[test]
    fn verifies_top_processes_command_excludes_monitor_pid_chain() {
        let cmd = top_command("-eo pid=,ppid=,pcpu=,pmem=,comm= --sort=-pcpu");

        // A substitution that runs ahead of the pipeline resolves
        // the grandparent PID.
        assert!(cmd.starts_with("g=$("));
        assert!(cmd.contains("ps -o ppid= -p $PPID 2>/dev/null | tr -d ' ')"));
        // The awk filter ties together the shell, its parent sshd and the grandparent.
        assert!(cmd.contains("-v s=$$"));
        assert!(cmd.contains("-v p=$PPID"));
        assert!(cmd.contains("-v g=\"$g\""));
        // All three PIDs are dropped (as are the children of the shell and sshd).
        assert!(cmd.contains("$1!=s && $1!=p && $1!=g && $2!=s && $2!=p"));
        // The filter uses PID alone — never the process name.
        assert!(!cmd.contains("sshd"));
        // The output is limited on the server side.
        assert!(cmd.trim_end().ends_with("head -n 3"));
    }

    #[test]
    fn verifies_top_processes_command_splices_ps_args_verbatim() {
        let linux = top_command("-eo pid=,ppid=,pcpu=,pmem=,comm= --sort=-pcpu");
        assert!(linux.contains("ps -eo pid=,ppid=,pcpu=,pmem=,comm= --sort=-pcpu 2>/dev/null"));

        let bsd = top_command("-Ac -o pid= -o ppid= -o pcpu= -o pmem= -o comm= -r");
        assert!(bsd.contains("ps -Ac -o pid= -o ppid= -o pcpu= -o pmem= -o comm= -r 2>/dev/null"));
    }

    #[test]
    fn verifies_top_processes_command_drops_only_the_kernel_idle_process() {
        let cmd = top_command("-Ac -o pid= -o ppid= -o pcpu= -o pmem= -o comm= -r");
        assert!(cmd.contains("!($2==0 && $5==\"idle\")"));
    }
}
