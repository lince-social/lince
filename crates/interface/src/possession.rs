//! Possession for placement (Workspace stage 047; Possession POS.T01 and POS.T02; DEX.2 and
//! DEX.3): enter the selected occurrence's movement profile, move and turn it as it, and commit
//! or cancel through the normal editing path of the one store.
//!
//! **Profile** ([`Profile`], DEX.3): typed data — top speed, acceleration, turn rate, the local
//! axis it moves along, the millimetre snap of a committed position — compiled to the one typed
//! form of the event kernel (`lince_kernel::form`) and evaluated by its one evaluator. The form
//! takes the forward and turn intents (clamped to −1…1) and a time step, keeps the speed in its
//! state slot, limits the change of speed by the acceleration, and gives the advance (metres) and
//! the turn (radians) of the step. There is no second evaluator for control maps.
//!
//! **Movement** (DEX.2): authored, kinematic translation and rotation of the possessed
//! occurrence in its parent's frame; no solver island is made and nothing collides.
//!
//! **Place** (POS.T02): entering captures the store's revision in a preview overlay. Steps move a
//! proposed pose; the accepted pose is untouched and shown beside it. Cancel drops the preview.
//! Commit snaps the position to typed millimetres and publishes the final pose as one guarded
//! move: one receipt, one undoable edit. If another writer moved the target since it was
//! captured, the move is kept as a conflict and nothing commits. Undo applies the guarded inverse
//! as a new edit. The shared definition and every other occurrence stay as they were.

use std::path::Path;

use lince_journal::model::{Edit, Kind, ModelStore, Overlay, Receipt};
use lince_kernel::form::{Effect, Op, Trigger};
use lince_kernel::{Checked, Dim, Form, Port, Quantity, Refusal, Ty, Value, check};
use lince_scene::doc::{
    Coordinate, Decimal, DocOp, Pose, from_degrees, multiply, normalized, rotate, to_degrees,
};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;

/// A movement profile: what possessing an occurrence lets its controller do.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub name: String,
    /// Top speed, metres per second.
    pub max_speed: f64,
    /// Largest change of speed, metres per second squared.
    pub accel: f64,
    /// Turn rate at full intent, degrees per second, about the parent's up axis.
    pub turn_rate: f64,
    /// The local axis it moves along at a forward intent.
    pub forward: [f64; 3],
    /// A committed position is snapped to this many millimetres.
    pub snap_mm: i128,
}

impl Profile {
    /// The generic authored profile for an ordinary unrigged occurrence.
    pub fn authored() -> Profile {
        Profile {
            name: "Authored move and turn".into(),
            max_speed: 1.0,
            accel: 2.0,
            turn_rate: 90.0,
            forward: [1.0, 0.0, 0.0],
            snap_mm: 1,
        }
    }
}

/// A profile compiled to the one typed form: the form and the nodes a step reads.
#[derive(Debug)]
pub struct Compiled {
    form: Checked,
    speed: u32,
    advance: u32,
    turn: u32,
    forward: [f64; 3],
}

