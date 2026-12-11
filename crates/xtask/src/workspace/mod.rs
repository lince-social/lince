// non-lean-yet

use std::{ffi::OsString, path::Path};

use crate::Result;

mod acceptance;
mod character;
mod fixtures;
mod geometry;
mod paths;
mod replay;
mod validate;

#[cfg(test)]
mod tests;

pub(super) fn dispatch(root: &Path, caller: &Path, args: &[OsString]) -> Result<()> {
    match args.first().and_then(|value| value.to_str()) {
        Some("prepare") if args.len() == 2 => {
            let output = caller.join(&args[1]);
            fixtures::create(root, &output)?;
            let report = validate::check(&output)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
            );
            Ok(())
        }
        Some("check") if args.len() == 2 => {
            let report = validate::check(&caller.join(&args[1]))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
            );
            Ok(())
        }
        Some("showcase") if args.len() >= 2 => {
            replay::showcase(root, &caller.join(&args[1]), &args[2..])
        }
        Some("baseline") if args.len() >= 2 => {
            replay::baseline(root, &caller.join(&args[1]), &args[2..])
        }
        Some("acceptance") if args.len() == 2 => acceptance::run(root, &caller.join(&args[1])),
        Some("paths") if args.len() <= 2 => {
            let plan = args
                .get(1)
                .map_or_else(|| root.join(paths::PLAN), |plan| caller.join(plan));
            paths::run(root, &plan)
        }
        None | Some("help" | "--help" | "-h") if args.len() <= 1 => {
            println!("cargo xtask workspace prepare <new-fixture-directory>");
            println!("cargo xtask workspace check <fixture-directory>");
            println!("cargo xtask workspace showcase <new-output-directory> [drive options]");
            println!(
                "cargo xtask workspace baseline <new-output-directory> [--profile release|fast] [--host headless|nested] [--seconds N] [--scales 1,10,100]"
            );
            println!("cargo xtask workspace acceptance <matrix.json>");
            println!("cargo xtask workspace paths [plan-file-or-directory]");
            println!("Prepares and checks the workspace fixture dataset.");
            println!("Paths: every code path the plan's Records name exists in the tree.");
            Ok(())
        }
        _ => Err("Use cargo xtask workspace help".into()),
    }
}
