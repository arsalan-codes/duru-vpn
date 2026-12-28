use std::net::SocketAddr;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout};
use tracing::warn;

/// Owns a tunnel sidecar and its process group. Dropping this guard
/// (for example when the engine task is aborted on Android) kills the whole
/// group, including pluggable-transport helpers.
pub(super) struct ChildProcess {
    child: Child,
    pid: Option<i32>,
    /// Windows kill-on-close job: dropping/stopping this guard kills the
    /// sidecar's whole tree (Aether's Tor, lyrebird, …), not just the
    /// direct child, so no helper is orphaned after Disconnect.
    #[cfg(windows)]
    _job: Option<crate::pt_launch::job::Job>,
}

impl ChildProcess {
    pub(super) fn new(child: Child) -> Self {
        let pid = child.id().map(|pid| pid as i32);
        #[cfg(windows)]
        let job = child
            .raw_handle()
            .and_then(|handle| crate::pt_launch::job::attach_handle(handle as *mut std::ffi::c_void));
        #[cfg(windows)]
        if job.is_none() {
            warn!("could not attach sidecar to a kill-on-close job; helpers may orphan on disconnect");
        }
        Self {
            child,
            pid,
            #[cfg(windows)]
            _job: job,
        }
    }

    pub(super) fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.child.stdin.take()
    }

    pub(super) fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }

    pub(super) fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }

    pub(super) fn is_finished(&mut self) -> bool {
        if self.pid.is_none() {
            return true;
        }
        match self.child.try_wait() {
            Ok(Some(_)) => {
                self.pid = None;
                true
            }
            Ok(None) => false,
            Err(_) => true,
        }
    }

    pub(super) async fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        let status = self.child.wait().await;
        if status.is_ok() {
            self.pid = None;
        }
        status
    }

    pub(super) async fn stop(&mut self) {
        let Some(pid) = self.pid else {
            // Already reaped; make sure the Child handle is finished waiting.
            let _ = tokio::time::timeout(Duration::from_millis(500), self.child.wait()).await;
            return;
        };
        #[cfg(unix)]
        unsafe {
            libc::kill(-pid, libc::SIGTERM);
            libc::kill(pid, libc::SIGTERM);
        }
        #[cfg(not(unix))]
        {
            let _ = self.child.start_kill();
        }
        match tokio::time::timeout(Duration::from_millis(1500), self.wait()).await {
            Ok(Ok(_)) => return,
            Ok(Err(err)) => {
                warn!(error = %err, "failed to wait for the sidecar");
            }
            Err(_) => {}
        }
        let _ = self.child.start_kill();
        #[cfg(unix)]
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
        if tokio::time::timeout(Duration::from_millis(1000), self.wait())
            .await
            .is_err()
        {
            warn!(pid, "the sidecar did not exit after SIGKILL");
        }
    }
}

impl Drop for ChildProcess {
    fn drop(&mut self) {
        let Some(pid) = self.pid.take() else {
            return;
        };
        #[cfg(unix)]
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
            libc::kill(pid, libc::SIGKILL);
        }
        #[cfg(not(unix))]
        {
            let _ = self.child.start_kill();
        }
    }
}

pub(super) async fn wait_for_socks(target: SocketAddr, listening: &AtomicBool) {
    // A live SOCKS greeting is sufficient on its own: gating on the core's
    // stdout "listening" line meant a working port was ignored until the
    // full startup budget burned if log wording/buffering differed.
    loop {
        if socks_greeting(target).await {
            return;
        }
        let _ = listening;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn socks_greeting(target: SocketAddr) -> bool {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let check = async {
        let mut stream = tokio::net::TcpStream::connect(target).await?;
        stream.write_all(&[5, 1, 0]).await?;
        let mut response = [0; 2];
        stream.read_exact(&mut response).await?;
        Ok::<_, std::io::Error>(response == [5, 0])
    };
    matches!(
        tokio::time::timeout(Duration::from_millis(500), check).await,
        Ok(Ok(true))
    )
}
