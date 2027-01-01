//! sipPhone — Layered pure-Rust SIP Softphone shell (`app` / `backend` / `screen` / `ui`) over `app-core`, powered by `iced 0.14`.

// The binary is named `sipPhone` so the OS shows the proper product name (macOS menu bar, Dock).
#![allow(non_snake_case)]
// Without this Windows opens a console behind the phone. A debug build keeps it for the log; the log
// of a release build can still be sent to a file: `sipPhone.exe > log.txt`.
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod app;
mod backend;
mod error;
mod screen;
mod setup;
mod ui;

/// Log filter used when `RUST_LOG` is unset or invalid.
const DEFAULT_LOG_FILTER: &str = concat!(
    env!("CARGO_BIN_NAME"),
    "=info,app_core=info,sip_core=info,warn"
);
/// `rsipstack` logs whole SIP messages, `Authorization` digests included, at INFO.
const RAW_SIP_CAP: &str = "rsipstack=warn";

/// `RUST_LOG` as given, but raw SIP messages only when it names `rsipstack` explicitly.
fn log_filter(env: Option<&str>) -> String {
    match env.map(str::trim) {
        Some(spec) if spec.contains("rsipstack") => spec.to_owned(),
        Some(spec) if !spec.is_empty() => format!("{spec},{RAW_SIP_CAP}"),
        _ => DEFAULT_LOG_FILTER.to_owned(),
    }
}

fn init_tracing() {
    let spec = log_filter(std::env::var("RUST_LOG").ok().as_deref());
    let filter = tracing_subscriber::EnvFilter::try_new(&spec).unwrap_or_else(|err| {
        eprintln!("invalid RUST_LOG ({err}); using {DEFAULT_LOG_FILTER}");
        tracing_subscriber::EnvFilter::new(DEFAULT_LOG_FILTER)
    });
    if let Err(err) = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init()
    {
        eprintln!("tracing subscriber already initialized: {err}");
    }
}

fn main() -> iced::Result {
    init_tracing();
    if let Some(code) = setup::run_if_asked(std::env::args().skip(1)) {
        std::process::exit(code);
    }
    // Kept until the end: it is what stops a second app.
    let _lock = match app_core::default_data_dir().map(|dir| backend::claim(&dir)) {
        Some(Ok(backend::Claim::Only(lock))) => Some(lock),
        Some(Ok(backend::Claim::Taken)) => {
            tracing::info!("already running: its window is shown instead");
            return Ok(());
        }
        Some(Err(err)) => {
            tracing::warn!(%err, "cannot tell whether another copy is running");
            None
        }
        None => None,
    };
    app::run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_sip_messages_are_logged_only_when_rsipstack_is_named() {
        assert_eq!(log_filter(None), DEFAULT_LOG_FILTER);
        assert_eq!(log_filter(Some("  ")), DEFAULT_LOG_FILTER);
        assert_eq!(log_filter(Some("debug")), "debug,rsipstack=warn");
        assert_eq!(
            log_filter(Some("debug,rsipstack=info")),
            "debug,rsipstack=info"
        );
    }
}
