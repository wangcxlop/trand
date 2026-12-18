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
    /// Share one file. On Windows use --to with a ticket from receive --listen
    Send {
        file: PathBuf,
        /// Connect outbound to a receiver ticket instead of waiting for an inbound connection
        #[arg(long, value_name = "RECEIVER_TICKET")]
        to: Option<String>,
        /// Local LAN IP, or 127.0.0.1 for a same-host test
        #[arg(long)]
        bind: Option<IpAddr>,
    },
    /// Receive a file using a sender ticket or issue a ticket with --listen
    Receive {
        #[arg(required_unless_present = "listen", conflicts_with = "listen")]
        ticket: Option<String>,
        /// Wait up to five minutes for one sender using send --to
        #[arg(long)]
        listen: bool,
        /// New destination file in an existing directory
        #[arg(long)]
        out: PathBuf,
        /// Optional local IP to bind
        #[arg(long)]
        bind: Option<IpAddr>,
    },
}

fn print_ticket(ticket: &str) -> Result<()> {
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "ticket={ticket}")?;
    stdout.flush()?;
    Ok(())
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
    let push = matches!(
        &action,
        Action::Send { to: Some(_), .. } | Action::Receive { listen: true, .. }
    );
    let result = match action {
        Action::Send { file, bind, to } => match to {
            Some(ticket) => trand_core::send_to(&file, &ticket, bind, progress).await,
            None => trand_core::send(&file, bind, print_ticket, progress).await,
        },
        Action::Receive {
            ticket, out, bind, ..
        } => match ticket {
            Some(ticket) => trand_core::receive(&ticket, &out, bind, progress).await,
            None => trand_core::receive_listen(&out, bind, print_ticket, progress).await,
        },
    };
    if interactive {
        eprintln!();
    }
    if let Err(err) = &result
        && err.is::<trand_core::ConnectionFailure>()
    {
        if push {
            eprintln!(
                "Check the LAN address and inbound UDP on the receiver. Direct transfer requires one reachable listener."
            );
        } else {
            eprintln!(
                "If inbound UDP is blocked on the sender, try receive --listen on the receiver and send --to on the sender."
            );
        }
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
