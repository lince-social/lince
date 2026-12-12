use super::{Command, Document, Property, Scene, Target, doc, fields};
use doc::{Decimal, DocOp, finish::Feature as ShapeOp, relation, wall};
use lince_world::exact_finish;

/// Persist the shortest round-tripping decimal for each new device value.
/// The owner compares its exact mantissa and scale against the declared range.
fn decimal(value: f64) -> Result<Decimal, String> {
    let text = value.to_string();
    let scale = text.split_once('.').map_or(0, |(_, f)| f.len());
    if scale > usize::from(doc::MAX_SCALE) {
        return Err("The device value needs a finer decimal scale".into());
    }
    let d = Decimal {
        mantissa: text
            .replace('.', "")
            .parse()
            .map_err(|_| "The device value is too large")?,
        scale: scale as u8,
    };
    Ok(d)
}

/// Model predictions are continuous. Project onto the owner's exact grid
/// once, before validating the whole wall. Review, examples and the next
/// observation use the actual dimension, never a fractional micrometre.
fn length(metres: f64) -> wall::Length {
    wall::Length((metres * 1e6).round() as i64)
}

impl Target {
    /// Build one coherent edit for the entire part. Bounds and cross-field
    /// constraints are evaluated on the final values, independent of route order.
    fn plan(
        &self,
        doc: &Document,
        old: &[f64],
        next: &[f64],
        ops: &mut Vec<DocOp>,
    ) -> Result<(), String> {
        let changes = || {
            self.ports
                .iter()
                .copied()
                .filter(|(i, _)| old[*i] != next[*i])
        };
        if changes().next().is_none() {
            return Ok(());
        }
        if !self.selection.writable {
            return Err("Read-only scene target".into());
        }
        let at = &self.selection.occurrence;
        let slot = at.placement;
        let p = &doc.placements[&slot];
        let before = doc.resolve(at).map_err(|e| e.to_string())?.own;
        let mut pose = before;
        let mut vector = fields::rotation_vector(before.rotation);
        let mut turned = false;
        let mut shape = None;
        let mut wall = None;
        let mut mount = None;
        let mut behavior = None;
        let mut drives = Vec::new();
        for (index, field) in changes() {
            let value = next[index];
            match field {
                Property::Position(axis) => {
                    // Retain distant cell coordinates and decimal provenance on
                    // every untouched axis.
                    pose.at.cell[axis] = 0;
                    pose.at.offset[axis] = value / self.unit;
                    pose.typed[axis] = None;
                }
                Property::Rotation(axis) => {
                    vector[axis] = value;
                    turned = true;
                }
                Property::Scale => pose.scale = value,
                Property::Mount(field) => {
                    let m = mount.get_or_insert(p.mount.ok_or("Missing mount")?);
                    field.edit(m, value)?;
                }
                Property::Hidden => ops.push(DocOp::Hide {
                    slot,
                    path: at.path.clone(),
                    from: old[index] != 0.,
                    to: value != 0.,
                }),
                Property::Relation(i) => {
                    let x = if p.relations[i].motion.is_angular() {
                        value
                    } else {
                        value / self.unit
                    };
                    drives.push((i, x));
                }
                Property::Shape(i, j) => {
                    let shape = shape
                        .get_or_insert_with(|| p.shape.clone())
                        .as_mut()
                        .ok_or("Missing shape")?;
                    let x = value / p.frame_unit().to_metres();
                    match &mut shape.features[i] {
                        ShapeOp::Block { size } => size[j] = x,
                        ShapeOp::Sweep { length } => *length = x,
                        ShapeOp::Fillet { radius } => *radius = x,
                        ShapeOp::Chamfer { distance } => *distance = x,
                        ShapeOp::Shell { thickness } => *thickness = x,
                        ShapeOp::Pattern {
                            count,
                            pitch,
                            diameter,
                        } => match j {
                            0 => *count = value as u32,
                            1 => *pitch = x,
                            _ => *diameter = x,
                        },
                    }
                }
                Property::Wall(_)
                | Property::Opening(_, _)
                | Property::Colour(_)
                | Property::Shading => {
                    let wall = wall
                        .get_or_insert_with(|| p.wall.clone())
                        .as_mut()
                        .ok_or("Missing wall")?;
                    match field {
                        Property::Wall(i) => {
                            let attr = match i {
                                0 => &mut wall.length,
                                1 => &mut wall.height,
                                _ => &mut wall.thickness,
                            };
                            *attr = length(value);
                        }
                        Property::Opening(i, j) => {
                            let hole = &mut wall.openings[i];
                            let attr = match j {
                                0 => &mut hole.x,
                                1 => &mut hole.sill,
                                2 => &mut hole.width,
                                _ => &mut hole.height,
                            };
                            *attr = length(value);
                        }
                        Property::Colour(i) => wall.appearance.colour[i] = value as u8,
                        Property::Shading => {
                            wall.appearance.shading = match value as u8 {
                                0 => wall::Shading::Flat,
                                1 => wall::Shading::Sharp,
                                _ => wall::Shading::Smooth,
                            }
                        }
                        _ => unreachable!(),
                    }
                }
                Property::Parameter(i) => {
                    let b = behavior
                        .get_or_insert_with(|| doc.behavior(at).cloned())
                        .as_mut()
                        .ok_or("Missing behavior")?;
                    b.parameters[i].value = decimal(value)?;
                }
                _ => return Err("Observation has no writable route".into()),
            }
        }
        if let Some(m) = mount {
            ops.push(DocOp::Mount {
                slot,
                from: p.mount,
                to: Some(m),
            });
        }
        if turned {
            pose = pose.turned_to(fields::quaternion(vector)?);
        }
        if pose != before {
            if at.path.is_empty() {
                if p.mount.is_some() || !p.relations.is_empty() {
                    return Err("This part is constrained".into());
                }
                ops.push(DocOp::Move {
                    slot,
                    from: before,
                    to: pose,
                });
            } else {
                ops.push(DocOp::Override {
                    slot,
                    path: at.path.clone(),
                    from: p.override_of(&at.path).copied(),
                    to: Some(pose),
                });
            }
        }
        if let Some(Some(wall)) = wall
            && p.wall.as_ref() != Some(&wall)
        {
            wall.check().map_err(|e| e.to_string())?;
            ops.push(DocOp::Wall {
                slot,
                from: p.wall.clone(),
                to: Some(wall),
            });
        }
        if let Some(Some(b)) = behavior {
            doc.selectable(at, &b).map_err(|e| e.to_string())?;
            ops.push(DocOp::Select {
                slot,
                path: at.path.clone(),
                from: doc.behavior(at).cloned(),
                to: Some(b),
            });
        }
        let mut relations = None;
        if let Some(Some(shape)) = shape {
            // The exact CAD owner resolves anchored faces before a coordinate
            // drive. Simultaneous changes are solved once with those new ports.
            let rebuilt = exact_finish::reshape(doc, slot, shape).map_err(|e| e.to_string())?;
            for op in rebuilt.ops {
                match op {
                    DocOp::Relate { to, .. } => relations = Some(to),
                    DocOp::Move { .. } => {}
                    DocOp::Shape { .. } => ops.push(op),
                    _ => return Err("Unexpected topology operation in the finish edit".into()),
                }
            }
        }
        for (i, x) in drives {
            let r = &mut relations.get_or_insert_with(|| p.relations.clone())[i];
            r.value = x;
            r.writer = relation::Writer::Author;
        }
        if let Some(relations) = relations {
            let solved = relation::edit(doc, slot, relations, None).map_err(|d| d.describe(doc))?;
            ops.extend(solved);
        }
        Ok(())
    }
}

