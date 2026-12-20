//! The old Cell authorizes no service. A cold restart rehearses the
//! recovery, compares the actual machine, and produces a time-bounded review.
//! A later approval must refer to this exact review and machine.
use super::*;
use engine::ailuros::modules::{Inventory, Link};

pub(super) fn boot() -> io::Result<String> {
    let id = fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map_err(|_| invalid("A boot identifier is required to verify the exchange"))?;
    if id.trim().is_empty() {
        return Err(invalid("Unknown boot"));
    }
    Ok(digest(id.trim().as_bytes()))
}
fn uptime() -> io::Result<u64> {
    fs::read_to_string("/proc/uptime")?
        .split_whitespace()
        .next()
        .and_then(|s| s.split('.').next())
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| invalid("No monotonic reboot time"))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub(super) transfer: String,
    plan: String,
    returning: bool,
    pub(super) proof: Verified,
    pub(super) boot: String,
    pub(super) at: u64,
    pub(super) seen: Inventory,
    pub(super) identity: String,
    pub(super) matched: bool,
    pub(super) discrepancies: Vec<String>,
}
impl Review {
    pub fn token(&self) -> io::Result<String> {
        Ok(digest(&json(self)?))
    }
    pub fn report(&self) -> io::Result<String> {
        Ok(format!(
            "{} · {} · replacement {} · {}\n{}\n{}\nReview {} · both Cells remain read-only",
            self.transfer,
            self.proof.revision,
            self.identity,
            if self.matched {
                "matched"
            } else {
                "incompatible or missing"
            },
            self.seen.display(),
            self.discrepancies.join(" | "),
            self.token()?
        ))
    }
}

pub(super) struct Restart {
    pub boot: String,
    pub at: u64,
    pub seen: Inventory,
}
impl Restart {
    pub(super) fn now(label: Option<(&str, &str)>) -> io::Result<Self> {
        let mut seen = crate::hardware::wired();
        if let Some((port, physical_id)) = label {
            if !engine::ailuros::modules::identifier(physical_id) {
                return Err(invalid("Check the physical serial label"));
            }
            let mut candidates = seen.devices.iter_mut().filter(|d| d.port == port);
            let device = candidates
                .next()
                .ok_or_else(|| invalid("No local device on the stated port"))?;
            if candidates.next().is_some()
                || device.link == Link::Network
                || device.identity.is_some()
            {
                return Err(invalid(
                    "A physical label can only identify one unlabelled local device",
                ));
            }
            device.identity = Some(physical_id.into());
        }
        Ok(Self {
            boot: boot()?,
            at: uptime()?,
            seen,
        })
    }
}

pub async fn restore(
    root: &Path,
    to: &Path,
    id: &str,
    powered_down: bool,
    label: Option<(&str, &str)>,
) -> io::Result<Review> {
    if !powered_down {
        return Err(invalid(
            "Power off for every physical exchange and confirm the completed shutdown",
        ));
    }
    let pair = Exchange::resume(root, to, id)?;
    review(&pair, Restart::now(label)?).await
}
pub(super) async fn review(pair: &Exchange, now: Restart) -> io::Result<Review> {
    let movement = pair.movement()?;
    if movement.transfer.state != TransferState::WriterRetired
        || movement
            .retired_on
            .as_deref()
            .is_none_or(|previous| now.boot.is_empty() || previous == now.boot)
    {
        return Err(invalid(
            "Retire the original and power off for the exchange. A different boot must identify the replacement.",
        ));
    }
    let restored = archive::recover(pair).await?;
    pair.confirm_retirement(&restored.proof)?;
    let proposal = effective(pair, &restored)?;
    proposal.validate()?;
    let compared = now.seen.reconcile(&proposal.sockets).map_err(invalid)?;
    let wanted = proposal
        .sockets
        .iter()
        .find(|s| s.placement == proposal.replacement)
        .ok_or_else(|| invalid("Missing proposed host or storage"))?;
    let matched = compared
        .compatible
        .get(&wanted.placement)
        .is_some_and(|d| d.link != Link::Network);
    let review = Review {
        transfer: movement.transfer.id.clone(),
        plan: digest(&json(&proposal)?),
        returning: movement.return_plan.is_some(),
        proof: restored.proof,
        at: now.at,
        boot: now.boot,
        seen: now.seen,
        identity: wanted.identity.clone(),
        matched,
        discrepancies: compared.findings,
    };
    writer::durable_file(&save_dir(pair)?, "review.json", &json(&review)?)?;
    Ok(review)
}

