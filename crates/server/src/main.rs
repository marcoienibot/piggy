mod account;
mod ai;
mod auth;
mod channel;
mod cleanup;
mod config;
mod connection;
mod db;
mod delivery;
mod group;
mod http;
mod id;
mod manual;
mod mcp;
mod media;
mod merge;
mod notify;
mod person;
mod post;
mod posting_times;
mod publisher;
mod services;
mod sync;
#[cfg(test)]
mod tests;
mod time;
mod token;
mod web;

use std::{env, io, mem, sync::Arc, time::Duration};

use anyhow::Context;
use clap::Parser;
use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
    sync::oneshot,
};
use tracing::{info, level_filters::LevelFilter, warn};
use tracing_subscriber::{filter::Targets, layer::SubscriberExt, util::SubscriberInitExt};

use crate::{
    config::{Config, PublicUrl},
    http::App,
};

/// How long open requests may take to finish after a signal to stop.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// Shows what `RUST_LOG` asks for. The MCP library has several lines for every request, which nobody needs.
fn init_log() -> anyhow::Result<()> {
    let filter = match env::var("RUST_LOG") {
        Ok(filter) => filter.parse().context("RUST_LOG is not right")?,
        Err(_) => Targets::new()
            .with_default(LevelFilter::INFO)
            .with_target("rmcp", LevelFilter::WARN),
    };
    let log = tracing_subscriber::fmt().with_max_level(LevelFilter::TRACE);
    log.finish().with(filter).init();
    Ok(())
}

/// When a large block of memory is free, glibc gives it back to the system. But then it keeps the next ones of that size,
/// for the time after them. So the memory of a password hash or a photo would stay with Piggy until it stops. macOS takes
/// it back by itself when it runs short.
fn keep_no_large_blocks() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: it only changes how memory is managed from now on. This is the limit that glibc starts with, in bytes.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    keep_no_large_blocks();
    init_log()?;
    let config = Config::parse();

    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let stop = async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
        }
    };

    let listener = TcpListener::bind(config.listen)
        .await
        .with_context(|| format!("cannot listen on {}", config.listen))?;
    let address = listener.local_addr()?;

    let data_dir = config.data_dir()?;
    // Before the database, so that a second Piggy started by mistake fails without changing it. The file stays open until
    // the process ends, because work on the database can go on after `main`.
    mem::forget(db::lock(&data_dir)?);
    let services = config.services();
    let public_url = config
        .public_url
        .unwrap_or_else(|| PublicUrl::localhost(address.port()));
    let app = App::new(&data_dir, public_url, services, config.ai)?;
    let needs_setup = !app.db.call(|conn| auth::has_owner(conn)).await?;

    info!("listening on {address}, open {}", app.public_url.origin());
    if needs_setup {
        // Not a log line, so that no log filter can hide it.
        println!(
            "\nPiggy is not set up yet. Open {} and enter this setup code: {}\n",
            app.public_url.origin(),
            app.setup_code
        );
    }

    serve(listener, app, stop, SHUTDOWN_GRACE).await?;
    info!("stopped");
    Ok(())
}

/// Serves until `stop` resolves, then waits at most `grace` for open requests, also the ones to the services.
async fn serve(
    listener: TcpListener,
    app: Arc<App>,
    stop: impl Future<Output = ()> + Send + 'static,
    grace: Duration,
) -> io::Result<()> {
    let (stopping, stopped) = oneshot::channel();
    let router = http::router(app.clone());
    let publisher = tokio::spawn(publisher::run(app.clone()));
    let stopped_app = app.clone();
    let server = axum::serve(listener, router).with_graceful_shutdown(async move {
        stop.await;
        // Event streams never finish by themselves.
        stopped_app.latest_seq.send_replace(None);
        stopped_app.publisher.stop();
        let _ = stopping.send(());
    });
    let server = async {
        server.await?;
        publisher.await.map_err(io::Error::other)
    };
    let deadline = async {
        let _ = stopped.await;
        tokio::time::sleep(grace).await;
    };
    let result = tokio::select! {
        result = server => result,
        () = ai::alt_text::work(&app) => unreachable!("it never returns"),
        () = notify::run(&app) => unreachable!("it never returns"),
        () = deadline => {
            warn!("some requests did not finish in time");
            Ok(())
        }
    };
    app.ai.stop().await;
    result
}
