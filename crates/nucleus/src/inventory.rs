//! Accepted lot movements. Quantities are integer minor units of the declared resource.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Lot {
    pub resource: String,
    pub unit: String,
    /// Decimal places in one major unit.
    pub scale: u8,
    pub lot: String,
    pub location: String,
    pub owner: String,
    pub custodian: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Bucket {
    Supplier,
    Available,
    Allotted(String),
    Reserved(String),
    Fulfilled(String),
    Loss,
    Rounding,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LotPrice {
    pub currency: String,
    pub currency_scale: u8,
    pub minor_cost: u64,
    pub per_minor_units: u64,
}

impl LotPrice {
    /// Exact cost as (currency minor-unit numerator, denominator).
    pub fn value(&self, quantity: u64) -> Option<(u128, u64)> {
        (self.per_minor_units > 0).then(|| {
            (
                u128::from(self.minor_cost) * u128::from(quantity),
                self.per_minor_units,
            )
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Movement {
    Receive {
        price: Option<LotPrice>,
    },
    Grant {
        cell: String,
    },
    Reserve {
        order: String,
        from_cell: Option<String>,
    },
    Produce {
        order: String,
        output_lot: String,
        yield_num: u64,
        yield_den: u64,
    },
    Deliver {
        order: String,
    },
    /// Return accepted stock to the supplier at the corrected effective time.
    Return,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    pub request: String,
    pub evidence: String,
    pub effective_at: i64,
    pub stock: Lot,
    pub quantity: u64,
    pub movement: Movement,
}

#[derive(Clone, Debug)]
pub struct Posting {
    pub stock: Lot,
    pub bucket: Bucket,
    pub delta: i128,
}

impl Operation {
    pub fn postings(&self) -> Result<Vec<Posting>, &'static str> {
        let stock = &self.stock;
        if self.quantity == 0
            || stock.scale > 38
            || [
                &self.request,
                &self.evidence,
                &stock.resource,
                &stock.unit,
                &stock.lot,
                &stock.location,
                &stock.owner,
                &stock.custodian,
            ]
            .iter()
            .any(|s| s.trim().is_empty())
        {
            return Err("missing inventory identity, unit or positive quantity");
        }
        let qty = i128::from(self.quantity);
        let mut lines = Vec::new();
        let mut post = |stock: &Lot, bucket, delta| {
            lines.push(Posting {
                stock: stock.clone(),
                bucket,
                delta,
            })
        };
        match &self.movement {
            Movement::Receive { price } => {
                if price.as_ref().is_some_and(|p| {
                    p.currency.trim().is_empty() || p.currency_scale > 38 || p.per_minor_units == 0
                }) {
                    return Err("invalid lot price");
                }
                post(stock, Bucket::Supplier, -qty);
                post(stock, Bucket::Available, qty);
            }
            Movement::Grant { cell } if !cell.trim().is_empty() => {
                post(stock, Bucket::Available, -qty);
                post(stock, Bucket::Allotted(cell.clone()), qty);
            }
            Movement::Reserve { order, from_cell }
                if !order.trim().is_empty()
                    && from_cell.as_ref().is_none_or(|c| !c.trim().is_empty()) =>
            {
                post(
                    stock,
                    from_cell
                        .clone()
                        .map_or(Bucket::Available, Bucket::Allotted),
                    -qty,
                );
                post(stock, Bucket::Reserved(order.clone()), qty);
            }
            Movement::Deliver { order } if !order.trim().is_empty() => {
                post(stock, Bucket::Reserved(order.clone()), -qty);
                post(stock, Bucket::Fulfilled(order.clone()), qty);
            }
            Movement::Return => {
                post(stock, Bucket::Available, -qty);
                post(stock, Bucket::Supplier, qty);
            }
            Movement::Produce {
                order,
                output_lot,
                yield_num,
                yield_den,
            } if !order.trim().is_empty()
                && !output_lot.trim().is_empty()
                && output_lot != &stock.lot
                && *yield_den != 0
                && yield_num <= yield_den =>
            {
                let mut output = stock.clone();
                output.lot.clone_from(output_lot);
                let den = u128::from(*yield_den);
                let gross = u128::from(self.quantity) * u128::from(*yield_num);
                let product = (gross / den) as i128;
                let residue = gross % den;
                let rounding = i128::from(residue != 0);
                let loss = qty - product - rounding;
                post(stock, Bucket::Reserved(order.clone()), -qty);
                if product > 0 {
                    post(&output, Bucket::Available, product);
                }
                if loss > 0 {
                    post(stock, Bucket::Loss, loss);
                }
                // Assign the last indivisible unit by largest remainder; product wins a tie.
                if rounding > 0 {
                    post(stock, Bucket::Rounding, 1);
                    post(stock, Bucket::Rounding, -1);
                    if residue * 2 >= den {
                        post(&output, Bucket::Available, 1);
                    } else {
                        post(stock, Bucket::Loss, 1);
                    }
                }
            }
            _ => return Err("invalid movement references or yield"),
        }
        Ok(lines)
    }
}
