//! Stage 107's accepted work for the Laboratory's Design reconciliation bench
//! (`driver::panel::reconcile`), made and changed in a throwaway Cell: a Cell of its own in a
//! fresh temporary directory, with its own engine and signers. The running Cell is never opened
//! for writing and its signer is never touched. [`PREPARE`] makes there, with the engine's own
//! actions and in the way `practice_fixture::transfer` prepares a lesson's Transfer: a supplier
//! and a site lead, each a Person with a signing key of its own; a Transfer from the supplier of
//! two promises of beam pieces (2 and 3), which the site lead accepted and both agreed; both
//! occurrences activated and claimed (delivery by the supplier, receipt by the site lead).
//! [`SUBMIT`] sends the reviewed cancellation through the Transfer's own operation
//! (`Requirement::submit`, a `propose-transfer-cancellation`), submits it again with the same
//! retry identity, has both parties agree to the changed terms and the site lead apply the
//! cancellation, and reads back the occurrences and every signed revision of the Transfer.
//!
//! The throwaway Cell's directory is deleted when the flow is over (after a submission), when a
//! new preparation replaces it, and when the Laboratory closes ([`CLOSE`]). Its name in the
//! system temp folder is `lince-reconcile-<pid>-…`, the program's process id in it: a
//! preparation, and the Laboratory once when it opens ([`SWEEP`]), remove the leftovers of a
//! program that ended without closing its Laboratory (a process that is gone) and of this one,
//! but never the throwaway Cell a bench of this program holds open, nor another running
//! program's.
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use engine::Engine;
use engine::actions::{
    Action, TransferOccurrenceClaimRole, TransferPromiseInput, TransferReservePoint,
    TransferSatiation, TransferVisibility,
};
use engine::design_reconciliation::Requirement;
use engine::trust::Signer;
use nucleus::RecordKind;
use nucleus::transfer::{AgreementType, OpenPromiseReusePolicy};

use super::runs::Outcome;
use crate::bus::{MutationId, Reply};
use crate::driver::panel::reconcile::{CLOSE, PREPARE, Prepared, SUBMIT, SWEEP, Submitted};

const PIECES: [u32; 2] = [2, 3];

#[derive(Clone)]
struct Party {
    uid: String,
    name: &'static str,
    signer: Signer,
}

struct Fixture {
    transfer: String,
    supplier: Party,
    site: Party,
}

/// The throwaway Cell: its engine, the accepted work made in it, and its directory (deleted
/// last).
struct Throwaway {
    engine: Engine,
    fixture: Fixture,
    dir: tempfile::TempDir,
}

/// The throwaway Cell prepared last, until the flow is over or the Laboratory closes.
static THROWAWAY: LazyLock<Mutex<Option<Throwaway>>> = LazyLock::new(Default::default);

fn take() -> Result<Option<Throwaway>, Arc<str>> {
    Ok(THROWAWAY
        .lock()
        .map_err(|_| text("The throwaway Cell is unavailable."))?
        .take())
}

/// Closes the throwaway Cell's database and deletes its directory.
async fn discard(t: Throwaway) {
    let Throwaway { engine, dir, .. } = t;
    close_cell(engine, dir).await;
}

async fn close_cell(engine: Engine, dir: tempfile::TempDir) {
    engine.store.pool.close().await;
    drop(engine);
    let _ = dir.close();
}

/// The name every throwaway Cell's directory begins with, followed by the process id and `-`.
const PREFIX: &str = "lince-reconcile-";

/// The directories of the temp folder `root` that a sweep removes: named after [`PREFIX`] with
/// a process id, not `keep`, and of this process (`own`) or of a process that is gone.
fn stale(root: &Path, own: u32, keep: Option<&Path>, alive: impl Fn(u32) -> bool) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let name = e.file_name();
            let (pid, rest) = name.to_str()?.strip_prefix(PREFIX)?.split_once('-')?;
            let pid: u32 = pid.parse().ok()?;
            let path = e.path();
            (!rest.is_empty() && keep != Some(path.as_path()) && (pid == own || !alive(pid)))
                .then_some(path)
        })
        .collect()
}

/// Whether process `pid` still runs. Where that cannot be told (no `/proc`), every other process
/// counts as running, so only this program's own leftovers go.
fn alive(pid: u32) -> bool {
    !Path::new("/proc/self").exists() || Path::new(&format!("/proc/{pid}")).exists()
}

