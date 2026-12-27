use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;
use tokio::net::TcpListener;
use xingyu_sync_server::{AppState, build_router};

fn run_healthcheck(bind_addr: &str) -> std::process::ExitCode {
    let port = bind_addr
        .rsplit(':')
        .next()
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(18795);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_secs(2)) else {
        return std::process::ExitCode::FAILURE;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    if stream
        .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return std::process::ExitCode::FAILURE;
    }
    let mut buf = String::new();
    let _ = stream.read_to_string(&mut buf);
    if buf.contains("200 OK") && buf.contains("\"status\":\"ok\"") {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("Shutdown signal received, flushing SQLite WAL and exiting cleanly...");
}

fn main() -> std::process::ExitCode {
    let bind_addr =
        std::env::var("XINGYU_BIND").unwrap_or_else(|_| "0.0.0.0:18795".to_string());
    if std::env::args().any(|a| a == "--healthcheck") {
        return run_healthcheck(&bind_addr);
    }

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("failed to build tokio runtime: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };

    rt.block_on(async move {
        tracing_subscriber::fmt::init();
        let data_dir = std::env::var("XINGYU_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("./data"));
        let jwt_secret = std::env::var("XINGYU_JWT_SECRET").ok();

        let state = match AppState::open(&data_dir, jwt_secret) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!("failed to initialize sync database: {e}");
                return std::process::ExitCode::FAILURE;
            }
        };
        let app = build_router(state);

        let addr: SocketAddr = match bind_addr.parse() {
            Ok(a) => a,
            Err(e) => {
                tracing::error!("invalid XINGYU_BIND '{bind_addr}': {e}");
                return std::process::ExitCode::FAILURE;
            }
        };
        let listener = match TcpListener::bind(addr).await {
            Ok(l) => l,
            Err(e) => {
                tracing::error!("failed to bind {addr}: {e}");
                return std::process::ExitCode::FAILURE;
            }
        };
        tracing::info!(
            "XingYu Sync Server listening on http://{addr} (data={})",
            data_dir.display()
        );
        if let Err(e) = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown_signal())
        .await
        {
            tracing::error!("server error: {e}");
            return std::process::ExitCode::FAILURE;
        }
        std::process::ExitCode::SUCCESS
    })
}
