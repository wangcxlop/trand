use std::{
    io::{self, IsTerminal, Write},
    net::IpAddr,
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::Result;
use clap::{CommandFactory, Parser, Subcommand};
use trand_core::{Report, Route};

#[derive(Parser)]
#[command(name = "trand", version, about = "Trand — direct LAN file transfer")]
struct Cli {
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// Share a single file using a one-time ticket valid for five minutes
    Send {
        file: PathBuf,
        /// Local LAN IP, or 127.0.0.1 for a same-host test
        #[arg(long)]
        bind: Option<IpAddr>,
    },
    /// Download and verify a file without overwriting an existing path
    Receive {
        ticket: String,
        /// New destination file in an existing directory
        #[arg(long)]
        out: PathBuf,
        /// Optional local IP to bind
        #[arg(long)]
        bind: Option<IpAddr>,
    },
}

async fn run(action: Action) -> Result<Report> {
    let interactive = io::stderr().is_terminal();
    let mut last = Instant::now();
    let progress = |done: u64, total: u64| {
        if interactive && (last.elapsed() >= Duration::from_millis(250) || done == total) {
            eprint!("\r{done}/{total} bytes");
            last = Instant::now();
        }
    };
    let result = match action {
        Action::Send { file, bind } => {
            trand_core::send(
                &file,
                bind,
                |ticket| {
                    let mut stdout = io::stdout().lock();
                    writeln!(stdout, "ticket={ticket}")?;
                    stdout.flush()?;
                    Ok(())
                },
                progress,
            )
            .await
        }
        Action::Receive { ticket, out, bind } => {
            trand_core::receive(&ticket, &out, bind, progress).await
        }
    };
    if interactive {
        eprintln!();
    }
    result
}

fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn main() -> Result<()> {
    let main_started = Instant::now();
    let Some(action) = Cli::parse().command else {
        Cli::command().print_help()?;
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let startup = main_started.elapsed();
    let report = runtime.block_on(async {
        tokio::select! {
            result = run(action) => result,
            _ = tokio::signal::ctrl_c() => anyhow::bail!("transfer cancelled"),
        }
    })?;
    let stop_started = Instant::now();
    drop(runtime);
    let runtime_stop = stop_started.elapsed();
    let route = match report.route {
        Route::Direct => "direct",
        Route::Relay => "relay",
        Route::Unknown => "unknown",
    };
    println!(
        "path={route} handshake_ms={:.3} data_ms={:.3} mib_s={:.3} bytes={} blake3={} \
         bind_ms={:.3} startup_ms={:.3} save_ms={:.3} confirm_ms={:.3} shutdown_ms={:.3} \
         runtime_stop_ms={:.3} cli_ms={:.3}",
        milliseconds(report.handshake),
        milliseconds(report.data),
        report.mib_per_second(),
        report.bytes,
        report.blake3,
        milliseconds(report.bind),
        milliseconds(startup),
        milliseconds(report.save),
        milliseconds(report.confirm),
        milliseconds(report.shutdown),
        milliseconds(runtime_stop),
        milliseconds(main_started.elapsed()),
    );
    Ok(())
}
