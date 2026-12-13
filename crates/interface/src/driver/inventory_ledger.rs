//! The Laboratory's inventory ledger (Workspace stage 104): a delivery tracked through the
//! authoritative lot ledger of the store (`store::inventory`, `nucleus::inventory`), on a scratch
//! SQLite file and two in-memory stores that go with the run.
//!
//! A supplier lot of 100 kg of grain is received with its price. Two reservations of 61 kg race
//! on it: one is accepted, the other refused for want of balance. The accepted 61 kg are milled at
//! a yield of 4/5: the batch gets 49 kg and the loss 12 kg, the indivisible kilogram awarded by
//! largest remainder through a rounding posting of its own. 20 kg of the batch are reserved, 7 kg
//! delivered and the delivery retried: the retry is the same revision and 13 kg stay reserved.
//! Every revision's postings sum to zero, and the batch traces back to its supplier lot. Then a
//! Cell offline: the host grants it 5 of 9 kg, it reserves 4 kg from its allotment while
//! disconnected, a further 2 kg are refused there, and on reconnecting (twice) the host accepts
//! the queued reservation once, leaving 1 kg of the Cell's share.

pub(crate) mod live;

use ::store::inventory::{self, offline};
use ::store::{Store, sqlx};
use nucleus::inventory::{Bucket, Lot, LotPrice, Movement, Operation};

/// The panel's button.
pub const TITLE: &str = "Inventory ledger";
/// The status while the run is under way.
pub const WORKING: &str = "Inventory ledger: posting the delivery's movements…";
/// The status when the run's thread could not start.
pub const NO_THREAD: &str = "Inventory ledger: the run could not start.";

const OWNER: &str = "co-op";
const HOST: &str = "host";
const ORDER: &str = "order-1";

fn lot(name: &str) -> Lot {
    Lot {
        resource: "grain".into(),
        unit: "kg".into(),
        scale: 0,
        lot: name.into(),
        location: "mill".into(),
        owner: OWNER.into(),
        custodian: "miller".into(),
    }
}

fn op(request: &str, stock: &Lot, quantity: u64, movement: Movement, day: i64) -> Operation {
    Operation {
        request: request.into(),
        evidence: format!("evidence-{request}"),
        effective_at: day,
        stock: stock.clone(),
        quantity,
        movement,
    }
}

fn reserve(request: &str, stock: &Lot, quantity: u64, cell: Option<&str>) -> Operation {
    op(
        request,
        stock,
        quantity,
        Movement::Reserve {
            order: ORDER.into(),
            from_cell: cell.map(str::to_owned),
        },
        2,
    )
}

/// The run: the status line and the lines under it. Blocks its thread (call it off the Content
/// thread).
pub fn showcase() -> (String, Vec<String>) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => return (format!("{TITLE}: {e}"), Vec::new()),
    };
    let mut lines = Vec::new();
    match runtime.block_on(run(&mut lines)) {
        Ok(status) => (status, lines),
        Err(e) => (format!("{TITLE}: {e}"), lines),
    }
}

async fn balance(s: &Store, stock: &Lot, bucket: Bucket) -> Result<i128, String> {
    inventory::balance(&s.pool, stock, &bucket)
        .await
        .map_err(|e| e.to_string())
}

