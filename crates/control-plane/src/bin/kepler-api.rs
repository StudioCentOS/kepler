use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use kepler_control_plane::{api, state::AppState};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => url,
        _ => {
            tracing::error!(
                "DATABASE_URL is not set; the API does not guess a database \
                 (e.g. postgres://postgres@127.0.0.1:5432/kepler with the password in PGPASSWORD)"
            );
            std::process::exit(2);
        }
    };

    // Sealed secrets (provider keys, cloud credentials) need a key that survives a restart. Starting
    // without one would store them under a key nobody keeps. A throwaway instance (tests, a laptop) says so.
    if !kepler_control_plane::store_core::secrets::key_is_configured()
        && std::env::var("KEPLER_ALLOW_EPHEMERAL_VAULT").map_or(true, |value| value != "1")
    {
        tracing::error!(
            "no vault key: set KEPLER_ENCRYPTION_KEY or KEPLER_VAULT_KEY_FILE, \
             or KEPLER_ALLOW_EPHEMERAL_VAULT=1 for a throwaway instance whose sealed secrets may be lost"
        );
        std::process::exit(2);
    }

    let state = AppState::new(&database_url)
        .await
        .expect("failed to initialize application state");

    match kepler_control_plane::orchestrator::cut_off::close(&state, std::time::Duration::ZERO)
        .await
    {
        Ok(count) if count > 0 => tracing::warn!(count, "ended the runs cut off by a restart"),
        Ok(_) => {}
        Err(error) => tracing::warn!(%error, "failed to look for runs cut off by a restart"),
    }
    tokio::spawn(kepler_control_plane::orchestrator::cut_off::keep_looking(
        state.clone(),
    ));
    tokio::spawn(kepler_control_plane::terminal_cards::keep_looking(
        state.clone(),
    ));

    match kepler_control_plane::browse::close_left_open(&state.db).await {
        Ok(count) if count > 0 => tracing::info!(count, "closed the browser questions left open"),
        Ok(_) => {}
        Err(error) => tracing::warn!(%error, "failed to look for browser questions left open"),
    }
    // The list of models takes seconds to come: asked for now, the first menu opens at once.
    tokio::spawn(kepler_control_plane::orchestrator::chat::options::warm());
    let recovery_state = state.clone();
    tokio::spawn(async move {
        loop {
            match recovery_state.workflows.recover_stale(None).await {
                Ok(count) if count > 0 => {
                    tracing::info!(count, "recovered stale workflow executions");
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%error, "failed to recover stale workflows");
                }
            }

            match recovery_state
                .automations
                .claim_due(chrono::Utc::now())
                .await
            {
                Ok(due) => {
                    for auto in due {
                        kepler_control_plane::automations::execute_automation(
                            &recovery_state,
                            &auto,
                        )
                        .await;
                    }
                }
                Err(error) => tracing::warn!(%error, "failed to claim the due automations"),
            }

            // Autonomous daemon tick (R6-B): Node's interval floor is 15s;
            // this 30s loop satisfies it, and per-mandate due times inside
            // the tick still govern the real work. Advisory-locked per org.
            match kepler_control_plane::autonomous::run_due_daemon_ticks(&recovery_state).await {
                Ok(count) if count > 0 => {
                    tracing::info!(count, "autonomous daemon ticks completed");
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "failed to run autonomous daemon ticks"),
            }

            match kepler_control_plane::routines::claim_due_routines(
                &recovery_state,
                chrono::Utc::now(),
            )
            .await
            {
                Ok(due) => {
                    let brain = Arc::new(kepler_control_plane::routines::ControlPlaneBrain);
                    for routine in due {
                        kepler_control_plane::routines::run_routine(
                            &recovery_state,
                            brain.clone(),
                            routine.id,
                            "by schedule",
                            "",
                        )
                        .await;
                    }
                }
                Err(error) => tracing::warn!(%error, "failed to claim the due routines"),
            }

            // On its own too: a credit is looked at also when something else is slow.
            let state = recovery_state.clone();
            tokio::spawn(async move {
                if let Err(error) = kepler_control_plane::cloud::round(&state).await {
                    tracing::warn!(%error, "the cloud credits were not looked at");
                }
            });

            // On its own: a product that does not answer holds nothing else.
            let state = recovery_state.clone();
            tokio::spawn(async move {
                if let Err(error) =
                    kepler_control_plane::defects::round(&state, chrono::Utc::now()).await
                {
                    tracing::warn!(%error, "the defects of the products were not read");
                }
            });

            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });

    let router = Router::new()
        .merge(api::router(state.clone()))
        .with_state(state);

    let host = std::env::var("KEPLER_HOST").unwrap_or_else(|_| "0.0.0.0".into());
    let port = std::env::var("KEPLER_PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(8080);

    let listener = tokio::net::TcpListener::bind((host.as_str(), port))
        .await
        .expect("failed to bind the Kepler API listener");

    let bound_addr = listener
        .local_addr()
        .expect("failed to read local listener address");
    println!("KEPLER_LISTENING_PORT={}", bound_addr.port());
    let _ = std::io::Write::flush(&mut std::io::stdout());
    tracing::info!("kepler control plane listening on http://{bound_addr}");

    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .expect("kepler control plane server error");
}

/// Ctrl-C from a terminal, SIGTERM from systemd, Docker and Kubernetes: both let in-flight requests finish.
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(error) => {
                tracing::warn!(%error, "could not listen for SIGTERM, only Ctrl-C will stop the server cleanly");
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
    tracing::info!("shutdown signal received");
    kepler_control_plane::orchestrator::cut_off::stop();
}
