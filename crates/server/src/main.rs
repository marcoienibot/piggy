mod auth;
mod config;
mod db;
mod http;
#[cfg(test)]
mod tests;
mod web;

use std::{io, time::Duration};

use anyhow::Context;
use axum::Router;
use clap::Parser;
use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
    sync::oneshot,
};
use tracing::{info, warn};

use crate::{
    config::{Config, PublicUrl},
    db::Db,
    http::App,
};

/// How long open requests may take to finish after a signal to stop.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let config = Config::parse();

    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let stop = async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
        }
    };

    // Before the database, so that a second Piggy started by mistake fails without migrating it.
    let listener = TcpListener::bind(config.listen)
        .await
        .with_context(|| format!("cannot listen on {}", config.listen))?;
    let address = listener.local_addr()?;

    let db = Db::open(&config.data_dir()?)?;
    let needs_setup = !db.call(|conn| auth::has_owner(conn)).await?;
    let public_url = config
        .public_url
        .unwrap_or_else(|| PublicUrl::localhost(address.port()));
    let app = App::new(db, public_url)?;

    info!("listening on {address}, open {}", app.public_url.origin());
    if needs_setup {
        // Not a log line, so that no log filter can hide it.
        println!(
            "\nPiggy is not set up yet. Open {} and enter this setup code: {}\n",
            app.public_url.origin(),
            app.setup_code
        );
    }

    serve(listener, http::router(app), stop, SHUTDOWN_GRACE).await?;
    info!("stopped");
    Ok(())
}

/// Serves until `stop` resolves, then waits at most `grace` for open requests.
async fn serve(
    listener: TcpListener,
    router: Router,
    stop: impl Future<Output = ()> + Send + 'static,
    grace: Duration,
) -> io::Result<()> {
    let (stopping, stopped) = oneshot::channel();
    let server = axum::serve(listener, router).with_graceful_shutdown(async move {
        stop.await;
        let _ = stopping.send(());
    });
    let deadline = async {
        let _ = stopped.await;
        tokio::time::sleep(grace).await;
    };
    tokio::select! {
        result = server.into_future() => result,
        () = deadline => {
            warn!("some requests did not finish in time");
            Ok(())
        }
    }
}
