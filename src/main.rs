// The engine is a GUI-subsystem binary on Windows release builds, like
// the desktop UI: opening Duru VPN must never flash a cmd window next to
// it. Command-line subcommands re-attach to the parent terminal (see
// `console::attach_parent`), and `DURU_VPN_CONSOLE=1` keeps a visible
// console for debugging; otherwise logs go to a file and to the pipe the
// desktop UI reads.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use anyhow::Context;
use clap::Parser;
use duru_vpn::{cli, config, engine};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Before clap parses, so --help and usage errors reach the terminal
    // that launched us. The desktop UI has no console to attach to.
    console::attach_parent();
    let cli = cli::Cli::parse();

    match cli.command {
        cli::Command::Core(args) => {
            let path = args.path()?;
            let mut cfg = config::Config::load(&path)?;
            apply_tun_override(&mut cfg, &args);
            console::prepare_core();
            init_tracing(&cfg);
            engine::run(cfg).await
        }
        cli::Command::Status(args) => {
            let path = args.path()?;
            let cfg = config::Config::load(&path)?;
            engine::status::print(&cfg, args.json)
        }
        cli::Command::Check(args) => {
            let path = args.path()?;
            let mut cfg = config::Config::load(&path)
                .with_context(|| format!("configuration is invalid: {}", path.display()))?;
            apply_tun_override(&mut cfg, &args);
            println!("{:#?}", cfg.redacted());
            Ok(())
        }
        cli::Command::Recover => engine::tun::recover().await,
        cli::Command::Bridges(args) => {
            let path = args.path()?;
            let cfg = config::Config::load(&path)?;
            if args.daily {
                engine::bridge_monitor::run_daily(&cfg).await?;
            }
            engine::bridges::run_cli(&cfg, args.probe, args.update, args.json).await
        }
    }
}

fn apply_tun_override(cfg: &mut config::Config, args: &cli::ConfigArgs) {
    if args.tun {
        cfg.tun.enabled = true;
    } else if args.no_tun {
        cfg.tun.enabled = false;
    }
}

fn init_tracing(cfg: &config::Config) {
    use std::io::IsTerminal;

    let level = cfg.log.level.as_str();
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(format!("warn,duru_vpn={level},tun2proxy={level}")));
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_ansi(std::io::stdout().is_terminal());
    // On Windows the engine has no console of its own, so its log also
    // lands in <data_dir>/logs/engine.log for after-the-fact diagnosis.
    // Stdout stays connected: the desktop UI pumps it into its Logs page.
    #[cfg(windows)]
    if let Some(file) = open_log_file(&cfg.paths.data_dir) {
        builder
            .with_writer(move || TeeWriter {
                file: file.try_clone().ok(),
                stdout: std::io::stdout(),
            })
            .init();
        return;
    }
    builder.init();
}

/// Append to `<data_dir>/logs/engine.log`, rotating one generation at
/// 5 MiB so a long-running engine cannot fill the disk with logs.
#[cfg(windows)]
fn open_log_file(data_dir: &std::path::Path) -> Option<std::fs::File> {
    let dir = data_dir.join("logs");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("engine.log");
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > 5 * 1024 * 1024) {
        let _ = std::fs::rename(&path, dir.join("engine.log.1"));
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()
}

#[cfg(windows)]
struct TeeWriter {
    file: Option<std::fs::File>,
    stdout: std::io::Stdout,
}

#[cfg(windows)]
impl std::io::Write for TeeWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Some(file) = &mut self.file {
            let _ = file.write_all(buf);
        }
        self.stdout.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if let Some(file) = &mut self.file {
            let _ = file.flush();
        }
        self.stdout.flush()
    }
}

/// Windows console handling for a GUI-subsystem engine binary.
#[cfg(windows)]
mod console {
    use std::ffi::c_void;

    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    const STD_INPUT_HANDLE: u32 = u32::MAX - 9; // -10
    const STD_OUTPUT_HANDLE: u32 = u32::MAX - 10; // -11
    const STD_ERROR_HANDLE: u32 = u32::MAX - 11; // -12
    const SW_HIDE: i32 = 0;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
        fn AllocConsole() -> i32;
        fn GetConsoleWindow() -> *mut c_void;
        fn GetStdHandle(handle: u32) -> *mut c_void;
        fn SetStdHandle(handle: u32, value: *mut c_void) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn ShowWindow(window: *mut c_void, command: i32) -> i32;
    }

    fn debug_console() -> bool {
        std::env::var_os("DURU_VPN_CONSOLE").is_some_and(|value| value != "0")
    }

    /// Point stdin/stdout/stderr at the attached console. A GUI-subsystem
    /// process starts with null standard handles, so without this the
    /// CLI subcommands would print into the void. Handles that were
    /// already redirected (pipe or file) are left alone.
    unsafe fn adopt_console_handles() {
        for (id, name) in [
            (STD_INPUT_HANDLE, "CONIN$"),
            (STD_OUTPUT_HANDLE, "CONOUT$"),
            (STD_ERROR_HANDLE, "CONOUT$"),
        ] {
            let current = unsafe { GetStdHandle(id) };
            if !current.is_null() && current != (-1isize) as *mut c_void {
                continue;
            }
            let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
            let handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    0xC000_0000, // GENERIC_READ | GENERIC_WRITE
                    3,           // FILE_SHARE_READ | FILE_SHARE_WRITE
                    std::ptr::null(),
                    3, // OPEN_EXISTING
                    0,
                    std::ptr::null_mut(),
                )
            };
            if handle != (-1isize) as *mut c_void {
                unsafe { SetStdHandle(id, handle) };
            }
        }
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *const c_void,
            disposition: u32,
            flags: u32,
            template: *mut c_void,
        ) -> *mut c_void;
    }

    /// CLI subcommands: print into the terminal that launched us, if any.
    /// `DURU_VPN_CONSOLE=1` also allocates a fresh visible console when
    /// there is no parent terminal (double-click debugging).
    pub fn attach_parent() {
        unsafe {
            if AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
                adopt_console_handles();
            } else if debug_console() && AllocConsole() != 0 {
                adopt_console_handles();
            }
        }
    }

    /// Core mode: no visible console, ever, unless the developer asked
    /// for one. A hidden console is still allocated so console-subsystem
    /// helpers that Arti spawns itself (lyrebird and other pluggable
    /// transports, which get no CREATE_NO_WINDOW from the library)
    /// inherit it instead of popping up their own cmd window. The
    /// redirected stdout/stderr pipes from the desktop UI are preserved
    /// across the allocation.
    pub fn prepare_core() {
        if debug_console() {
            attach_parent();
            return;
        }
        unsafe {
            if !GetConsoleWindow().is_null() {
                // Started explicitly from a terminal: that console is
                // the developer's own, keep logging into it.
                return;
            }
            let saved = [
                GetStdHandle(STD_INPUT_HANDLE),
                GetStdHandle(STD_OUTPUT_HANDLE),
                GetStdHandle(STD_ERROR_HANDLE),
            ];
            if AllocConsole() != 0 {
                let window = GetConsoleWindow();
                if !window.is_null() {
                    ShowWindow(window, SW_HIDE);
                }
                for (id, handle) in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
                    .into_iter()
                    .zip(saved)
                {
                    if !handle.is_null() && handle != (-1isize) as *mut c_void {
                        SetStdHandle(id, handle);
                    }
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod console {
    pub fn attach_parent() {}
    pub fn prepare_core() {}
}
