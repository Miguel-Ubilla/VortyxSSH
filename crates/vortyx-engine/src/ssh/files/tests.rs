use super::*;
use russh_sftp::protocol::FileAttributes;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use tokio::io::AsyncRead;

#[test]
fn verifies_drive_roots_follow_the_mask() {
    assert_eq!(local::drive_letters(0b1100), ["C:\\", "D:\\"]);
    assert_eq!(local::drive_letters(1 | 1 << 25), ["A:\\", "Z:\\"]);
    assert!(local::drive_letters(0).is_empty());
}

fn no_cancel(cancels: &AbortFlags) -> AbortToken<'_> {
    AbortToken { cancels, sent: 0 }
}

fn attrs(permissions: u32, size: u64) -> FileAttributes {
    FileAttributes {
        permissions: Some(permissions),
        size: Some(size),
        ..FileAttributes::empty()
    }
}

#[tokio::test]
async fn verifies_local_listing_carries_modification_time() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("a.txt"), b"hello").expect("write scratch file");

    let entries = list_local(&dir.path().to_string_lossy())
        .await
        .expect("list scratch dir");
    let file = entries
        .iter()
        .find(|e| e.name == "a.txt")
        .expect("file listed");
    assert_eq!(file.size, 5);
    assert!(!file.is_dir);
    assert!(file.modified.is_some_and(|t| t > 0));
    let parent = entries.first().expect("parent entry");
    assert_eq!(parent.name, "..");
    assert!(parent.modified.is_none());
}

#[tokio::test]
async fn case_local_plan_maps_files_and_folders_and_reports_the_rest() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    std::fs::create_dir_all(dir.join("sub").join("deep")).expect("create scratch tree");
    std::fs::write(dir.join("a.txt"), b"abc").expect("write scratch file");
    std::fs::write(dir.join("sub").join("deep").join("b.bin"), b"hello")
        .expect("write scratch file");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir, dir.join("sub").join("loop")).expect("symlink");
        std::os::unix::net::UnixListener::bind(dir.join("sock")).expect("socket");
    }

    let cancels = AbortFlags::default();
    let mut skipped = LeftOut::default();
    let root = dir.to_str().expect("utf-8 temp dir");
    let plan = scan_local_tree(
        root,
        Some(0o750),
        "/srv/up",
        &no_cancel(&cancels),
        &mut skipped,
    )
    .await
    .expect("plan tree");
    assert_eq!(plan.dirs[0].dst, "/srv/up");
    assert_eq!(plan.dirs[0].mode, Some(0o750));
    let mut dirs: Vec<_> = plan.dirs.iter().map(|d| d.dst.as_str()).collect();
    dirs.sort();
    assert_eq!(dirs, ["/srv/up", "/srv/up/sub", "/srv/up/sub/deep"]);
    // Parents precede their children, so creating them in order cannot fail.
    let sub = plan.dirs.iter().position(|d| d.dst == "/srv/up/sub");
    let deep = plan.dirs.iter().position(|d| d.dst == "/srv/up/sub/deep");
    assert!(sub < deep);
    let mut files: Vec<_> = plan
        .files
        .iter()
        .map(|f| (f.dst.as_str(), f.size, f.mode.is_some()))
        .collect();
    files.sort();
    let moded = cfg!(unix);
    assert_eq!(
        files,
        [
            ("/srv/up/a.txt", 3, moded),
            ("/srv/up/sub/deep/b.bin", 5, moded)
        ]
    );
    assert_eq!(plan.byte_total(), 8);
    // The link going back up and the socket are omitted, and that is reported.
    assert_eq!(skipped.count, if cfg!(unix) { 2 } else { 0 });
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn case_local_name_that_is_not_utf8_is_reported_not_fatal() {
    use std::os::unix::ffi::OsStrExt;
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::write(tmp.path().join("ok.txt"), b"ok").expect("write");
    let bad = std::ffi::OsStr::from_bytes(b"bad\xff.txt");
    std::fs::write(tmp.path().join(bad), b"bad").expect("write");

    let cancels = AbortFlags::default();
    let mut skipped = LeftOut::default();
    let root = tmp.path().to_str().expect("utf-8 temp dir");
    let plan = scan_local_tree(root, None, "/up", &no_cancel(&cancels), &mut skipped)
        .await
        .expect("plan tree");
    assert_eq!(plan.files.len(), 1);
    assert_eq!(plan.files[0].dst, "/up/ok.txt");
    let err = skipped.finish().expect_err("the bad name is reported");
    assert!(
        err.to_string().ends_with("': name is not valid UTF-8"),
        "{err}"
    );
}

