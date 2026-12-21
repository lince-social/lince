//! Serialized physical units at placements (01): fitting, moving, removing and calibrating a
//! unit and recording its wear and its measured ratings. Publish installation intervals through
//! [`crate::session::Edit::Service`] and readings through [`crate::session::Edit::Scene`].
//!
//! **Three things stay apart.** A design revision is a definition every copy shares; a placement
//! is one slot of it in this configuration; a physical unit is a serial fitted at a placement over
//! an interval ([`Installation`]). Two identical pods share a design and keep separate histories,
//! because every interval and every wear reading names its own serial.
//!
//! **Nothing a unit lived through is overwritten.** Fitting a unit that stands elsewhere ends its
//! interval there and keeps it among that placement's earlier ones; fitting it where another unit
//! stood ends that one and keeps it too. The pose calibration of an installation belongs to that
//! interval, so a moved unit starts uncalibrated where it arrives and its old calibration stays in
//! its history. The document refuses any edit that would install a unit in two places at once
//! ([`lince_scene::doc::mount`]), and these commands say why before it gets there.
//!
//! **A measured rating belongs to the unit, not the design.** What one physical unit measured
//! (its resistance, its forward voltage) is kept with the serial and the source it was read
//! with, beside its wear, so two units of one design keep their own values ([`record_rating`],
//! read back by [`ratings_of`] for 09).
//!
//! Instants are the caller's count, from 1: the interface passes Unix seconds.

use lince_scene::doc::mount::{Installation, RatingReading, Service, Wear};
use lince_scene::doc::{Decimal, DocOp, Document, Pose};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;

use crate::Error;

/// The ops that fit the unit `serial` at placement `slot` from instant `at`.
///
/// When the unit is installed elsewhere, that interval ends at `at` and moves into that
/// placement's earlier intervals; when another unit is installed at `slot`, its interval ends at
/// `at` the same way. Refused, naming why, for a placement not in the design, an empty serial,
/// the unit already fitted here, or an instant before an interval it would end.
pub fn fit(doc: &Document, slot: SlotId, serial: &str, at: u64) -> Result<Vec<DocOp>, Error> {
    let serial = serial.trim();
    if serial.is_empty() {
        return Err(Error::Refused(
            "a physical unit is named by its serial; none was given".to_owned(),
        ));
    }
    if at == 0 {
        return Err(Error::Refused(
            "an installation begins at an instant from 1".to_owned(),
        ));
    }
    let here = placement(doc, slot)?;
    if let Some(now) = here.installed()
        && &*now.unit == serial
    {
        return Err(Error::Refused(format!(
            "{serial} is already installed at this placement, since {}",
            now.from
        )));
    }
    let mut ops = Vec::new();
    if let Some(elsewhere) = doc.installed_at(serial) {
        let there = placement(doc, elsewhere)?;
        if let Some(previous) = there.installation.clone() {
            ops.extend(retire(elsewhere, previous, &there.service, at, serial)?);
        }
    }
    let fitted = Installation {
        unit: Text::from(serial),
        from: at,
        to: None,
        calibration: None,
    };
    ops.push(DocOp::Install {
        slot,
        from: here.installation.clone(),
        to: Some(fitted),
    });
    if let Some(previous) = here.installation.clone() {
        let ended = end(&previous, at)?;
        let mut kept = here.service.clone();
        kept.earlier.push(ended);
        ops.push(DocOp::Service {
            slot,
            from: here.service.clone(),
            to: kept,
        });
    }
    Ok(ops)
}

/// The ops that take the unit installed at `slot` out at instant `at`: its interval ends and
/// moves into the placement's earlier ones, and the placement holds no unit.
pub fn remove(doc: &Document, slot: SlotId, at: u64) -> Result<Vec<DocOp>, Error> {
    let here = placement(doc, slot)?;
    let Some(now) = here.installed().cloned() else {
        return Err(Error::Refused(
            "no physical unit is installed at this placement now".to_owned(),
        ));
    };
    let serial = now.unit.clone();
    retire(slot, now, &here.service, at, &serial)
}

