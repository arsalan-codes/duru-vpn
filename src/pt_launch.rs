//! Hidden pluggable-transport launcher (`duru-vpn pt-launch -- <pt> [args…]`).
//!
//! Arti's PT manager and Aether spawn managed transports directly, with no
//! `CREATE_NO_WINDOW`. On Windows a console-subsystem transport such as
//! lyrebird.exe then allocates its own visible cmd window — one per probe,
//! bridge attempt and reconnect, which is exactly what users saw when
//! opening the app. Routing every managed transport through this launcher
//! fixes it at the source: the engine binary is GUI-subsystem (no console
//! of its own), and the launcher starts the real transport with
//! `CREATE_NO_WINDOW`, proxying stdin/stdout/stderr byte-for-byte so the
//! managed-PT protocol (VERSION / CMETHOD / …) is unchanged.
//!
//! The launcher also keeps the transport's lifetime tied to its own: when
//! Arti/Aether closes the launcher's stdin (the PT spec's
//! `TOR_PT_EXIT_ON_STDIN_CLOSE` path) or kills the launcher, the real
//! transport is killed too — on Windows via a kill-on-close Job Object, so
//! even a hard kill of the launcher cannot orphan a lyrebird.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// Environment variable the engine sets when spawning Aether on Windows so
/// Aether routes its own managed transports through this launcher too.
pub const LAUNCHER_ENV: &str = "DURU_PT_LAUNCHER";

/// Arguments Arti/Aether pass to the launcher for a real transport binary.
pub fn launcher_arguments(real_binary: &Path) -> Vec<String> {
    vec![
        "pt-launch".to_owned(),
        "--".to_owned(),
        real_binary.to_string_lossy().into_owned(),
    ]
}

/// Parse `pt-launch` arguments: an optional `--`, then the real transport
/// program and its arguments, preserved verbatim (paths may contain spaces
/// and transport flags may start with `-`).
pub fn parse_arguments(args: &[OsString]) -> Option<(PathBuf, Vec<OsString>)> {
    let mut iter = args.iter();
    let first = iter.next()?;
    let program = if first == "--" { iter.next()? } else { first };
    if program.is_empty() {
        return None;
    }
    Some((PathBuf::from(program), iter.cloned().collect()))
}

/// Per-binary state directory under the PT manager's state location.
/// Arti names the state directory after the binary it launches — now the
/// launcher (`duru-vpn`) for every transport — so without this, lyrebird
/// and conjure would share one `TOR_PT_STATE_LOCATION`. Give each real
/// binary its own subdirectory, as it had when launched directly.
fn state_subdir(state: &Path, program: &Path) -> PathBuf {
    let stem = program
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "pt".to_owned());
    // Same stem from different directories (bundled vs user override) must
    // not share state either; fold a short path hash into the name.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in program.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    state.join(format!("{stem}-{hash:08x}"))
}

