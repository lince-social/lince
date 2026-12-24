use lince_scene::doc::mount::{Installation, RatingReading, Service, Wear};
use lince_scene::doc::{Decimal, DocOp, Document, Pose};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;

use crate::Error;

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

#[derive(Clone, Debug, PartialEq)]
pub struct Rating {
    pub serial: String,
    pub slot: SlotId,
    pub at: u64,
    pub quantity: String,
    pub value: Decimal,
    pub symbol: String,
    pub source: String,
}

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
