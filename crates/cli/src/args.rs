//! Command-line argument parsing for `krui serve --panel`.

use krui_preview::{DeviceFramePreset, PreviewThemeChoice};
use krui_scene::RenderBackendPreference;
use std::path::PathBuf;

/// Parsed options for `krui serve --panel`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServeArgs {
    pub watch_path: PathBuf,
    pub port: u16,
    pub device_frame: Option<DeviceFramePreset>,
    pub theme: PreviewThemeChoice,
    pub backend: RenderBackendPreference,
    pub extra_stylesheets: Vec<PathBuf>,
}

/// Top-level CLI command parsed from `krui` argv.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliCommand {
    Serve(ServeArgs),
    Lsp,
}

/// Parses `std::env::args().skip(1)` into a [`CliCommand`].
pub fn parse_cli_command<I>(args: I) -> Result<CliCommand, String>
where
    I: IntoIterator<Item = String>,
{
    let mut iter = args.into_iter();
    let Some(cmd) = iter.next() else {
        return Err(usage_text().to_string());
    };
    match cmd.as_str() {
        "--help" | "-h" => Err(usage_text().to_string()),
        "lsp" => match iter.next() {
            None => Ok(CliCommand::Lsp),
            Some(flag) if flag == "--help" || flag == "-h" => Err(usage_text().to_string()),
            Some(other) => Err(format!("unknown `lsp` flag `{other}`\n{}", usage_text())),
        },
        "serve" => parse_serve_flags(iter).map(CliCommand::Serve),
        other => Err(format!("unknown subcommand `{other}`\n{}", usage_text())),
    }
}

/// Parses `std::env::args().skip(1)` into [`ServeArgs`].
pub fn parse_serve_args<I>(args: I) -> Result<ServeArgs, String>
where
    I: IntoIterator<Item = String>,
{
    match parse_cli_command(args)? {
        CliCommand::Serve(serve) => Ok(serve),
        CliCommand::Lsp => Err(format!(
            "expected `serve` subcommand, got `lsp`\n{}",
            usage_text()
        )),
    }
}

fn parse_serve_flags<I>(mut iter: I) -> Result<ServeArgs, String>
where
    I: Iterator<Item = String>,
{
    let mut watch_path: Option<PathBuf> = None;
    let mut port: u16 = 0;
    let mut device_frame = None;
    let mut theme = PreviewThemeChoice::Auto;
    let mut backend = RenderBackendPreference::Auto;
    let mut extra_stylesheets = Vec::new();

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--panel" | "--studio" => {}
            "--port" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value after `--port`".to_string())?;
                port = raw
                    .parse::<u16>()
                    .map_err(|_| format!("invalid `--port` value `{raw}`"))?;
            }
            "--watch" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value after `--watch`".to_string())?;
                watch_path = Some(PathBuf::from(raw));
            }
            "--frame" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value after `--frame`".to_string())?;
                device_frame = match raw.trim().to_ascii_lowercase().as_str() {
                    "" | "none" => None,
                    other => Some(
                        DeviceFramePreset::parse(other)
                            .ok_or_else(|| format!("unknown `--frame` preset `{raw}`"))?,
                    ),
                };
            }
            "--theme" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value after `--theme`".to_string())?;
                theme = PreviewThemeChoice::parse(&raw)
                    .ok_or_else(|| format!("unknown `--theme` value `{raw}`"))?;
            }
            "--css" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value after `--css`".to_string())?;
                extra_stylesheets.push(PathBuf::from(raw));
            }
            "--backend" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value after `--backend`".to_string())?;
                backend = match raw.trim().to_ascii_lowercase().as_str() {
                    "auto" => RenderBackendPreference::Auto,
                    "wgpu" | "gpu" => RenderBackendPreference::ForceWgpu,
                    "cpu" | "tiny-skia" | "tinyskia" => RenderBackendPreference::ForceTinySkia,
                    "hybrid" => RenderBackendPreference::Hybrid,
                    _ => return Err(format!("unknown `--backend` value `{raw}`")),
                };
            }
            "--help" | "-h" => return Err(usage_text().to_string()),
            other => return Err(format!("unknown flag `{other}`\n{}", usage_text())),
        }
    }

    let watch_path = watch_path
        .ok_or_else(|| format!("`--watch <file.htmlx>` is required\n{}", usage_text()))?;
    Ok(ServeArgs {
        watch_path,
        port,
        device_frame,
        theme,
        backend,
        extra_stylesheets,
    })
}

fn usage_text() -> &'static str {
    "Usage:\n  krui serve --panel [--studio] [--port <u16>] --watch <file.htmlx> [--frame <preset>] [--theme <slug>] [--css <path>]... [--backend auto|wgpu|cpu|hybrid]\n  krui lsp"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_serve_flags_and_rejects_unknown_options() {
        let parsed = parse_serve_args(
            [
                "serve",
                "--panel",
                "--studio",
                "--port",
                "0",
                "--watch",
                "apps/showcase/src/ui/pages/main_page.htmlx",
                "--frame",
                "iphone-15",
                "--theme",
                "tailwind",
                "--css",
                "styles/brand.css",
                "--backend",
                "cpu",
            ]
            .into_iter()
            .map(String::from),
        )
        .expect("valid args");
        assert_eq!(parsed.port, 0);
        assert_eq!(parsed.device_frame, Some(DeviceFramePreset::Iphone15));
        assert_eq!(parsed.theme, PreviewThemeChoice::Tailwind);
        assert_eq!(parsed.backend, RenderBackendPreference::ForceTinySkia);
        assert_eq!(
            parsed.extra_stylesheets,
            vec![PathBuf::from("styles/brand.css")]
        );
        assert_eq!(parse_cli_command(["lsp".to_string()]), Ok(CliCommand::Lsp));
        assert!(parse_cli_command(["lsp".to_string(), "--bogus".to_string()]).is_err());
        assert!(parse_serve_args(["serve", "--bogus"].into_iter().map(String::from)).is_err());
    }
}