/// A remote file system: folder -> listing. A folder absent from it is unreadable.
fn stub_sftp_server(
    tree: Vec<(&'static str, Vec<(&'static str, FileAttributes)>)>,
) -> impl FnMut(String) -> std::future::Ready<anyhow::Result<Vec<(String, FileAttributes)>>> {
    move |dir| {
        let listing = tree
            .iter()
            .find(|(path, _)| *path == dir)
            .map(|(_, entries)| {
                entries
                    .iter()
                    .map(|(name, attrs)| (name.to_string(), attrs.clone()))
                    .collect()
            });
        std::future::ready(listing.ok_or_else(|| anyhow::anyhow!("Permission denied")))
    }
}

#[tokio::test]
async fn case_remote_plan_maps_a_tree_and_reports_what_it_leaves_out() {
    let server = stub_sftp_server(vec![
        (
            "/srv/app",
            vec![
                ("run.sh", attrs(0o100_755, 3)),
                ("conf", attrs(0o40_700, 0)),
                ("current", attrs(0o120_777, 0)),
                ("fifo", attrs(0o10_644, 0)),
                ("a/b", attrs(0o100_644, 1)),
            ],
        ),
        (
            "/srv/app/conf",
            vec![
                ("app.toml", attrs(0o100_600, 5)),
                ("locked", attrs(0o40_000, 0)),
            ],
        ),
    ]);
    let dst = Path::new("dl").join("app");
    let cancels = AbortFlags::default();
    let mut skipped = LeftOut::default();
    let plan = scan_remote_tree(
        server,
        "/srv/app",
        Some(0o755),
        &dst,
        &no_cancel(&cancels),
        &mut skipped,
    )
    .await
    .expect("plan tree");

    let local = |rel: &[&str]| {
        rel.iter()
            .fold(dst.clone(), |p, part| p.join(part))
            .to_string_lossy()
            .into_owned()
    };
    let dirs: Vec<_> = plan.dirs.iter().map(|d| (d.dst.clone(), d.mode)).collect();
    assert_eq!(
        dirs,
        [(local(&[]), Some(0o755)), (local(&["conf"]), Some(0o700))]
    );
    assert_eq!(
        plan.files,
        [
            Scheduled {
                src: "/srv/app/run.sh".into(),
                dst: local(&["run.sh"]),
                size: 3,
                mode: Some(0o755),
            },
            Scheduled {
                src: "/srv/app/conf/app.toml".into(),
                dst: local(&["conf", "app.toml"]),
                size: 5,
                mode: Some(0o600),
            },
        ]
    );
    // The symlink, the FIFO, the name containing a separator and the unreadable folder:
    // omitted, counted, with the first of them named.
    assert_eq!(skipped.count, 4);
    let err = skipped.finish().expect_err("skips are reported");
    assert_eq!(
        err.to_string(),
        "4 items skipped or failed, first '/srv/app/current': symbolic link, not followed"
    );
}

#[test]
fn verifies_sizes_a_server_makes_up_do_not_overflow_the_total() {
    let file = |size| Scheduled {
        src: String::new(),
        dst: String::new(),
        size,
        mode: None,
    };
    let plan = TreeSchedule {
        dirs: Vec::new(),
        files: vec![file(u64::MAX), file(2)],
    };
    assert_eq!(plan.byte_total(), u64::MAX);
}

#[tokio::test]
async fn case_remote_plan_stops_at_the_depth_cap() {
    // A server that invents an extra folder at each level.
    let server =
        |_dir: String| std::future::ready(anyhow::Ok(vec![("d".to_string(), attrs(0o40_755, 0))]));
    let cancels = AbortFlags::default();
    let mut skipped = LeftOut::default();
    let plan = scan_remote_tree(
        server,
        "/x",
        None,
        Path::new("dl"),
        &no_cancel(&cancels),
        &mut skipped,
    )
    .await
    .expect("plan tree");
    assert_eq!(plan.dirs.len(), DEPTH_LIMIT + 1);
    let err = skipped.finish().expect_err("the cut is reported");
    assert!(
        err.to_string()
            .starts_with("1 item skipped or failed, first '/x/d/d/")
    );
    assert!(err.to_string().ends_with("/d': nested too deep"), "{err}");
}