impl Scene {
    pub(super) fn stage(&mut self, commands: &[Command]) -> Result<(), String> {
        if commands.is_empty() {
            return Ok(());
        }
        let n = self.schema.outputs.len();
        if commands.len() > n || commands.windows(2).any(|pair| pair[0].port >= pair[1].port) {
            return Err("Supply one value per output in channel order".into());
        }
        self.scratch.copy_from_slice(&self.values);
        for cmd in commands {
            let channel = self
                .schema
                .outputs
                .get(cmd.port)
                .ok_or("Output is outside this scene grant")?;
            if !channel.accepts(cmd.value) {
                return Err(format!(
                    "{} cannot accept {} {}",
                    channel.name, cmd.value, channel.unit
                ));
            }
            self.scratch[cmd.port] = cmd.value;
        }
        let mut ops = Vec::with_capacity(commands.len());
        for target in &self.targets {
            target.plan(&self.document, &self.values, &self.scratch, &mut ops)?;
        }
        if ops.is_empty() {
            return Ok(());
        }
        let edits = self
            .edits
            .checked_add(1)
            .ok_or("Scene edit history exhausted")?;
        let inverse = doc::apply_all(&mut self.document, &ops).map_err(|(_, e)| e.to_string())?;
        let mut corrections = Vec::new();
        let validate = (|| {
            corrections = super::mount::settle(&mut self.document, &ops)?;
            (self.constraint)(&self.document)?;
            fields::sense(
                &self.document,
                &self.targets,
                &self.schema.inputs,
                &mut self.scratch,
            )
        })();
        if let Err(e) = validate {
            doc::apply_all(&mut self.document, &corrections).map_err(|(_, err)| err.to_string())?;
            doc::apply_all(&mut self.document, &inverse).map_err(|(_, err)| err.to_string())?;
            return Err(e);
        }
        self.edits = edits;
        std::mem::swap(&mut self.values, &mut self.scratch);
        Ok(())
    }
}
