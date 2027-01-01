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
    let cmd = match krui_cli::args::parse_cli_command(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::FAILURE;
        }
    };
    match cmd {
        krui_cli::args::CliCommand::Serve(args) => {
            if let Err(err) = krui_cli::panel_studio::run_panel_studio_loop(&args) {
                eprintln!("[krui serve] error: {err}");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        krui_cli::args::CliCommand::Lsp => match krui_cli::lsp_server::run_lsp_stdio() {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(err) => {
                eprintln!("[krui lsp] error: {err}");
                ExitCode::FAILURE
            }
        },
    }
}