async fn run(lines: &mut Vec<String>) -> Result<String, String> {
    let e = |e: ::store::StoreError| e.to_string();
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let url = format!("sqlite://{}", dir.path().join("inventory.sqlite").display());
    let s = Store::open(&url).await.map_err(e)?;
    let raw = lot("supplier-17");
    let output = lot("batch");

    // The supplier receipt.
    let receipt = op(
        "receipt",
        &raw,
        100,
        Movement::Receive {
            price: Some(LotPrice {
                currency: "BRL".into(),
                currency_scale: 2,
                minor_cost: 500,
                per_minor_units: 1,
            }),
        },
        1,
    );
    let r = inventory::accept(&s.pool, OWNER, HOST, &receipt, 1)
        .await
        .map_err(e)?;
    lines.push(format!(
        "Received 100 kg of grain, lot supplier-17 at 5.00 BRL/kg · revision {}",
        r.revision
    ));

    // Two reservations race on the same stock.
    let (a, b) = (reserve("a", &raw, 61, None), reserve("b", &raw, 61, None));
    let (ra, rb) = tokio::join!(
        inventory::accept(&s.pool, OWNER, HOST, &a, 2),
        inventory::accept(&s.pool, OWNER, HOST, &b, 2)
    );
    let refusal = match (&ra, &rb) {
        (Ok(_), Err(why)) | (Err(why), Ok(_)) => why.to_string(),
        (Ok(_), Ok(_)) => return Err("both racing reservations were accepted".into()),
        (Err(x), Err(_)) => return Err(format!("both racing reservations failed: {x}")),
    };
    let (available, reserved) = (
        balance(&s, &raw, Bucket::Available).await?,
        balance(&s, &raw, Bucket::Reserved(ORDER.into())).await?,
    );
    lines.push(format!(
        "Two reservations of 61 kg raced: 1 accepted, 1 refused ({refusal}) · available {available} kg · reserved {reserved} kg"
    ));

    // Milled at a yield of 4/5.
    let mill = op(
        "mill",
        &raw,
        61,
        Movement::Produce {
            order: ORDER.into(),
            output_lot: "batch".into(),
            yield_num: 4,
            yield_den: 5,
        },
        3,
    );
    let rounding: Vec<i128> = mill
        .postings()?
        .iter()
        .filter(|p| p.bucket == Bucket::Rounding)
        .map(|p| p.delta)
        .collect();
    let r = inventory::accept(&s.pool, OWNER, HOST, &mill, 3)
        .await
        .map_err(e)?;
    let (batch, loss, rounded) = (
        balance(&s, &output, Bucket::Available).await?,
        balance(&s, &raw, Bucket::Loss).await?,
        balance(&s, &raw, Bucket::Rounding).await?,
    );
    lines.push(format!(
        "Milled 61 kg at yield 4/5 · revision {} · batch {batch} kg · loss {loss} kg · rounding postings {} · rounding balance {rounded} kg",
        r.revision,
        rounding
            .iter()
            .map(|d| format!("{d:+}"))
            .collect::<Vec<_>>()
            .join(" and ")
    ));

    // A partial delivery, retried.
    inventory::accept(
        &s.pool,
        OWNER,
        HOST,
        &reserve("reserve-batch", &output, 20, None),
        4,
    )
    .await
    .map_err(e)?;
    let deliver = op(
        "delivery",
        &output,
        7,
        Movement::Deliver {
            order: ORDER.into(),
        },
        5,
    );
    let first = inventory::accept(&s.pool, OWNER, HOST, &deliver, 5)
        .await
        .map_err(e)?;
    // A delivery receipt must survive loss of the original connection and pool.
    // Reopen this scratch ledger before retrying the same request.
    s.pool.close().await;
    drop(s);
    let s = Store::open(&url).await.map_err(e)?;
    let retry = inventory::accept(&s.pool, OWNER, HOST, &deliver, 6)
        .await
        .map_err(e)?;
    if first.replay || !retry.replay || retry.revision != first.revision {
        return Err("The delivery did not recover its original receipt.".into());
    }
    lines.push(format!(
        "Reopened the ledger · recovered delivery receipt at revision {}",
        retry.revision
    ));
    let (still, fulfilled) = (
        balance(&s, &output, Bucket::Reserved(ORDER.into())).await?,
        balance(&s, &output, Bucket::Fulfilled(ORDER.into())).await?,
    );
    lines.push(format!(
        "Delivered 7 of 20 kg reserved from the batch · revision {} · retried: {} of revision {} · reserved {still} kg · fulfilled {fulfilled} kg",
        first.revision,
        if retry.replay { "a replay" } else { "a new posting" },
        retry.revision
    ));

    // Conservation over the authoritative ledger.
    let (revisions, unbalanced): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(net != 0), 0) FROM (SELECT SUM(delta) AS net FROM inventory_posting GROUP BY revision)",
    )
    .fetch_one(&s.pool)
    .await
    .map_err(|e| e.to_string())?;
    lines.push(format!(
        "Conservation · {revisions} revisions · {unbalanced} whose postings do not sum to zero"
    ));
    let lineage = inventory::origins(&s.pool, OWNER, "grain", "batch")
        .await
        .map_err(e)?;
    let trace: Vec<String> = lineage
        .iter()
        .map(|o| match o.price.as_ref().and_then(|p| p.value(100)) {
            Some((n, d)) => {
                let cents = n / u128::from(d);
                format!(
                    "{} ({}, 100 kg cost {}.{:02} BRL)",
                    o.lot,
                    o.evidence,
                    cents / 100,
                    cents % 100
                )
            }
            None => format!("{} ({})", o.lot, o.evidence),
        })
        .collect();
    lines.push(format!("Origins of the batch · {}", trace.join(" ← ")));

    // A Cell reserves offline from its allotment and reconnects.
    let host = Store::open_memory().await.map_err(e)?;
    let cell = Store::open_memory().await.map_err(e)?;
    let stock = lot("field-stock");
    inventory::accept(
        &host.pool,
        OWNER,
        HOST,
        &op("stock", &stock, 9, Movement::Receive { price: None }, 1),
        1,
    )
    .await
    .map_err(e)?;
    let grant = op(
        "grant",
        &stock,
        5,
        Movement::Grant {
            cell: "field".into(),
        },
        2,
    );
    inventory::accept(&host.pool, OWNER, HOST, &grant, 2)
        .await
        .map_err(e)?;
    offline::install(&cell.pool, "field", &grant)
        .await
        .map_err(e)?;
    let request = reserve("field-request", &stock, 4, Some("field"));
    offline::reserve(&cell.pool, "field", "grant", &request)
        .await
        .map_err(e)?;
    let excess = match offline::reserve(
        &cell.pool,
        "field",
        "grant",
        &reserve("excess", &stock, 2, Some("field")),
    )
    .await
    {
        Ok(()) => return Err("the Cell reserved past its allotment".into()),
        Err(why) => why.to_string(),
    };
    lines.push(format!(
        "Offline Cell field · granted 5 of 9 kg · reserved 4 kg offline · 2 kg more refused ({excess})"
    ));
    let mut replays = Vec::new();
    for learned in [3, 4] {
        let queue = offline::pending(&cell.pool, OWNER, 10).await.map_err(e)?;
        for queued in &queue {
            let r = inventory::accept(&host.pool, OWNER, "field", queued, learned)
                .await
                .map_err(e)?;
            replays.push(if r.replay { "replayed" } else { "accepted" });
        }
        // The acknowledgement is lost the first time: the Cell reconnects and sends it again.
        if learned == 4 {
            for queued in &queue {
                offline::acknowledge(&cell.pool, queued).await.map_err(e)?;
            }
        }
    }
    let left = balance(&host, &stock, Bucket::Allotted("field".into())).await?;
    let reserved = balance(&host, &stock, Bucket::Reserved(ORDER.into())).await?;
    let pending = offline::pending(&cell.pool, OWNER, 10)
        .await
        .map_err(e)?
        .len();
    lines.push(format!(
        "Reconnected twice · the queued reservation {} · reserved {reserved} kg · the Cell's share {left} kg left · {pending} pending",
        replays.join(" then ")
    ));
    Ok(format!(
        "{TITLE}: one of two racing reservations accepted; yield 4/5 gave {batch} kg and {loss} kg of loss with its rounding posting; the retried delivery counted once; the offline reservation kept inside its share; {unbalanced} unbalanced revisions"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopening_preserves_the_delivery_and_its_receipt() {
        let (status, lines) = showcase();
        assert!(
            lines.iter().any(|line| {
                line == "Reopened the ledger · recovered delivery receipt at revision 5"
            }),
            "{status} {lines:?}"
        );
        assert!(lines.iter().any(|line| {
            line.ends_with("a replay of revision 5 · reserved 13 kg · fulfilled 7 kg")
        }));
        assert!(status.ends_with("0 unbalanced revisions"));
    }
}