/// The op that records the pose calibration of the installation at `slot`: the measured pose of
/// the fitted unit in the placement's frame. It belongs to this interval only.
pub fn calibrate(doc: &Document, slot: SlotId, pose: Pose) -> Result<Vec<DocOp>, Error> {
    if !pose.valid() {
        return Err(Error::Refused(
            "a pose calibration is a finite pose".to_owned(),
        ));
    }
    let here = placement(doc, slot)?;
    let Some(now) = here.installed().cloned() else {
        return Err(Error::Refused(
            "no physical unit is installed at this placement now, so there is no installation to \
             calibrate"
                .to_owned(),
        ));
    };
    Ok(vec![DocOp::Install {
        slot,
        from: Some(now.clone()),
        to: Some(Installation {
            calibration: Some(pose),
            ..now
        }),
    }])
}

/// The op that records a wear reading of the unit installed at `slot`, taken at instant `at`.
pub fn record_wear(
    doc: &Document,
    slot: SlotId,
    quantity: &str,
    value: Decimal,
    symbol: &str,
    at: u64,
) -> Result<Vec<DocOp>, Error> {
    let (quantity, symbol) = (quantity.trim(), symbol.trim());
    if quantity.is_empty() || symbol.is_empty() {
        return Err(Error::Refused(
            "a wear reading names what was read and the symbol of its unit".to_owned(),
        ));
    }
    if value.mantissa < 0 {
        return Err(Error::Refused(format!(
            "a wear reading is not negative; {value} was given"
        )));
    }
    let here = placement(doc, slot)?;
    let Some(now) = here.installed() else {
        return Err(Error::Refused(
            "no physical unit is installed at this placement now, so no wear can be read here"
                .to_owned(),
        ));
    };
    if at < now.from {
        return Err(Error::Refused(format!(
            "{} was installed here at {}; a reading at {at} was taken before it arrived",
            now.unit, now.from
        )));
    }
    if let Some(last) = here.service.wear.last()
        && at < last.at
    {
        return Err(Error::Refused(format!(
            "readings are kept in order and the last one here was taken at {}; {at} is earlier",
            last.at
        )));
    }
    let mut kept = here.service.clone();
    kept.wear.push(Wear {
        unit: now.unit.clone(),
        at,
        quantity: Text::from(quantity),
        value,
        symbol: Text::from(symbol),
    });
    Ok(vec![DocOp::Service {
        slot,
        from: here.service.clone(),
        to: kept,
    }])
}

/// One measured rating of a physical unit, as 09 reads it: where and when it was taken, what was
/// measured, the exact value, its unit symbol and what it was measured with.
#[derive(Clone, Debug, PartialEq)]
pub struct Rating {
    /// The serial of the unit measured.
    pub serial: String,
    /// The placement the unit stood at when it was measured.
    pub slot: SlotId,
    /// The instant it was measured.
    pub at: u64,
    /// What was measured: `resistance`, `forward voltage`.
    pub quantity: String,
    /// The measured value, exact as typed.
    pub value: Decimal,
    /// The unit symbol of the value: `Ω`, `V`.
    pub symbol: String,
    /// The instrument, fixture or report it was read from.
    pub source: String,
}

/// The op that records a measured rating of the unit installed at `slot`, taken at instant `at`
/// with `source`: `quantity` read `value` in `symbol`. A rating may be negative (a temperature
/// coefficient); it must name what was measured, its symbol and its source, fall inside the
/// unit's current interval there and not precede the last rating kept there.
pub fn record_rating(
    doc: &Document,
    slot: SlotId,
    quantity: &str,
    value: Decimal,
    symbol: &str,
    source: &str,
    at: u64,
) -> Result<Vec<DocOp>, Error> {
    let (quantity, symbol, source) = (quantity.trim(), symbol.trim(), source.trim());
    if quantity.is_empty() || symbol.is_empty() || source.is_empty() {
        return Err(Error::Refused(
            "a measured rating names what was measured, the symbol of its unit and what it was \
             measured with"
                .to_owned(),
        ));
    }
    let here = placement(doc, slot)?;
    let Some(now) = here.installed() else {
        return Err(Error::Refused(
            "no physical unit is installed at this placement now, so no rating can be measured \
             here"
                .to_owned(),
        ));
    };
    if at < now.from {
        return Err(Error::Refused(format!(
            "{} was installed here at {}; a rating at {at} was measured before it arrived",
            now.unit, now.from
        )));
    }
    if let Some(last) = here.service.ratings.last()
        && at < last.at
    {
        return Err(Error::Refused(format!(
            "ratings are kept in order and the last one here was measured at {}; {at} is earlier",
            last.at
        )));
    }
    // A component record links a reading by serial, instant and quantity.
    if here.service.ratings.iter().rev().take_while(|r| r.at == at)
        .any(|r| r.unit == now.unit && &*r.quantity == quantity)
    {
        return Err(Error::Refused(format!(
            "{} already has a {quantity} reading at {at}", now.unit
        )));
    }
    let mut kept = here.service.clone();
    kept.ratings.push(RatingReading {
        unit: now.unit.clone(),
        at,
        quantity: Text::from(quantity),
        value,
        symbol: Text::from(symbol),
        source: Text::from(source),
    });
    Ok(vec![DocOp::Service {
        slot,
        from: here.service.clone(),
        to: kept,
    }])
}