#[tokio::test]
async fn verifies_planning_stops_at_the_next_folder_once_cancelled() {
    let cancels = AbortFlags::default();
    let server = |_dir: String| {
        cancels.raise();
        std::future::ready(anyhow::Ok(vec![("d".to_string(), attrs(0o40_755, 0))]))
    };
    let mut skipped = LeftOut::default();
    let err = scan_remote_tree(
        server,
        "/x",
        None,
        Path::new("dl"),
        &no_cancel(&cancels),
        &mut skipped,
    )
    .await
    .expect_err("cancelled");
    assert!(err.is::<Aborted>());
    assert_eq!(cancels.count(), 1, "one folder read, no more");
}

#[tokio::test]
async fn case_cancel_stops_a_listing_that_never_ends() {
    let cancels = AbortFlags::default();
    // A server that keeps the first listing running.
    let server =
        |_dir: String| std::future::pending::<anyhow::Result<Vec<(String, FileAttributes)>>>();
    let cancel = no_cancel(&cancels);
    let mut skipped = LeftOut::default();
    let plan = scan_remote_tree(server, "/x", None, Path::new("dl"), &cancel, &mut skipped);
    let press_cancel = async {
        cancels.raise();
        std::future::pending::<()>().await
    };
    let stopped = time::timeout(Duration::from_secs(5), async {
        tokio::select! {
            biased;
            result = plan => result,
            () = press_cancel => unreachable!("never ends"),
        }
    })
    .await
    .expect("planning stopped");
    assert!(stopped.expect_err("cancelled").is::<Aborted>());
}

#[test]
fn verifies_skips_are_counted_and_the_first_reason_kept_whole() {
    assert!(LeftOut::default().finish().is_ok());

    let mut skipped = LeftOut::default();
    let cause = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    let err = anyhow::Error::from(cause).context("open remote file for download");
    skipped.record("/srv/a", format_args!("{err:#}"));
    let one = format!(
        "1 item skipped or failed, first '/srv/a': open remote file for download: {}",
        std::io::Error::from(std::io::ErrorKind::PermissionDenied)
    );
    let mut again = LeftOut::default();
    again.record("/srv/a", format_args!("{err:#}"));
    assert_eq!(again.finish().expect_err("one").to_string(), one);

    skipped.record("/srv/b", "symbolic link, not followed");
    assert_eq!(
        skipped.finish().expect_err("two").to_string(),
        one.replacen("1 item", "2 items", 1)
    );
}

#[test]
fn case_cancel_stops_what_was_sent_before_it_and_a_closed_manager_stops_all() {
    let (cmd_tx, mut cmd_rx) = mpsc::channel(8);
    let manager = FilesWorker {
        cmd_tx,
        cancels: Arc::default(),
    };
    let cancels = Arc::clone(&manager.cancels);
    let cancelled = |sent| {
        AbortToken {
            cancels: &cancels,
            sent,
        }
        .poll()
        .is_err_and(|e| e.is::<Aborted>())
    };

    manager.enqueue(FilesOrder::ListDir("/before".into()));
    manager.abort();
    manager.enqueue(FilesOrder::ListDir("/after".into()));
    let (before, _) = cmd_rx.try_recv().expect("queued");
    let (after, _) = cmd_rx.try_recv().expect("queued");
    assert!(cancelled(before));
    assert!(!cancelled(after));

    manager.detach();
    assert!(cancelled(after));
    assert!(matches!(cmd_rx.try_recv(), Ok((_, FilesOrder::Disconnect))));
}

/// Yields `data` in a single read and cancels the transfer while doing so.
struct AbortOnReadReader<'a> {
    data: &'a [u8],
    cancels: &'a AbortFlags,
}

impl AsyncRead for AbortOnReadReader<'_> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let n = self.data.len().min(buf.remaining());
        buf.put_slice(&self.data[..n]);
        self.data = &self.data[n..];
        self.cancels.raise();
        std::task::Poll::Ready(Ok(()))
    }
}

