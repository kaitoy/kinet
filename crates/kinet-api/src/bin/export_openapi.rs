use std::fs;
use std::path::PathBuf;

use anyhow::Context;
use kinet_api::openapi::openapi_json_pretty;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let output_path = parse_output_arg(&args)?;

    let spec = openapi_json_pretty().context("failed to serialize OpenAPI 3.1 document")?;

    match output_path {
        Some(path) => {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent).with_context(|| {
                        format!("failed to create parent directory {}", parent.display())
                    })?;
                }
            }
            fs::write(&path, spec)
                .with_context(|| format!("failed to write OpenAPI spec to {}", path.display()))?;
            eprintln!("Wrote OpenAPI spec to {}", path.display());
        }
        None => {
            print!("{spec}");
        }
    }

    Ok(())
}

fn parse_output_arg(args: &[String]) -> anyhow::Result<Option<PathBuf>> {
    let mut output: Option<PathBuf> = None;
    let mut i = 1;
    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--output=") {
            output = Some(PathBuf::from(val));
        } else if arg == "--output" || arg == "-o" {
            i += 1;
            let val = args
                .get(i)
                .context("missing path value after --output/-o")?;
            output = Some(PathBuf::from(val));
        } else {
            anyhow::bail!(
                "unexpected argument '{arg}'. Usage: export_openapi [--output <path> | -o <path>]"
            );
        }
        i += 1;
    }
    Ok(output)
}
