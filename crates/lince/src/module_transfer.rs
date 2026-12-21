//! Offline owner commands run before the normal Store opener. Keep working
//! after either computer lost power, including when no window can open.
use super::arg_value;
use cell::module_transfer as exchange;
use std::{
    io,
    path::{Path, PathBuf},
};

pub async fn dispatch(args: &[String], root: &Path) -> io::Result<()> {
    let need = |key: &str| {
        arg_value(args, key)
            .filter(|v| !v.is_empty() && !v.starts_with("--"))
            .ok_or_else(|| io::Error::other(format!("Specify {key}")))
    };
    let verb = need("--module-transfer")?;
    if verb == "status" {
        println!("{}", exchange::status(root)?);
        println!(
            "Keep --directory <source> and --exchange-with <destination> in the same order throughout the move. Use prepare --proposal <JSON>, then retire or cancel with --transfer-id <id>. Before retirement only, cancel --destination-offline works with disconnected media. Power off before moving hardware. On the replacement mount both directories, keep the same transfer ID and use restore --powered-off, then activate. To return before activation use return --proposal <JSON>. After activation use return with the accepted transfer ID and the latest writer as source to capture a fresh save."
        );
        return Ok(());
    }
    if verb == "cancel" && super::has_arg(args, "--destination-offline") {
        let _from = utils::instance::claim_headless(root)?;
        exchange::cancel_disconnected(root, &need("--transfer-id")?)?;
        println!(
            "Copy cancelled. The source is writable and the disconnected destination cannot accept."
        );
        return Ok(());
    }
    let target = PathBuf::from(need("--exchange-with")?);
    if !target.is_dir() || !root.is_dir() {
        return Err(io::Error::other(
            "Mount both Cell directories before this operation",
        ));
    }
    let _from = utils::instance::claim_headless(root)?;
    let _to = utils::instance::claim_headless(&target)?;
    if verb == "prepare" {
        let bytes = std::fs::read(need("--proposal")?)?;
        let proposal = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        let id = exchange::prepare(
            root,
            exchange::Request {
                destination: target,
                proposal,
            },
        )
        .await?;
        println!("Verified transfer {id}. Both Cells are read-only.");
        return Ok(());
    }
    let id = need("--transfer-id")?;
    let port = arg_value(args, "--port-label");
    let label = arg_value(args, "--physical-id");
    if port.is_some() != label.is_some() {
        return Err(io::Error::other(
            "Supply both --port-label and --physical-id when reading a physical label",
        ));
    }
    match verb.as_str() {
        "return" => {
            let proposal = serde_json::from_slice(&std::fs::read(need("--proposal")?)?)
                .map_err(io::Error::other)?;
            println!(
                "{}",
                exchange::plan_return(root, &target, &id, proposal).await?
            );
        }
        "restore" => {
            let review = exchange::restore(
                root,
                &target,
                &id,
                super::has_arg(args, "--powered-off"),
                port.as_deref().zip(label.as_deref()),
            )
            .await?;
            println!("{}", review.report()?);
            println!(
                "To grant the reviewed writer use activate with --review <digest> --authorize-writer --calibration <JSON file>. Supply an array of measurements, each with identity, quantity, unit, expected, measured and tolerance. Repeat physical label options on activation."
            );
        }
        "activate" => {
            let checks = serde_json::from_slice(&std::fs::read(need("--calibration")?)?)
                .map_err(io::Error::other)?;
            let approval = exchange::Approval {
                review: need("--review")?,
                checks,
                authorize_writer: super::has_arg(args, "--authorize-writer"),
            };
            let writer = exchange::activate(
                root,
                &target,
                &id,
                approval,
                port.as_deref().zip(label.as_deref()),
            )
            .await?;
            println!(
                "Granted generation {} to {}. Open that directory. Re-enroll devices and grant access separately.",
                writer.generation.0, writer.endpoint
            );
        }
        "retire" => {
            exchange::retire(root, &target, &id).await?;
            println!(
                "Writer retired for {id}. Power off before physical exchange. Keep both copies read-only until restore."
            );
        }
        "cancel" => {
            exchange::cancel(root, &target, &id)?;
            println!("Transfer {id} cancelled. Resume the original Cell.");
        }
        _ => {
            return Err(io::Error::other(
                "Use module-transfer status, prepare, retire, restore, activate, return or cancel",
            ));
        }
    }
    Ok(())
}
