//! `krui` CLI binary entrypoint (`krui serve --panel --watch <file.htmlx>`).

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

use std::process::ExitCode;

fn main() -> ExitCode {
    let args = match krui_cli::args::parse_serve_args(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(err) = krui_cli::panel_studio::run_panel_studio_loop(&args) {
        eprintln!("[krui serve] error: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
