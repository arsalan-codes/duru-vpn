use anyhow::Context;
use clap::Parser;
use duru_vpn::{cli, config, engine};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = cli::Cli::parse();

    match cli.command {
        cli::Command::Core(args) => {
            let path = args.path()?;
            let mut cfg = config::Config::load(&path)?;
            apply_tun_override(&mut cfg, &args);
            init_tracing(&cfg.log.level);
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

fn init_tracing(level: &str) {
    use std::io::IsTerminal;

    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(format!("warn,duru_vpn={level},tun2proxy={level}")));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_ansi(std::io::stdout().is_terminal())
        .init();
}