/// Removes the leftover throwaway Cells of the system temp folder (see [`stale`]), keeping the
/// one a bench of this program holds open.
fn sweep() {
    let keep = THROWAWAY
        .lock()
        .ok()
        .and_then(|t| t.as_ref().map(|t| t.dir.path().to_path_buf()));
    for dir in stale(
        &std::env::temp_dir(),
        std::process::id(),
        keep.as_deref(),
        alive,
    ) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A new Cell in a fresh temporary directory, with a local Organ of its own.
async fn throwaway() -> Result<(Engine, tempfile::TempDir), Arc<str>> {
    let dir = tempfile::Builder::new()
        .prefix(&format!("{PREFIX}{}-", std::process::id()))
        .tempdir()
        .map_err(text)?;
    let engine = Engine::open(&format!(
        "sqlite://{}",
        dir.path().join("cell.db").display()
    ))
    .await
    .map_err(text)?;
    store::organs::ensure_local(&engine.store.pool, "http://reconcile.laboratory.invalid")
        .await
        .map_err(text)?;
    Ok((engine, dir))
}

fn text<E: std::fmt::Display>(e: E) -> Arc<str> {
    Arc::from(e.to_string())
}

async fn signed(
    engine: &Engine,
    party: &Party,
    action: Action,
) -> Result<Option<String>, Arc<str>> {
    engine
        .set_signer(party.signer.clone())
        .await
        .map_err(text)?;
    Ok(engine.act(action, None).await.map_err(text)?.created)
}

async fn revision(engine: &Engine, transfer: &str) -> Result<u64, Arc<str>> {
    let row = store::transfers::get(&engine.store.pool, transfer)
        .await
        .map_err(text)?
        .ok_or_else(|| text("The Transfer is missing."))?;
    u64::try_from(row.revision).map_err(text)
}

async fn person(engine: &Engine, name: &'static str) -> Result<Party, Arc<str>> {
    let uid = engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Person,
                head: name.into(),
                body: String::new(),
                quantity: 1.0,
            },
            None,
        )
        .await
        .map_err(text)?
        .created
        .ok_or_else(|| text("The Person was not made."))?;
    Ok(Party {
        signer: Signer::generate(&uid, &format!("laboratory:reconcile:{uid}")),
        uid,
        name,
    })
}

async fn agree(engine: &Engine, transfer: &str, at: u64, party: &Party) -> Result<(), Arc<str>> {
    for level in [1, 2] {
        signed(
            engine,
            party,
            Action::SetTransferAgreementLevel {
                transfer: transfer.into(),
                expected_revision: at,
                request_id: nucleus::new_uid("reconcile-agree"),
                person: Some(party.uid.clone()),
                level,
            },
        )
        .await?;
    }
    Ok(())
}

async fn build(engine: &Engine) -> Result<(Fixture, Prepared), Arc<str>> {
    let supplier = person(engine, "Beam supplier").await?;
    let site = person(engine, "Site lead").await?;
    let stock = engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "Beam B2 pieces".into(),
                body: String::new(),
                quantity: 10.0,
            },
            None,
        )
        .await
        .map_err(text)?
        .created
        .ok_or_else(|| text("The stock was not made."))?;
    let promises: Vec<String> = PIECES.iter().map(|_| nucleus::new_uid("p")).collect();
    let inputs = promises
        .iter()
        .zip(PIECES)
        .map(|(uid, pieces)| TransferPromiseInput {
            item: None,
            uid: Some(uid.clone()),
            record: stock.clone(),
            party: Some(supplier.uid.clone()),
            open: false,
            delta: -f64::from(pieces),
            unit: None,
            window_start: None,
            window_end: None,
            place: None,
            condition: None,
            reserve_from: Some(TransferReservePoint::Inherit),
            reuse_policy: OpenPromiseReusePolicy::Duplicate,
            withdrawn: false,
        })
        .collect();
    let transfer = signed(
        engine,
        &supplier,
        Action::CreateTransferDraft {
            public_history: None,
            request_id: nucleus::new_uid("reconcile-draft"),
            creator: Some(supplier.uid.clone()),
            slug: None,
            head: "Beam B2 pieces for the site".into(),
            agreement: AgreementType::Full,
            agreement_pct: None,
            satiation: TransferSatiation::None,
            parent: None,
            source: None,
            visibility: TransferVisibility::Hidden,
            max_proximity: None,
            reserve_default: TransferReservePoint::Agreed,
            require_confirmation: true,
            default_place: None,
            invitees: vec![site.uid.clone()],
            promises: inputs,
            dependencies: Vec::new(),
        },
    )
    .await?
    .ok_or_else(|| text("The Transfer was not made."))?;
    let invitation = store::transfers::invitations_for_transfer(&engine.store.pool, &transfer)
        .await
        .map_err(text)?
        .into_iter()
        .find(|invitation| invitation.addressed_person_uid == site.uid)
        .ok_or_else(|| text("The site lead's invitation is missing."))?;
    let at = revision(engine, &transfer).await?;
    signed(
        engine,
        &site,
        Action::AcceptTransferInvitation {
            invitation: invitation.uid,
            expected_revision: at,
            request_id: nucleus::new_uid("reconcile-accept"),
            transfer: Some(transfer.clone()),
            person: Some(site.uid.clone()),
        },
    )
    .await?;
    let at = revision(engine, &transfer).await?;
    agree(engine, &transfer, at, &supplier).await?;
    agree(engine, &transfer, at, &site).await?;
    let mut occurrences = Vec::new();
    for (promise, pieces) in promises.iter().zip(PIECES) {
        let occurrence = signed(
            engine,
            &supplier,
            Action::ActivateTransferOccurrence {
                original_authorities: Vec::new(),
                transfer: transfer.clone(),
                promise: promise.clone(),
                expected_revision: at,
                request_id: nucleus::new_uid("reconcile-activate"),
                person: Some(supplier.uid.clone()),
            },
        )
        .await?
        .ok_or_else(|| text("The occurrence was not activated."))?;
        for (party, role) in [
            (&supplier, TransferOccurrenceClaimRole::Delivery),
            (&site, TransferOccurrenceClaimRole::Receipt),
        ] {
            signed(
                engine,
                party,
                Action::SetTransferOccurrenceClaim {
                    occurrence: occurrence.clone(),
                    request_id: nucleus::new_uid("reconcile-claim"),
                    person: Some(party.uid.clone()),
                    role,
                    claimed: true,
                },
            )
            .await?;
        }
        occurrences.push((occurrence, pieces));
    }
    let prepared = Prepared {
        transfer: transfer.clone(),
        revision: revision(engine, &transfer).await?,
        occurrences,
        supplier: supplier.uid.clone(),
    };
    Ok((
        Fixture {
            transfer,
            supplier,
            site,
        },
        prepared,
    ))
}

