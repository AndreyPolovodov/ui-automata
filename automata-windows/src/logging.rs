//! Also compiled into `automata-tools`, so it must stay platform independent.

/// Workspace crates that get DEBUG level in the log file; everything else is INFO.
const OWN_CRATES: &[&str] = 
    &["automata_browser", "automata_linux", "automata_tools", "automata_windows", "ui_automata"];

/// Build a file dispatch: INFO for third-party crates, DEBUG for workspace crates.
/// Returns `None` if the file can't be opened.
fn make_file_dispatch(log_path: &std::path::Path) -> Option<fern::Dispatch> {
    match fern::log_file(log_path) {
        Ok(file) => {
            let mut dispatch = fern::Dispatch::new()
                .level(log::LevelFilter::Info)
                .format(|out, message, record| {
                    out.finish(format_args!(
                        "[{}] [{}] {}",
                        chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ"),
                        record.level(),
                        message
                    ))
                })
                .chain(file);
            for krate in OWN_CRATES {
                dispatch = dispatch.level_for(*krate, log::LevelFilter::Debug);
            }
            Some(dispatch)
        }
        Err(e) => {
            eprintln!("could not open log file {}: {e}", log_path.display());
            None
        }
    }
}

/// File-only logger — no stdout output. Used in pipe mode (spawned by automata-client).
///
/// Call once at startup before any `log::` calls.
pub fn init_logging_file_only(log_path: &std::path::Path) {
    let mut dispatch = fern::Dispatch::new();
    if let Some(file_dispatch) = make_file_dispatch(log_path) {
        dispatch = dispatch.chain(file_dispatch);
    }
    if let Err(e) = dispatch.apply() {
        eprintln!("failed to initialise logging: {e}");
    }
}

/// Initialise logging: coloured stdout (Info for everything, override with `RUST_LOG`) and optional
/// file (Info for third-party crates, Debug for workspace crates).
///
/// Call once at startup before any `log::` calls.
pub fn init_logging(log_path: Option<&std::path::Path>) {
    let stdout_level = std::env::var("RUST_LOG")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(log::LevelFilter::Info);

    let colors = fern::colors::ColoredLevelConfig::new()
        .error(fern::colors::Color::Red)
        .warn(fern::colors::Color::Yellow)
        .info(fern::colors::Color::Green)
        .debug(fern::colors::Color::Cyan)
        .trace(fern::colors::Color::White);

    let stdout_dispatch = fern::Dispatch::new()
        .level(stdout_level)
        .format(move |out, message, record| {
            out.finish(format_args!(
                "[{} {:<5} {}] {}",
                chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ"),
                colors.color(record.level()),
                record.target(),
                message
            ))
        })
        .chain(std::io::stdout());

    let mut dispatch = fern::Dispatch::new().chain(stdout_dispatch);

    if let Some(path) = log_path {
        if let Some(file_dispatch) = make_file_dispatch(path) {
            dispatch = dispatch.chain(file_dispatch);
        }
    }

    if let Err(e) = dispatch.apply() {
        eprintln!("failed to initialise logging: {e}");
    }
}