/// Compiles `p` to the one typed form; the checker refuses mismatched units.
pub fn compile(p: &Profile) -> Result<Compiled, Refusal> {
    let speed_dim = Dim::LENGTH.per(Dim::TIME);
    let accel_dim = speed_dim.per(Dim::TIME);
    let rate_dim = Dim::NONE.per(Dim::TIME);
    let mut f = Form::new(&p.name);
    let forward = f.port(Port::input("forward", Ty::real(Dim::NONE)));
    let turn = f.port(Port::input("turn", Ty::real(Dim::NONE)));
    let dt = f.port(Port::input("step", Ty::real(Dim::TIME)));
    let advance_out = f.port(Port::output("advance", Ty::real(Dim::LENGTH)));
    let turn_out = f.port(Port::output("turn angle", Ty::real(Dim::NONE)));
    let speed_slot = f.slot("speed", Ty::real(speed_dim), Value::Real(0.0));
    let fwd = f.push(Op::Input(forward));
    let trn = f.push(Op::Input(turn));
    let step = f.push(Op::Input(dt));
    let speed = f.push(Op::State(speed_slot));
    let one = f.push(Quantity::new(1.0, Dim::NONE).op());
    let minus_one = f.push(Quantity::new(-1.0, Dim::NONE).op());
    // clamp(x, lo, hi) = if x < lo then lo else if hi < x then hi else x
    let clamp = |f: &mut Form, x, lo, hi| {
        let below = f.push(Op::Lt(x, lo));
        let above = f.push(Op::Lt(hi, x));
        let upper = f.push(Op::Select(above, hi, x));
        f.push(Op::Select(below, lo, upper))
    };
    let fc = clamp(&mut f, fwd, minus_one, one);
    let tc = clamp(&mut f, trn, minus_one, one);
    let top = f.push(Quantity::new(p.max_speed, speed_dim).op());
    let target = f.push(Op::Mul(fc, top));
    let change = f.push(Op::Sub(target, speed));
    let accel = f.push(Quantity::new(p.accel, accel_dim).op());
    let limit = f.push(Op::Mul(accel, step));
    let negative = f.push(Op::Neg(limit));
    let limited = clamp(&mut f, change, negative, limit);
    let next = f.push(Op::Add(speed, limited));
    let advance = f.push(Op::Mul(next, step));
    let rate = f.push(Quantity::new(p.turn_rate.to_radians(), rate_dim).op());
    let turning = f.push(Op::Mul(tc, rate));
    let angle = f.push(Op::Mul(turning, step));
    f.react(
        Trigger::Input(dt),
        None,
        vec![
            Effect::Set(speed_slot, next),
            Effect::Emit {
                port: advance_out,
                value: advance,
                delay: 0,
            },
            Effect::Emit {
                port: turn_out,
                value: angle,
                delay: 0,
            },
        ],
    );
    Ok(Compiled {
        form: check(f)?,
        speed: next,
        advance,
        turn: angle,
        forward: p.forward,
    })
}

fn invalid(e: impl ToString) -> String {
    e.to_string()
}

/// A position snapped to `mm` millimetres, as typed decimals.
fn snapped(metres: [f64; 3], mm: i128) -> Option<[Coordinate; 3]> {
    let mm = mm.max(1);
    let mut out = [Coordinate::binary(0.0); 3];
    for (o, m) in out.iter_mut().zip(metres) {
        let whole = (m * 1000.0 / mm as f64).round();
        if !whole.is_finite() || whole.abs() > 1e15 {
            return None;
        }
        let mantissa = (whole as i128).checked_mul(mm)?;
        *o = Coordinate::typed(Decimal { mantissa, scale: 3 });
    }
    Some(out)
}

/// An occurrence possessed for placement.
#[derive(Debug)]
pub struct Possession {
    target: SlotId,
    /// The captured root, with nothing queued until commit.
    preview: Overlay,
    accepted: Pose,
    proposed: Pose,
    speed: f64,
    compiled: Compiled,
    steps: u32,
    snap_mm: i128,
}

impl Possession {
    /// Possesses placement `target` of `store`'s document with `profile`.
    pub fn enter(store: &ModelStore, target: SlotId, profile: &Profile) -> Result<Self, String> {
        let accepted = store
            .document()
            .placements
            .get(&target)
            .map(|p| p.pose)
            .ok_or("the selection is not an occurrence of this document")?;
        let compiled = compile(profile).map_err(invalid)?;
        Ok(Possession {
            target,
            preview: Overlay::hold(store, Kind::Preview, None),
            accepted,
            proposed: accepted,
            speed: 0.0,
            compiled,
            steps: 0,
            snap_mm: profile.snap_mm,
        })
    }

    pub fn accepted(&self) -> Pose {
        self.accepted
    }

    pub fn proposed(&self) -> Pose {
        self.proposed
    }

    /// Steps taken since entering.
    pub fn steps(&self) -> u32 {
        self.steps
    }