async fn prepare() -> Outcome {
    if let Some(old) = take()? {
        discard(old).await;
    }
    sweep();
    let (engine, dir) = throwaway().await?;
    let (fixture, prepared) = match build(&engine).await {
        Ok(built) => built,
        Err(e) => {
            close_cell(engine, dir).await;
            return Err(e);
        }
    };
    *THROWAWAY
        .lock()
        .map_err(|_| text("The throwaway Cell is unavailable."))? = Some(Throwaway {
        engine,
        fixture,
        dir,
    });
    Ok(Some(Reply::new(prepared)))
}

async fn change(
    engine: &Engine,
    f: &Fixture,
    requirement: &Requirement,
    occurrence: &str,
) -> Result<Vec<String>, Arc<str>> {
    let mut lines = Vec::new();
    let proposed_at = revision(engine, &f.transfer).await?;
    engine
        .set_signer(f.supplier.signer.clone())
        .await
        .map_err(text)?;
    let cancellation = requirement
        .submit(
            engine,
            occurrence,
            f.supplier.uid.clone(),
            chrono::Utc::now(),
        )
        .await
        .map_err(text)?
        .created
        .ok_or_else(|| text("The cancellation was not proposed."))?;
    lines.push(format!(
        "Proposed the cancellation of {occurrence} at Transfer revision {proposed_at}: {cancellation}"
    ));
    let action = requirement
        .proposed_action(occurrence, &f.supplier.uid)
        .map_err(text)?;
    let again = signed(engine, &f.supplier, action).await?;
    lines.push(if again.as_deref() == Some(cancellation.as_str()) {
        "Submitted again with the same retry identity: the same cancellation, accepted once".into()
    } else {
        format!("Submitted again: another cancellation {again:?}")
    });
    let at = revision(engine, &f.transfer).await?;
    agree(engine, &f.transfer, at, &f.supplier).await?;
    agree(engine, &f.transfer, at, &f.site).await?;
    signed(
        engine,
        &f.site,
        Action::ApplyTransferCancellation {
            transfer: f.transfer.clone(),
            cancellation: cancellation.clone(),
            expected_revision: at,
            request_id: nucleus::new_uid("reconcile-apply"),
            person: Some(f.site.uid.clone()),
        },
    )
    .await?;
    lines.push(format!(
        "Both parties agreed at revision {at}, and {} applied the cancellation",
        f.site.name
    ));
    for peg in &requirement.supply {
        let progress =
            store::transfers::occurrence_settlement_progress(&engine.store.pool, &peg.occurrence)
                .await
                .map_err(text)?;
        lines.push(match progress {
            Some(p) => format!(
                "{} · {:.0} pieces committed · {:.0} cancelled · {:.0} remaining",
                peg.occurrence,
                p.canonical_quantity.abs(),
                p.cancelled_quantity.abs(),
                p.remaining_quantity.abs()
            ),
            None => format!(
                "{} · {} pieces committed · nothing cancelled",
                peg.occurrence, peg.remaining_pieces
            ),
        });
    }
    let last = revision(engine, &f.transfer).await?;
    let (mut facts, mut verified) = (0, 0);
    for r in 1..=last {
        let Some(fact) = store::transfers::revision_fact(&engine.store.pool, &f.transfer, r)
            .await
            .map_err(text)?
        else {
            continue;
        };
        let action = fact
            .payload
            .as_deref()
            .and_then(|p| serde_json::from_str::<serde_json::Value>(p).ok())
            .and_then(|v| v.get("action").and_then(|a| a.as_str()).map(str::to_owned))
            .unwrap_or_else(|| "revision".into());
        let by = match fact.actor_uid.as_deref() {
            Some(uid) if uid == f.supplier.uid => f.supplier.name.to_owned(),
            Some(uid) if uid == f.site.uid => f.site.name.to_owned(),
            Some(uid) => uid.to_owned(),
            None => "nobody".into(),
        };
        let ok = engine::trust::verify_fact(&engine.store, &fact)
            .await
            .map_err(text)?;
        facts += 1;
        if ok {
            verified += 1;
        }
        lines.push(format!(
            "Revision {r} · {action} · signed by {by} · signature {}",
            if ok { "verified" } else { "not verified" }
        ));
    }
    lines.push(if verified == facts {
        format!(
            "Audit trail of {}: {facts} signed revisions, every signature verified",
            f.transfer
        )
    } else {
        format!(
            "Audit trail of {}: {facts} signed revisions, {verified} verified",
            f.transfer
        )
    });
    Ok(lines)
}