/// Run the real transport and proxy its stdio. Returns the transport's
/// exit code (1 when it was killed by a signal or could not start).
pub fn run(args: &[OsString]) -> i32 {
    let Some((program, program_args)) = parse_arguments(args) else {
        eprintln!("usage: duru-vpn pt-launch -- <pluggable-transport> [args...]");
        return 2;
    };

    let mut command = Command::new(&program);
    command
        .args(&program_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(state) = std::env::var_os("TOR_PT_STATE_LOCATION") {
        let dir = state_subdir(Path::new(&state), &program);
        if std::fs::create_dir_all(&dir).is_ok() {
            command.env("TOR_PT_STATE_LOCATION", &dir);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // The whole point: the real transport never gets a console window.
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Own process group so the launcher can reap the transport (and
        // anything it spawned) when stdin closes.
        command.process_group(0);
    }

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) => {
            eprintln!(
                "duru-vpn pt-launch: could not start {}: {err}",
                program.display()
            );
            return 1;
        }
    };
    #[cfg(windows)]
    {
        let job = job::attach(&child);
        // Dropping the job kills the whole transport tree; proxy_stdio
        // does that only if a grandchild keeps the pipes open after the
        // transport itself has exited.
        proxy_stdio(&mut child, move || drop(job))
    }
    #[cfg(not(windows))]
    proxy_stdio(&mut child, || {})
}

/// Pump stdin → child and child stdout/stderr → ours until the child
/// exits. Closing our stdin kills the child (managed PTs are expected to
/// exit then; do not rely on the transport honouring it).
/// `kill_tree_extra` tears down anything the child spawned (on Windows,
/// dropping the kill-on-close Job); it runs only if the output pumps do
/// not finish promptly after the child exits.
fn proxy_stdio(child: &mut Child, kill_tree_extra: impl FnOnce()) -> i32 {
    let mut child_stdin = child.stdin.take();
    let mut child_stdout = child.stdout.take();
    let mut child_stderr = child.stderr.take();

    // Flush per chunk: the PT protocol is line-based, but a partial
    // line must never sit in a LineWriter buffer waiting for EOF.
    fn pump(mut source: impl Read, mut sink: impl Write) {
        let mut buffer = [0u8; 8192];
        loop {
            match source.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    if sink.write_all(&buffer[..read]).is_err() || sink.flush().is_err() {
                        break;
                    }
                }
            }
        }
    }
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let out_done = done_tx.clone();
    let out_thread = std::thread::spawn(move || {
        if let Some(source) = child_stdout.take() {
            pump(source, std::io::stdout().lock());
        }
        let _ = out_done.send(());
    });
    let err_thread = std::thread::spawn(move || {
        if let Some(source) = child_stderr.take() {
            pump(source, std::io::stderr().lock());
        }
        let _ = done_tx.send(());
    });

    // Forward our stdin on this thread; EOF means the PT manager is done
    // with us, so stop the transport instead of leaving it running.
    let stdin_closed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stdin_flag = stdin_closed.clone();
    let in_thread = std::thread::spawn(move || {
        let mut source = std::io::stdin().lock();
        let mut buffer = [0u8; 8192];
        loop {
            match source.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    let Some(sink) = child_stdin.as_mut() else {
                        break;
                    };
                    if sink.write_all(&buffer[..read]).is_err() || sink.flush().is_err() {
                        break;
                    }
                }
            }
        }
        // Dropping child_stdin closes the transport's stdin.
        drop(child_stdin);
        stdin_flag.store(true, std::sync::atomic::Ordering::SeqCst);
    });

    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if stdin_closed.load(std::sync::atomic::Ordering::SeqCst) {
                    // Give a well-behaved transport a moment to exit on
                    // stdin close, then kill it (whole group on Unix).
                    let deadline =
                        std::time::Instant::now() + std::time::Duration::from_millis(500);
                    let mut status = None;
                    while std::time::Instant::now() < deadline {
                        if let Ok(Some(done)) = child.try_wait() {
                            status = Some(done);
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    if status.is_none() {
                        kill_tree(child);
                        status = child.wait().ok();
                    }
                    break status;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(_) => break None,
        }
    };

    // Bounded join: the transport has exited, but a grandchild that
    // inherited its stdout/stderr pipe would keep a pump blocked on
    // read forever and hang the launcher (and with it Arti's PT
    // manager). Give the pumps a short grace to drain to EOF; if they
    // are still stuck, kill the whole tree (process group on Unix,
    // Job Object on Windows) and give them one more short grace.
    // Anything still stuck after that is detached — process exit
    // closes our side of the pipes.
    let mut finished = 0;
    let drain = |finished: &mut usize, budget: std::time::Duration| {
        let deadline = std::time::Instant::now() + budget;
        while *finished < 2 {
            let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now())
            else {
                break;
            };
            match done_rx.recv_timeout(remaining) {
                Ok(()) => *finished += 1,
                Err(_) => break,
            }
        }
    };
    drain(&mut finished, std::time::Duration::from_millis(300));
    if finished < 2 {
        kill_tree(child);
        kill_tree_extra();
        drain(&mut finished, std::time::Duration::from_millis(700));
    }
    if finished == 2 {
        let _ = out_thread.join();
        let _ = err_thread.join();
    } else {
        drop(out_thread);
        drop(err_thread);
    }
    // The stdin thread may still be blocked reading a pipe the manager
    // keeps open after the transport died; do not wait for it.
    drop(in_thread);
    status.and_then(|status| status.code()).unwrap_or(1)
}

fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    {
        // Negative pid = the child's process group (see process_group(0)).
        unsafe {
            libc_kill(-(child.id() as i32), 9);
        }
    }
    let _ = child.kill();
}