#[tokio::test]
async fn case_cancelled_download_removes_the_part_it_wrote() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let local = tmp.path().join("part.bin");
    let cancels = AbortFlags::default();
    let (tx, _rx) = mpsc::channel(8);
    let mut progress = ByteMeter::begin(1, 100, &tx).await;
    let source = AbortOnReadReader {
        data: b"the first chunk of many",
        cancels: &cancels,
    };

    let local_str = local.to_str().expect("utf-8 temp dir");
    let err = save_to_disk(source, local_str, None, &mut progress, &no_cancel(&cancels))
        .await
        .expect_err("cancelled");
    assert!(err.is::<Aborted>());
    assert_eq!(progress.done, 23, "the chunk was written before the cancel");
    assert!(!local.exists(), "the partial file is gone");
}

#[tokio::test]
async fn case_cancel_before_the_first_byte_leaves_the_local_file_alone() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let local = tmp.path().join("keep.txt");
    std::fs::write(&local, "the user's own").expect("write");
    let cancels = AbortFlags::default();
    let cancel = no_cancel(&cancels);
    cancels.raise();
    let (tx, _rx) = mpsc::channel(8);
    let mut progress = ByteMeter::begin(1, 100, &tx).await;

    let local_str = local.to_str().expect("utf-8 temp dir");
    let err = save_to_disk(&b"new"[..], local_str, None, &mut progress, &cancel)
        .await
        .expect_err("cancelled");
    assert!(err.is::<Aborted>());
    assert_eq!(
        std::fs::read(&local).expect("still there"),
        b"the user's own"
    );
}

/// Yields `data` one time, then stalls as a server that stopped answering would, or
/// fails as a dropped connection would.
struct HaltingReader<'a> {
    data: &'a [u8],
    fail: bool,
}

impl AsyncRead for HaltingReader<'_> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        if self.data.is_empty() {
            return if self.fail {
                std::task::Poll::Ready(Err(std::io::ErrorKind::ConnectionReset.into()))
            } else {
                std::task::Poll::Pending
            };
        }
        let n = self.data.len().min(buf.remaining());
        buf.put_slice(&self.data[..n]);
        self.data = &self.data[n..];
        std::task::Poll::Ready(Ok(()))
    }
}

#[tokio::test]
async fn case_cancel_stops_a_download_the_server_stalled() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let local = tmp.path().join("stalled.bin");
    let cancels = AbortFlags::default();
    let cancel = no_cancel(&cancels);
    let (tx, _rx) = mpsc::channel(8);
    let mut progress = ByteMeter::begin(1, 100, &tx).await;
    let source = HaltingReader {
        data: b"a first chunk",
        fail: false,
    };

    let local_str = local.to_str().expect("utf-8 temp dir");
    let copy = save_to_disk(source, local_str, None, &mut progress, &cancel);
    let press_cancel = async {
        time::sleep(Duration::from_millis(50)).await;
        cancels.raise();
        std::future::pending::<()>().await
    };
    let err = time::timeout(Duration::from_secs(5), async {
        tokio::select! {
            biased;
            result = copy => result,
            () = press_cancel => unreachable!("never ends"),
        }
    })
    .await
    .expect("the cancel did not wait for the server")
    .expect_err("cancelled");
    assert!(err.is::<Aborted>());
    assert!(!local.exists(), "the partial file is gone");
}

#[tokio::test]
async fn case_download_that_breaks_off_leaves_no_partial_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let local = tmp.path().join("cut.bin");
    let cancels = AbortFlags::default();
    let (tx, _rx) = mpsc::channel(8);
    let mut progress = ByteMeter::begin(1, 100, &tx).await;
    let source = HaltingReader {
        data: b"a first chunk",
        fail: true,
    };

    let local_str = local.to_str().expect("utf-8 temp dir");
    let err = save_to_disk(source, local_str, None, &mut progress, &no_cancel(&cancels))
        .await
        .expect_err("broke off");
    assert!(!err.is::<Aborted>());
    assert!(!local.exists(), "no cut-off file passes for the whole one");
}

#[cfg(unix)]
fn permissions_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).expect("stat").permissions().mode() & 0o777
}

#[cfg(unix)]
#[tokio::test]
async fn case_download_keeps_the_source_mode() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cancels = AbortFlags::default();
    let (tx, _rx) = mpsc::channel(8);
    let mut progress = ByteMeter::begin(1, 10, &tx).await;

    let script = tmp.path().join("run.sh");
    let script_str = script.to_str().expect("utf-8 temp dir");
    save_to_disk(
        &b"#!/bin/sh\n"[..],
        script_str,
        Some(0o755),
        &mut progress,
        &no_cancel(&cancels),
    )
    .await
    .expect("written");
    assert_eq!(std::fs::read(&script).expect("read"), b"#!/bin/sh\n");
    // The umask can remove group and other bits, but never the owner's.
    assert_eq!(permissions_of(&script) & 0o700, 0o700);

    // A read-only folder still receives the owner's access, so it can be filled.
    let dir = tmp.path().join("ro");
    make_local_dir(dir.to_str().expect("utf-8"), Some(0o500))
        .await
        .expect("created");
    assert_eq!(permissions_of(&dir) & 0o700, 0o700);
    // A folder that already exists is merged into.
    make_local_dir(dir.to_str().expect("utf-8"), Some(0o755))
        .await
        .expect("merged");
}