async fn submit(body: String) -> Outcome {
    let value: serde_json::Value = serde_json::from_str(&body).map_err(text)?;
    let requirement: Requirement =
        serde_json::from_value(value["requirement"].clone()).map_err(text)?;
    let occurrence = value["occurrence"]
        .as_str()
        .ok_or_else(|| text("No occurrence was named."))?
        .to_owned();
    let t = take()?.ok_or_else(|| text("Prepare the accepted work first."))?;
    if requirement
        .supply
        .iter()
        .any(|p| p.transfer != t.fixture.transfer)
    {
        discard(t).await;
        return Err(text(
            "The pegs name another Transfer than the one prepared.",
        ));
    }
    let changed = change(&t.engine, &t.fixture, &requirement, &occurrence).await;
    discard(t).await;
    let mut lines = changed?;
    lines.push("The throwaway Cell is deleted; the running Cell was not changed.".into());
    Ok(Some(Reply::new(Submitted(lines))))
}

/// The Laboratory opened: leftover throwaway Cells go ([`sweep`]).
async fn swept() -> Outcome {
    sweep();
    Ok(None)
}

/// The Laboratory closed: the throwaway Cell, if any, goes.
async fn close() -> Outcome {
    if let Some(t) = take()? {
        discard(t).await;
    }
    Ok(None)
}

impl super::Adapter {
    /// The Design reconciliation bench's runs in its throwaway Cell ([`PREPARE`], [`SUBMIT`],
    /// [`CLOSE`], [`SWEEP`]). `false`: another run.
    pub(super) fn reconcile_run(&mut self, id: MutationId, spec: &str) -> bool {
        if spec == PREPARE {
            self.runs.start(id, false, move |_ctx| Box::pin(prepare()));
            return true;
        }
        if spec == CLOSE {
            self.runs.start(id, false, move |_ctx| Box::pin(close()));
            return true;
        }
        if spec == SWEEP {
            self.runs.start(id, false, move |_ctx| Box::pin(swept()));
            return true;
        }
        let Some(body) = spec.strip_prefix(SUBMIT) else {
            return false;
        };
        let body = body.to_owned();
        self.runs
            .start(id, false, move |_ctx| Box::pin(submit(body)));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sweep_takes_leftovers_of_gone_processes_and_of_this_one_but_no_open_cell() {
        let root = tempfile::tempdir().expect("a temp folder");
        let made = |name: &str| {
            let path = root.path().join(name);
            std::fs::create_dir(&path).expect("a directory");
            path
        };
        let gone = made("lince-reconcile-11-aaaa");
        let running = made("lince-reconcile-7-bbbb");
        let own_left = made("lince-reconcile-42-cccc");
        let own_open = made("lince-reconcile-42-dddd");
        made("lince-other-11-eeee");
        made("lince-reconcile-x-ffff");
        made("lince-reconcile-11-");
        std::fs::write(root.path().join("lince-reconcile-11-file"), b"").expect("a file");
        let mut swept = stale(root.path(), 42, Some(own_open.as_path()), |pid| pid == 7);
        swept.sort();
        let mut expected = vec![gone, own_left];
        expected.sort();
        assert_eq!(swept, expected);
        assert!(!swept.contains(&running));
    }
}