#[cfg(unix)]
unsafe fn libc_kill(pid: i32, signal: i32) {
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    unsafe {
        kill(pid, signal);
    }
}

/// Windows Job Object with kill-on-close: when the launcher process dies
/// for any reason (including being killed by the PT manager), Windows
/// terminates the transport instead of orphaning it.
#[cfg(windows)]
pub mod job {
    use std::ffi::c_void;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::process::Child;

    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: u32 = 9;

    #[repr(C)]
    #[derive(Default)]
    struct BasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimitInformation {
        basic_limit_information: BasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_limit: usize,
        peak_job_memory_limit: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(
            job: *mut c_void,
            class: u32,
            info: *const c_void,
            length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
    }

    /// Owned kill-on-close job handle. `OwnedHandle` (unlike a raw
    /// `*mut c_void`) is `Send + Sync`: Windows handles may be moved
    /// between threads and closed from any thread. That matters beyond
    /// this module — `ChildProcess` holds a `Job`, `TunHandle` holds a
    /// `ChildProcess`, and `Config` holds the parked `TunHandle`, so a
    /// raw-pointer job made `Config` itself `!Send` on Windows and
    /// every spawned engine future failed to compile in CI.
    pub struct Job(OwnedHandle);

    // Compile-time regression guard for the above.
    const _: fn() = || {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Job>();
    };

    /// Best-effort: if the job cannot be created or assigned (already in
    /// an incompatible job), the stdin-close kill in `proxy_stdio` still
    /// covers the normal shutdown path.
    pub fn attach(child: &Child) -> Option<Job> {
        attach_handle(child.as_raw_handle() as *mut c_void)
    }

    /// Attach any process handle (e.g. a tokio sidecar child) to a
    /// kill-on-close job so its whole tree dies with the owner.
    pub fn attach_handle(process: *mut c_void) -> Option<Job> {
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return None;
            }
            let job = Job(OwnedHandle::from_raw_handle(handle));
            let mut info = ExtendedLimitInformation::default();
            info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job.0.as_raw_handle() as *mut c_void,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                &info as *const _ as *const c_void,
                std::mem::size_of::<ExtendedLimitInformation>() as u32,
            ) == 0
            {
                return None;
            }
            if AssignProcessToJobObject(job.0.as_raw_handle() as *mut c_void, process) == 0 {
                return None;
            }
            Some(job)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn arguments_preserve_program_and_flags() {
        let (program, args) = parse_arguments(&os(&[
            "--",
            "C:\\Program Files\\lyrebird.exe",
            "--log",
            "-x",
        ]))
        .unwrap();
        assert_eq!(program, PathBuf::from("C:\\Program Files\\lyrebird.exe"));
        assert_eq!(args, os(&["--log", "-x"]));
        let (program, args) = parse_arguments(&os(&["/usr/bin/obfs4proxy"])).unwrap();
        assert_eq!(program, PathBuf::from("/usr/bin/obfs4proxy"));
        assert!(args.is_empty());
        assert!(parse_arguments(&[]).is_none());
        assert!(parse_arguments(&os(&["--"])).is_none());
        assert!(parse_arguments(&os(&[""])).is_none());
    }

    #[test]
    fn launcher_arguments_round_trip() {
        let built = launcher_arguments(Path::new("/opt/pt/lyrebird.exe"));
        assert_eq!(built[0], "pt-launch");
        let (program, args) = parse_arguments(&os(&built[1..]
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()))
        .unwrap();
        assert_eq!(program, PathBuf::from("/opt/pt/lyrebird.exe"));
        assert!(args.is_empty());
    }

    #[test]
    fn state_subdir_separates_binaries() {
        let state = Path::new("/tmp/pt-state");
        let lyrebird = state_subdir(state, Path::new("/app/lyrebird.exe"));
        let conjure = state_subdir(state, Path::new("/app/conjure.exe"));
        let override_lyrebird = state_subdir(state, Path::new("/elsewhere/lyrebird.exe"));
        assert!(lyrebird.starts_with(state));
        assert_ne!(lyrebird, conjure);
        assert_ne!(lyrebird, override_lyrebird);
        assert_eq!(
            lyrebird,
            state_subdir(state, Path::new("/app/lyrebird.exe"))
        );
    }
}