    /// One step of `seconds` with the forward and turn intents, through the compiled form: the
    /// proposed pose turns about the parent's up axis, then moves along its local forward axis.
    pub fn step(&mut self, forward: f64, turn: f64, seconds: f64) -> Result<(), String> {
        if !(forward.is_finite() && turn.is_finite() && seconds.is_finite() && seconds > 0.0) {
            return Err("an intent or a step is not a finite number".into());
        }
        let ports = [
            Value::Real(forward),
            Value::Real(turn),
            Value::Real(seconds),
            Value::Real(0.0),
            Value::Real(0.0),
        ];
        let state = [Value::Real(self.speed)];
        let mut out = Vec::new();
        self.compiled.form.evaluate(&ports, &state, &mut out);
        let read = |n: u32| {
            out.get(n as usize)
                .and_then(|v| v.as_real())
                .ok_or("the profile's form gave no number")
        };
        let (speed, advance, angle) = (
            read(self.compiled.speed)?,
            read(self.compiled.advance)?,
            read(self.compiled.turn)?,
        );
        let rotation = normalized(multiply(
            from_degrees([0.0, angle.to_degrees(), 0.0]),
            self.proposed.rotation,
        ));
        let along = rotate(rotation, self.compiled.forward);
        let at = self.proposed.metres();
        let moved = [0, 1, 2].map(|i| Coordinate::binary(at[i] + along[i] * advance));
        let next = self.proposed.moved_to(moved).turned_to(rotation);
        if !next.valid() {
            return Err("the step leaves the valid range of a pose".into());
        }
        self.proposed = next;
        self.speed = speed;
        self.steps = self.steps.saturating_add(1);
        Ok(())
    }

    /// A press of a control: the intent held for `seconds`, then released for as long, so the
    /// profile slows the occurrence to rest.
    pub fn press(&mut self, forward: f64, turn: f64, seconds: f64) -> Result<(), String> {
        self.step(forward, turn, seconds)?;
        self.step(0.0, 0.0, seconds)
    }

    /// Cancel: the preview is dropped; the accepted pose is as it was.
    pub fn cancel(self) -> Pose {
        self.accepted
    }

    /// Commit: the final pose, snapped, published as one guarded move over the captured root.
    pub fn commit(mut self, store: &mut ModelStore, request: &str) -> Result<Committed, String> {
        self.publish(store, request)
    }

    /// Keep a panel's captured root and preview intact on refusal. The
    /// accepted edit still goes through the ordinary guarded publication.
    pub(crate) fn try_commit(
        &mut self,
        store: &mut ModelStore,
        request: &str,
    ) -> Result<Committed, String> {
        let previous = self.preview.clone();
        let result = self.publish(store, request);
        if result.is_err() {
            self.preview = previous;
        }
        result
    }

    fn publish(&mut self, store: &mut ModelStore, request: &str) -> Result<Committed, String> {
        let at = snapped(self.proposed.metres(), self.snap_mm).ok_or("the pose cannot be typed")?;
        let to = self.proposed.moved_to(at);
        if self.proposed == self.accepted || to == self.accepted {
            return Err("nothing moved: nothing to commit".into());
        }
        let edit = Edit {
            request: Text::from(request),
            actor: None,
            ops: vec![DocOp::Move {
                slot: self.target,
                from: self.accepted,
                to,
            }],
        };
        self.preview.push(edit).map_err(invalid)?;
        let published = self.preview.publish(store).map_err(invalid)?;
        match (published.accepted.as_slice(), published.kept.len()) {
            ([receipt], 0) => Ok(Committed {
                slot: self.target,
                from: self.accepted,
                to,
                receipt: receipt.clone(),
            }),
            _ => Err(
                "not committed: the occurrence changed since it was possessed; the accepted pose \
                 stays"
                    .into(),
            ),
        }
    }
}

/// A committed placement and its receipt.
#[derive(Clone, Debug, PartialEq)]
pub struct Committed {
    pub slot: SlotId,
    pub from: Pose,
    pub to: Pose,
    pub receipt: Receipt,
}

impl Committed {
    /// Undo: the guarded inverse as a new edit.
    pub fn undo(&self, store: &mut ModelStore) -> Result<Receipt, String> {
        let edit = Edit {
            request: Text::from(format!("undo-{}", self.receipt.request)),
            actor: None,
            ops: vec![DocOp::Move {
                slot: self.slot,
                from: self.to,
                to: self.from,
            }],
        };
        store
            .accept(&edit)
            .map(|a| a.receipt)
            .map_err(|e| e.to_string())
    }
}