/// A fresh bench check, bound to the physical label, this transfer and
/// this boot's review. No control permissions are stored with the result.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Calibration {
    pub identity: String,
    pub quantity: String,
    pub unit: String,
    pub expected: f64,
    pub measured: f64,
    pub tolerance: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub review: String,
    pub checks: Vec<Calibration>,
    pub authorize_writer: bool,
}
impl Approval {
    fn verify(&self, review: &Review, now: &Restart) -> io::Result<()> {
        if !self.authorize_writer || !review.matched || review.token()? != self.review {
            return Err(invalid(
                "Explicitly approve the current matching review to grant one writer",
            ));
        }
        if review.boot != now.boot
            || now.at.checked_sub(review.at).is_none_or(|age| age > 900)
            || review.seen != now.seen
        {
            return Err(invalid(
                "Restart, changed devices or expired identification. Restore and review this inventory again.",
            ));
        }
        if self.checks.is_empty() || self.checks.len() > 64 {
            return Err(invalid("Include the measured checks on the replacement"));
        }
        for c in &self.checks {
            if c.identity != review.identity
                || [&c.quantity, &c.unit]
                    .iter()
                    .any(|s| s.trim().is_empty() || s.len() > 96 || s.chars().any(char::is_control))
                || ![c.measured, c.expected, c.tolerance]
                    .into_iter()
                    .all(f64::is_finite)
                || c.tolerance < 0.
                || (c.measured - c.expected).abs() > c.tolerance
            {
                return Err(invalid(format!(
                    "Invalid or out of tolerance calibration on {}",
                    review.identity
                )));
            }
        }
        Ok(())
    }
}

pub async fn activate(
    root: &Path,
    to: &Path,
    id: &str,
    approval: Approval,
    label: Option<(&str, &str)>,
) -> io::Result<Ticket> {
    let mut pair = Exchange::resume(root, to, id)?;
    approve(&mut pair, &approval, || Restart::now(label)).await
}
pub(super) async fn approve(
    pair: &mut Exchange,
    approval: &Approval,
    read: impl Fn() -> io::Result<Restart>,
) -> io::Result<Ticket> {
    let dir = save_dir(pair)?;
    let filename = dir.join("review.json");
    let meta = filename.symlink_metadata()?;
    if !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
        return Err(invalid("Missing or invalid restart review"));
    }
    let review: Review = serde_json::from_slice(&fs::read(&filename)?).map_err(invalid)?;
    if review.transfer != pair.movement()?.transfer.id {
        return Err(invalid("Stale approval for a different transfer"));
    }
    approval.verify(&review, &read()?)?;
    pair.confirm_retirement(&review.proof)?;
    let restored = archive::recover(pair).await?;
    let proposal = effective(pair, &restored)?;
    if review.plan != digest(&json(&proposal)?)
        || review.returning != pair.movement()?.return_plan.is_some()
        || pair.movement()?.retired_on.as_ref() == Some(&review.boot)
    {
        return Err(invalid(
            "This review predates the return decision. Power off and identify the proposed host again.",
        ));
    }
    let current = review.seen.reconcile(&proposal.sockets).map_err(invalid)?;
    if current
        .compatible
        .get(&proposal.replacement)
        .is_none_or(|d| d.link == Link::Network || d.identity.as_ref() != Some(&review.identity))
    {
        return Err(invalid(
            "The replacement was not identified at its intended socket",
        ));
    }
    archive::install(pair, &restored).await?;
    approval.verify(&review, &read()?)?;
    let bytes = json(approval)?;
    writer::durable_file(&dir, "approval.json", &bytes)?;
    pair.grant(restored.proof, digest(&bytes))
}

fn effective(pair: &Exchange, restored: &archive::Restored) -> io::Result<Proposal> {
    if let Some(hash) = &pair.movement()?.return_plan {
        let path = save_dir(pair)?.join("return.json");
        let meta = path.symlink_metadata()?;
        if !meta.is_file() || meta.len() > 16 * 1024 * 1024 {
            return Err(invalid("Unusable return proposal"));
        }
        let bytes = fs::read(path)?;
        if digest(&bytes) != *hash {
            return Err(invalid("The proposed return changed"));
        }
        serde_json::from_slice(&bytes).map_err(invalid)
    } else {
        Ok(restored.inventory.proposal.clone())
    }
}