/// Every measured rating of the unit `serial`, wherever it stood, oldest first.
pub fn ratings_of(doc: &Document, serial: &str) -> Vec<Rating> {
    doc.ratings_of(serial)
        .into_iter()
        .map(|(slot, r)| Rating {
            serial: r.unit.to_string(),
            slot,
            at: r.at,
            quantity: r.quantity.to_string(),
            value: r.value,
            symbol: r.symbol.to_string(),
            source: r.source.to_string(),
        })
        .collect()
}

/// The history of one unit as a builder reads it, oldest first: one line per interval with its
/// placement, its span and its pose calibration, then one line per wear reading and one per
/// measured rating.
pub fn describe(doc: &Document, serial: &str) -> Vec<String> {
    let mut out: Vec<String> = doc
        .history_of(serial)
        .into_iter()
        .map(|(slot, interval)| {
            format!(
                "{serial} at {slot} from {} {} · {}",
                interval.from,
                match interval.to {
                    Some(to) => format!("to {to}"),
                    None => "· installed now".to_owned(),
                },
                match &interval.calibration {
                    Some(pose) => {
                        let [x, y, z] = pose.metres();
                        format!("calibrated at ({x} m, {y} m, {z} m)")
                    }
                    None => "not calibrated".to_owned(),
                }
            )
        })
        .collect();
    out.extend(doc.wear_of(serial).into_iter().map(|(slot, wear)| {
        format!(
            "{serial} wear at {}: {} {} {} at {slot}",
            wear.at, wear.quantity, wear.value, wear.symbol
        )
    }));
    out.extend(ratings_of(doc, serial).into_iter().map(|r| {
        format!(
            "{serial} rating at {}: {} {} {} at {} · measured with {}",
            r.at, r.quantity, r.value, r.symbol, r.slot, r.source
        )
    }));
    out
}

/// The interval `interval` ended at `at`, refused when it began later.
fn end(interval: &Installation, at: u64) -> Result<Installation, Error> {
    if at < interval.from {
        return Err(Error::Refused(format!(
            "{} was installed at its placement from {}, so its interval cannot end at {at}",
            interval.unit, interval.from
        )));
    }
    Ok(match interval.to {
        Some(_) => interval.clone(),
        None => interval.ended(at),
    })
}

/// The two ops that end the interval held at `slot` and keep it among the slot's earlier ones:
/// the placement first lets go of it, then keeps it, so the unit is free to be fitted elsewhere
/// in the same edit.
fn retire(
    slot: SlotId,
    held: Installation,
    service: &Service,
    at: u64,
    serial: &str,
) -> Result<Vec<DocOp>, Error> {
    let ended = end(&held, at).map_err(|_| {
        Error::Refused(format!(
            "{serial} was installed at {slot} from {}; it cannot leave at {at}, before it arrived",
            held.from
        ))
    })?;
    let mut kept = service.clone();
    kept.earlier.push(ended);
    Ok(vec![
        DocOp::Install {
            slot,
            from: Some(held),
            to: None,
        },
        DocOp::Service {
            slot,
            from: service.clone(),
            to: kept,
        },
    ])
}

fn placement(doc: &Document, slot: SlotId) -> Result<&lince_scene::doc::Placement, Error> {
    doc.placements.get(&slot).ok_or_else(|| {
        Error::Refused(format!(
            "placement {slot} is not in the design, so no unit can be installed there"
        ))
    })
}