fn number(v: f64) -> String {
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

/// "(0.854, 0, -0.354) m, turned 45°".
pub fn said(p: &Pose) -> String {
    let m = p.metres();
    let yaw = to_degrees(p.rotation)[1];
    format!(
        "({}, {}, {}) m, turned {}°",
        number(m[0]),
        number(m[1]),
        number(m[2]),
        number(yaw)
    )
}

/// Reopens the store in `dir`: what a restart finds.
pub fn reopen(dir: &Path) -> Result<ModelStore, String> {
    ModelStore::open_dir(dir)
        .map(|(store, _)| store)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::doc::{self, BracketAssembly};

    #[test]
    fn the_profile_compiles_to_the_one_form_and_limits_speed() {
        let c = compile(&Profile::authored()).unwrap();
        let ports = [
            Value::Real(5.0),
            Value::Real(0.0),
            Value::Real(0.25),
            Value::Real(0.0),
            Value::Real(0.0),
        ];
        let mut out = Vec::new();
        c.form.evaluate(&ports, &[Value::Real(0.0)], &mut out);
        // Forward clamped to 1; 2 m/s² for 0.25 s gives 0.5 m/s, 0.125 m.
        assert_eq!(out[c.speed as usize], Value::Real(0.5));
        assert_eq!(out[c.advance as usize], Value::Real(0.125));
        // A unit mismatch is refused by the one checker.
        let mut f = Form::new("bad");
        let a = f.push(Quantity::new(1.0, Dim::LENGTH).op());
        let b = f.push(Quantity::new(1.0, Dim::TIME).op());
        f.push(Op::Add(a, b));
        assert!(check(f).is_err());
    }

    #[test]
    fn move_turn_cancel_commit_undo_and_reopen_keep_the_other_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bracket");
        let (
            example,
            BracketAssembly {
                first,
                second,
                assembly,
                ..
            },
        ) = doc::bracket_assembly();
        let mut store = ModelStore::create_dir(&path, example).unwrap();
        let definition = store.document().definitions.get(&assembly).cloned();
        let other = store.document().placements[&second].pose;
        let start = store.document().placements[&first].pose;
        let revision = store.revision();

        // Cancel once: nothing changes.
        let mut p = Possession::enter(&store, first, &Profile::authored()).unwrap();
        p.press(1.0, 0.0, 0.5).unwrap();
        assert_eq!(said(&p.proposed()), "(0.5, 0, 0) m, turned 0°");
        assert_eq!(p.cancel(), start);
        assert_eq!(store.revision(), revision);
        assert_eq!(store.receipts().count(), 0);

        // Move, turn, move, commit: one receipt.
        let mut p = Possession::enter(&store, first, &Profile::authored()).unwrap();
        p.press(1.0, 0.0, 0.5).unwrap();
        p.press(0.0, 1.0, 0.5).unwrap();
        p.press(1.0, 0.0, 0.5).unwrap();
        assert_eq!(said(&p.proposed()), "(0.854, 0, -0.354) m, turned 45°");
        let done = p.commit(&mut store, "possess-commit").unwrap();
        assert_eq!(store.receipts().count(), 1);
        let moved = store.document().placements[&first].pose;
        assert_eq!(said(&moved), "(0.854, 0, -0.354) m, turned 45°");
        assert_eq!(store.document().placements[&second].pose, other);
        assert_eq!(
            store.document().definitions.get(&assembly).cloned(),
            definition
        );

        // Undo, then reopen: both copies where they started.
        done.undo(&mut store).unwrap();
        assert_eq!(store.document().placements[&first].pose, start);
        drop(store);
        let store = reopen(&path).unwrap();
        assert_eq!(store.document().placements[&first].pose, start);
        assert_eq!(store.document().placements[&second].pose, other);
        assert_eq!(store.receipts().count(), 2);
    }

    #[test]
    fn a_move_from_a_stale_capture_does_not_commit() {
        let dir = tempfile::tempdir().unwrap();
        let (example, BracketAssembly { first, .. }) = doc::bracket_assembly();
        let mut store = ModelStore::create_dir(&dir.path().join("b"), example).unwrap();
        let mut p = Possession::enter(&store, first, &Profile::authored()).unwrap();
        p.press(1.0, 0.0, 0.5).unwrap();
        // Another writer moves the same occurrence first.
        let mut other = Possession::enter(&store, first, &Profile::authored()).unwrap();
        other.press(0.0, 1.0, 0.5).unwrap();
        other.commit(&mut store, "other-writer").unwrap();
        assert!(p.commit(&mut store, "stale").is_err());
        assert_eq!(store.receipts().count(), 1);
    }
}