/// An SFTP session over this machine's own files, through OpenSSH's sftp-server started
/// with `args`, provided one is installed.
#[cfg(unix)]
async fn loopback_sftp(args: &[&str]) -> Option<russh_sftp::client::SftpSession> {
    let server = [
        "/usr/lib/openssh/sftp-server",
        "/usr/libexec/openssh/sftp-server",
        "/usr/libexec/sftp-server",
    ]
    .into_iter()
    .find(|path| Path::new(path).exists())?;
    let mut child = tokio::process::Command::new(server)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .ok()?;
    // The server quits when the session lets go of its end of the pipes.
    let pipes = tokio::io::join(child.stdout.take()?, child.stdin.take()?);
    russh_sftp::client::SftpSession::new(pipes).await.ok()
}

#[cfg(unix)]
#[tokio::test]
async fn case_folder_round_trips_through_sftp_with_its_modes_and_skips_reported() {
    use std::os::unix::fs::PermissionsExt;
    let Some(sftp) = loopback_sftp(&[]).await else {
        eprintln!("no sftp-server on this machine; skipped");
        return;
    };
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = |rel: &str| tmp.path().join(rel);
    let str_of = |p: &Path| p.to_str().expect("utf-8 temp dir").to_string();
    let set_mode = |p: PathBuf, mode| {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).expect("chmod")
    };
    std::fs::create_dir_all(path("src/private")).expect("mkdir");
    std::fs::write(path("src/run.sh"), "#!/bin/sh\n").expect("write");
    set_mode(path("src/run.sh"), 0o755);
    std::fs::write(path("src/private/data.bin"), vec![7u8; 200_000]).expect("write");
    set_mode(path("src/private"), 0o700);
    std::os::unix::fs::symlink(path("src/run.sh"), path("src/link")).expect("symlink");

    let cancels = AbortFlags::default();
    let (tx, mut rx) = mpsc::channel(64);
    let err = push_tree(
        &str_of(&path("src")),
        &sftp,
        &str_of(&path("up")),
        1,
        &tx,
        &no_cancel(&cancels),
    )
    .await
    .expect_err("the link is reported");
    let link = str_of(&path("src/link"));
    assert_eq!(
        err.to_string(),
        format!("1 item skipped or failed, first '{link}': symbolic link, not followed")
    );
    assert_eq!(
        std::fs::read(path("up/private/data.bin"))
            .expect("read")
            .len(),
        200_000
    );
    assert!(!path("up/link").exists());
    assert_eq!(
        permissions_of(&path("up/run.sh")) & 0o700,
        0o700,
        "still executable"
    );
    assert_eq!(permissions_of(&path("up/private")), 0o700, "still private");
    // The first tick (nothing done so far) signals that planning is over.
    assert!(matches!(
        rx.try_recv(),
        Ok(EngineEvent::TransferAdvanced(1, 0, 200_010))
    ));

    // Downloading again, into a folder that already contains one of the files.
    std::fs::create_dir_all(path("down")).expect("mkdir");
    std::fs::write(path("down/run.sh"), "old").expect("write");
    pull_tree(
        &sftp,
        &str_of(&path("up")),
        &str_of(&path("down")),
        2,
        &tx,
        &no_cancel(&cancels),
    )
    .await
    .expect("downloaded");
    assert_eq!(
        std::fs::read(path("down/run.sh")).expect("read"),
        b"#!/bin/sh\n"
    );
    assert_eq!(
        std::fs::read(path("down/private/data.bin"))
            .expect("read")
            .len(),
        200_000
    );
    assert_eq!(permissions_of(&path("down/private")), 0o700);

    // A folder that cannot be read is reported along with the server's reason; the
    // remainder still arrives. Root can read it regardless, so only a plain user can test this.
    set_mode(path("up/private"), 0o000);
    let readable = std::fs::read_dir(path("up/private")).is_ok();
    let result = pull_tree(
        &sftp,
        &str_of(&path("up")),
        &str_of(&path("again")),
        3,
        &tx,
        &no_cancel(&cancels),
    )
    .await;
    set_mode(path("up/private"), 0o700);
    if !readable {
        let err = result.expect_err("the folder is reported");
        let private = str_of(&path("up/private"));
        assert!(
            err.to_string().starts_with(&format!(
                "1 item skipped or failed, first '{private}': read remote dir: Permission denied"
            )),
            "{err}"
        );
        assert!(path("again/run.sh").exists());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn case_cancelled_upload_removes_the_partial_remote_file() {
    let Some(sftp) = loopback_sftp(&[]).await else {
        eprintln!("no sftp-server on this machine; skipped");
        return;
    };
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("big.bin");
    std::fs::write(&src, vec![1u8; 1_000_000]).expect("write");
    let dst = tmp.path().join("copy.bin");

    // A single slot: the upload cannot get more than one chunk ahead of this watcher,
    // which cancels as soon as the first chunk has gone out.
    let (tx, mut rx) = mpsc::channel(1);
    let cancels = AbortFlags::default();
    let cancel = no_cancel(&cancels);
    let upload = push_tree(
        src.to_str().expect("utf-8"),
        &sftp,
        dst.to_str().expect("utf-8"),
        1,
        &tx,
        &cancel,
    );
    let watch = async {
        while let Some(EngineEvent::TransferAdvanced(_, done, _)) = rx.recv().await {
            if done > 0 {
                cancels.raise();
            }
        }
    };
    let result = tokio::select! {
        result = upload => result,
        () = watch => unreachable!("the channel outlives the upload"),
    };
    assert!(result.expect_err("cancelled").is::<Aborted>());
    assert!(!dst.exists(), "the partial file is gone");
}

#[cfg(unix)]
#[tokio::test]
async fn case_folder_uploads_to_a_server_that_will_not_set_modes() {
    let Some(sftp) = loopback_sftp(&["-P", "setstat"]).await else {
        eprintln!("no sftp-server on this machine; skipped");
        return;
    };
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = |rel: &str| tmp.path().join(rel);
    let str_of = |rel: &str| path(rel).to_str().expect("utf-8 temp dir").to_string();
    std::fs::create_dir_all(path("src/a/b")).expect("mkdir");
    std::fs::write(path("src/a/b/f.txt"), "hello").expect("write");

    let cancels = AbortFlags::default();
    let cancel = no_cancel(&cancels);
    let (tx, _rx) = mpsc::channel(64);
    push_tree(&str_of("src"), &sftp, &str_of("up"), 1, &tx, &cancel)
        .await
        .expect("uploaded");
    assert_eq!(std::fs::read(path("up/a/b/f.txt")).expect("read"), b"hello");
}

#[cfg(unix)]
#[tokio::test]
async fn case_read_only_file_is_replaced_by_the_next_transfer() {
    use std::os::unix::fs::PermissionsExt;
    let Some(sftp) = loopback_sftp(&[]).await else {
        eprintln!("no sftp-server on this machine; skipped");
        return;
    };
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = |rel: &str| tmp.path().join(rel);
    let str_of = |rel: &str| path(rel).to_str().expect("utf-8 temp dir").to_string();
    std::fs::create_dir(path("src")).expect("mkdir");
    for (file, mode) in [("src/obj", 0o444), ("key", 0o400)] {
        std::fs::write(path(file), file).expect("write");
        std::fs::set_permissions(path(file), std::fs::Permissions::from_mode(mode)).expect("chmod");
    }

    let cancels = AbortFlags::default();
    let cancel = no_cancel(&cancels);
    let (tx, _rx) = mpsc::channel(64);
    for round in 0..2 {
        pull_tree(&sftp, &str_of("src"), &str_of("tree"), round, &tx, &cancel)
            .await
            .expect("folder downloaded");
        pull_tree(&sftp, &str_of("key"), &str_of("dl"), round, &tx, &cancel)
            .await
            .expect("file downloaded");
        push_tree(&str_of("key"), &sftp, &str_of("up"), round, &tx, &cancel)
            .await
            .expect("file uploaded");
    }
    // The way sftp's get leaves it: the owner may write, and nobody else gains anything.
    assert_eq!(permissions_of(&path("dl")), 0o600);
    assert_eq!(std::fs::read(path("tree/obj")).expect("read"), b"src/obj");
}

#[test]
fn case_server_name_must_be_one_plain_component() {
    for name in ["report.txt", "..hidden", "with space", "caf\u{e9}.txt"] {
        assert!(is_plain_name(name), "{name:?} should be safe");
    }
    for name in ["", ".", "..", "a/b", "/abs", "dir/", "a\0b"] {
        assert!(!is_plain_name(name), "{name:?} should not be safe");
    }
    assert_eq!(remote_child("/", "x"), "/x");
    assert_eq!(remote_child("/srv", "x"), "/srv/x");
}

#[test]
fn verifies_windows_names_refuse_drives_devices_and_trimmed_endings() {
    for name in [
        "C:x",
        "D:",
        "a:b",
        "..\\x",
        "a\\b",
        "CON",
        "aux.c",
        "NUL.tar.gz",
        "Com1",
        "lpt9.txt",
        "COM\u{b9}",
        "CON .txt",
        "a.",
        "a ",
        "a<b",
        "a?b",
        "a\"b",
        "tab\tname",
    ] {
        assert!(
            !is_reserved_windows_name(name),
            "{name:?} should be refused on Windows"
        );
    }
    for name in [
        "report.txt",
        "CONFIG",
        "COM10",
        "lpt",
        "aux_c",
        ".hidden",
        "a.b",
        "a b",
    ] {
        assert!(
            is_reserved_windows_name(name),
            "{name:?} should be allowed on Windows"
        );
    }
}

#[cfg(windows)]
#[test]
fn verifies_on_windows_a_server_name_never_leaves_the_destination() {
    let dst = Path::new(r"C:\Users\me\dl");
    for name in [
        "C:x", "D:", "a:b", r"..\x", r"\x", r"\\?\x", "CON", "aux.c", "a.",
    ] {
        assert!(
            local_child(dst, name).is_none(),
            "{name:?} should be refused"
        );
    }
    assert_eq!(local_child(dst, "x.txt"), Some(dst.join("x.txt")));
    // The item on its own: the frontends append its listed name to the destination.
    let download =
        |name: &str| vet_download_name(&format!("/srv/{name}"), &format!(r"C:\dl\{name}"));
    for name in ["D:evil", "nul.txt", r"a\b", r"..\x"] {
        assert!(download(name).is_err(), "{name:?} should be refused");
    }
    assert!(download("notes.txt").is_ok());
    // Built as the terminal app does, using the last component of the path.
    assert!(vet_download_name(r"/srv/a\b", r"C:\dl\b").is_err());
}

#[cfg(unix)]
#[test]
fn verifies_on_unix_backslashes_colons_and_device_names_are_plain() {
    let dst = Path::new("/home/me/dl");
    for name in ["a\\b", "..\\x", "C:x", "a:b", "CON", "a."] {
        assert_eq!(local_child(dst, name), Some(dst.join(name)), "{name:?}");
    }
    for name in ["..", "a/b", ""] {
        assert!(
            local_child(dst, name).is_none(),
            "{name:?} should be refused"
        );
    }
    assert!(vet_download_name("/srv/a\\b", "/home/me/dl/a\\b").is_ok());
    assert!(vet_download_name("/srv/C:x", "/home/me/dl/C:x").is_ok());
    assert!(vet_download_name("/", "/home/me/dl/x").is_err());
    assert!(vet_download_name("/srv/x", "/").is_err());
}

#[test]
fn verifies_check_paths_rejects_parent_dirs_and_nulls() {
    assert!(vet_paths("/tmp/a", "/srv/a").is_ok());
    assert!(vet_paths("/tmp/../etc/a", "/srv/a").is_err());
    assert!(vet_paths("/tmp/a", "/srv/a\0").is_err());
}

#[test]
fn verifies_unix_secs_handles_times_before_the_epoch() {
    let before = std::time::UNIX_EPOCH - Duration::from_secs(10);
    assert_eq!(local::epoch_seconds(Ok(before)), Some(-10));
    assert_eq!(local::epoch_seconds(Ok(std::time::UNIX_EPOCH)), Some(0));
    assert_eq!(local::epoch_seconds(Err(std::io::Error::other("no"))), None);
}

#[cfg(windows)]
#[test]
fn case_system_drive_is_a_root() {
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    assert!(local_mounts().contains(&format!("{}\\", system.to_uppercase())));
}
