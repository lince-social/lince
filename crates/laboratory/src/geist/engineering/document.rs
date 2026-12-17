//! Engineering work on operator-supplied native documents. Each request
//! evaluates a private candidate. Receiving the result never commits a board,
//! exports fabrication files, changes the source, or waives a finding.
use super::{Body, Bolt, cantilever_deflection, joint::Joint, layout::Layout, mounts::Mounts, reach};
use lince_ecad::{self as ecad, Design, Document, Id, Pin, Point, routing, rules};
use ecad::{Role, catalogue::LocalEdit, prototype::{Command, Jumper, Seat, Tip}};
use super::process::{Circuit, Process};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

mod boards;

pub const METHOD: lince_worker::Method = lince_worker::Method {
    name: "laboratory.geist.engineering/1",
    run: evaluate,
};

/// Wire names published by this method. Cell reconciles these with the
/// request and edit declarations, and checks the live worker registry.
pub fn describe() -> Value {
    let operations = crate::geist_owner_arguments!(Request {
        "board" => Board {source:Value,revision:u64,edits:Vec<Edit>,pins:Vec<Pin>,nets:BTreeSet<Id>,
            limits:rules::Limits,stackup:Option<routing::Stackup>,probe:Option<(Id,Circuit)>,source_digest:Option<String>},
        "prototype" => Prototype {source:Value,revision:u64,source_digest:Option<String>,
            prototype_id:Id,prototype:Option<Value>,prototype_revision:u64,prototype_digest:Option<String>,command:Command},
        "catalogue-fork" => CatalogueFork {source:Value,revision:u64,source_digest:Option<String>,
            part:Id,fork:Value,fork_version:u64,fork_digest:Option<String>,edit:LocalEdit,same_revision:Vec<LocalEdit>},
        "die" => Die {layout:Layout,process:Option<Process>,circuit:Option<Circuit>,
            reference_ohm:Option<f64>,tolerance_ohm:Option<f64>},
        "experiment" => Experiment {study:crate::geist::scenarios::study::Study},
        "bolt" => Bolt {occurrence:Bolt,history:Vec<BTreeMap<u64,BTreeSet<u64>>>,chosen:Option<u64>,
            length_mm:f64,grip_mm:f64,pocket_mm:f64,joint:Option<Box<Joint>>,assembly:Option<Box<Mounts>>},
        "replace-body" => ReplaceBody {body:Body,mass_kg:f64,inertia:[f64;3],center_m:[f64;3]},
        "beam" => Beam {grain_rad:f64,load_n:f64,length_m:f64,width_m:f64,depth_m:f64},
        "reach" => Reach {radius_m:f64,payload_kg:f64,acceleration_rad_s2:f64,limit_nm:f64},
    });
    let edits = crate::geist_owner_arguments!(Edit {
        "part" => Part {id:Id,value:Option<ecad::Part>},
        "module" => Module {id:Id,value:Option<ecad::Module>},
        "instance" => Instance {id:Id,value:Option<ecad::Instance>},
        "net" => Net {id:Id,value:Option<ecad::Net>},
        "wire" => Wire {id:Id,value:Option<ecad::Wire>},
        "copper" => Copper {id:Id,value:Option<ecad::Copper>},
        "outline" => Outline {min:Point,max:Point},
        "assign" => Assign {instance:Id,part:Id},
        "place" => Place {instance:Id,at:Point,quarter_turns:u8},
        "connect" => Connect {pin:Pin,net:Id},
        "disconnect" => Disconnect {pin:Pin},
        "route" => Route {route:routing::Route},
        "unroute" => Unroute {net:Id},
    });
    let prototype_commands = crate::geist_owner_arguments!(Command {
        "Seat" => Seat {instance:Id,pose:Seat},
        "Unseat" => Unseat {instance:Id},
        "Provisional" => Provisional {instance:Id,pose:Seat},
        "Cancel" => Cancel {instance:Id},
        "Attach" => Attach {id:Id,wire:Jumper},
        "Detach" => Detach {id:Id},
        "Reconnect" => Reconnect {id:Id,tip:Tip,hole:String},
        "Reshape" => Reshape {id:Id,bends:Vec<Point>,rgb:[u8;3]},
        "Solder" => Solder {ends:[String;2],connected:bool},
        "Rail" => Rail {group:String,split_at:Option<String>},
    });
    let fork_edits = crate::geist_owner_arguments!(LocalEdit {
        "ModelPin" => ModelPin {pin:String,model_pin:Option<String>},
        "Pad" => Pad {pin:String,pad:String},
        "Role" => Role {pin:String,role:Role},
        "Field" => Field {name:String,value:Option<String>},
    });
    json!({"method":METHOD.name, "operations":["board","prototype","catalogue-fork","die","bolt","replace-body","beam","reach","experiment"],
        "arguments":{"operations":operations,"edits":edits,"prototype_commands":prototype_commands,
            "fork_edits":fork_edits,"experiments":crate::geist::scenarios::study::arguments()},
        "prototype_commands":["Seat","Unseat","Provisional","Cancel","Attach","Detach","Reconnect","Reshape","Solder","Rail"],
        "fork_edits":["ModelPin","Pad","Role","Field"],
        "prototype":{"start":"Supply a saved source, its revision, a prototype_id, prototype_revision 1 and a command. To continue, include the returned prototype, prototype_revision and prototype_digest.",
            "command":{"Seat":{"instance":1,"pose":{"anchor_terminal":11,"anchor_hole":"bb.E1","quarter_turns":0}}},
            "jumper":{"ends":["bb.A1","socket.post1"],"bends":[],"rgb":[255,0,0]},
            "tips":["Start","End"]},
        "catalogue_fork":{"start":"Supply a saved source, its revision, the part ID, saved fork and fork_version. Continue from the returned document, fork and versions. The pinned catalogue remains unchanged.",
            "edit":{"ModelPin":{"pin":"1","model_pin":"K"}},
            "pad_swap":{"edit":{"Pad":{"pin":"1","pad":"2"}},"same_revision":[{"Pad":{"pin":"2","pad":"1"}}]},
            "roles":["Passive","Input","Output","PowerSource","Supply","ReferenceSource","Reference"]},
        "experiments":["drawing","area","experiment","transfer","trace","signals","crossing","contact","repair","contact_trace"],
        "fastener":{"joint_example":Joint::default(),
            "frame":"Bolt follows +z from the countersink throat. Measure grip and pocket from the throat. Place washers beyond the grip and the moving round lug beside the head.",
            "loads":"Single static friction interface with assumed preload. Thread strength and fatigue are outside this check."},
        "electrical":{"board_probe":"[net ID, circuit], terminals are instance.terminal in pin order",
            "die":"Supply a process and circuit, reference_ohm with tolerance_ohm, and circuit.reference_f with circuit.tolerance_f. A matching teaching sheet alone cannot pass electrical verification.",
            "response":"Lumped load with series resistance and parallel parasitic capacitance"},
        "edits":["part","module","instance","net","wire","copper","outline","assign","place",
            "connect","disconnect","route","unroute"],
        "capabilities":super::coverage(), "max_edits":1024, "max_pins":256, "max_nets":64})
}

// Internally tagged enums buffer fields before the tag is resolved. Restore
// JSON's numeric object-key decoder for native terminal and face IDs.
fn keyed<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned>(
    d: D,
) -> Result<T, D::Error> {
    serde_json::from_value(Value::deserialize(d)?).map_err(serde::de::Error::custom)
}

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "kebab-case", deny_unknown_fields)]
enum Request {
    Prototype {
        source: Value,
        revision: u64,
        source_digest: Option<String>,
        prototype_id: Id,
        prototype: Option<Value>,
        prototype_revision: u64,
        prototype_digest: Option<String>,
        command: Command,
    },
    CatalogueFork {
        source: Value,
        revision: u64,
        source_digest: Option<String>,
        part: Id,
        fork: Value,
        fork_version: u64,
        fork_digest: Option<String>,
        edit: LocalEdit,
        #[serde(default)]
        same_revision: Vec<LocalEdit>,
    },
    Board {
        source: Value,
        revision: u64,
        #[serde(default)]
        edits: Vec<Edit>,
        #[serde(default)]
        pins: Vec<Pin>,
        #[serde(default)]
        nets: BTreeSet<Id>,
        limits: rules::Limits,
        stackup: Option<routing::Stackup>,
        probe: Option<(Id, Circuit)>,
        source_digest: Option<String>,
    },
    Die {
        layout: Layout,
        process: Option<Process>,
        circuit: Option<Circuit>,
        reference_ohm: Option<f64>,
        tolerance_ohm: Option<f64>,
    },
    Experiment {
        #[serde(deserialize_with = "keyed")]
        study: crate::geist::scenarios::study::Study,
    },
    Bolt {
        occurrence: Bolt,
        #[serde(deserialize_with = "keyed")]
        history: Vec<BTreeMap<u64, BTreeSet<u64>>>,
        chosen: Option<u64>,
        length_mm: f64,
        grip_mm: f64,
        pocket_mm: f64,
        joint: Option<Box<Joint>>,
        assembly: Option<Box<Mounts>>,
    },
    ReplaceBody {
        body: Body,
        mass_kg: f64,
        inertia: [f64; 3],
        center_m: [f64; 3],
    },
    Beam {
        grain_rad: f64,
        load_n: f64,
        length_m: f64,
        width_m: f64,
        depth_m: f64,
    },
    Reach {
        radius_m: f64,
        payload_kg: f64,
        acceleration_rad_s2: f64,
        limit_nm: f64,
    },
}

// Keys are the document's own identities. A missing replacement means delete.
// The ECAD journal checks the complete graph once at the transaction boundary.
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
enum Edit {
    Part {
        id: Id,
        #[serde(default, deserialize_with = "keyed")]
        value: Option<ecad::Part>,
    },
    Module {
        id: Id,
        value: Option<ecad::Module>,
    },
    Instance {
        id: Id,
        value: Option<ecad::Instance>,
    },
    Net {
        id: Id,
        value: Option<ecad::Net>,
    },
    Wire {
        id: Id,
        value: Option<ecad::Wire>,
    },
    Copper {
        id: Id,
        value: Option<ecad::Copper>,
    },
    Outline {
        min: Point,
        max: Point,
    },
    Assign {
        instance: Id,
        part: Id,
    },
    Place {
        instance: Id,
        at: Point,
        quarter_turns: u8,
    },
    Connect {
        pin: Pin,
        net: Id,
    },
    Disconnect {
        pin: Pin,
    },
    Route {
        route: routing::Route,
    },
    Unroute {
        net: Id,
    },
}

fn update<T>(table: &mut BTreeMap<Id, T>, id: Id, value: Option<T>) -> Result<(), String> {
    if let Some(value) = value {
        table.insert(id, value);
    } else if table.remove(&id).is_none() {
        return Err(format!("Unknown object {id}"));
    }
    Ok(())
}

impl Edit {
    fn apply(self, d: &mut Design) -> Result<(), String> {
        match self {
            Self::Part { id, value } => update(&mut d.parts, id, value)?,
            Self::Module { id, value } => update(&mut d.modules, id, value)?,
            Self::Instance { id, value } => update(&mut d.instances, id, value)?,
            Self::Net { id, value } => update(&mut d.nets, id, value)?,
            Self::Wire { id, value } => update(&mut d.wires, id, value)?,
            Self::Copper { id, value } => update(&mut d.board.copper, id, value)?,
            Self::Outline { min, max } => {
                d.board.min = min;
                d.board.max = max;
            }
            Self::Assign { instance, part } => routing::assign(d, instance, part)?,
            Self::Place {
                instance,
                at,
                quarter_turns,
            } => routing::place(d, instance, at, quarter_turns)?,
            Self::Connect { pin, net } => d.connect(pin, net)?,
            Self::Disconnect { pin } => {
                if d.select(pin).and_then(|s| s.net).is_none() {
                    return Err("Pin is not connected".into());
                }
                d.disconnect(pin);
            }
            Self::Route { route } => {
                routing::route(d, &route)?;
            }
            Self::Unroute { net } => {
                if !d.nets.contains_key(&net) {
                    return Err("Unknown net".into());
                }
                routing::unroute(d, net);
            }
        }
        Ok(())
    }
}

fn measure(design: &Design, net: Id, stack: &routing::Stackup) -> Result<Value, String> {
    if !design.nets.contains_key(&net) {
        return Ok(Value::Null);
    }
    let connectivity = routing::connectivity(design, net)?;
    let forms = routing::inspect(design, net, stack)?;
    Ok(
        json!({"connected":connectivity.connected(),"islands":connectivity.islands,
        "unrouted":connectivity.unrouted(),"forms":forms}),
    )
}

fn evaluate(input: &[u8], params: &[u8]) -> Result<Vec<u8>, String> {
    if !params.is_empty() || input.len() > 32 << 20 {
        return Err("Supply one bounded engineering request".into());
    }
    let request: Request = serde_json::from_slice(input).map_err(|e| e.to_string())?;
    let result = match request {
        Request::Prototype {
            source, revision, source_digest, prototype_id, prototype,
            prototype_revision, prototype_digest, command,
        } => boards::Source::open(source, revision, source_digest)?.prototype(
            prototype_id, prototype, prototype_revision, prototype_digest, command,
        )?,
        Request::CatalogueFork {
            source, revision, source_digest, part, fork, fork_version, fork_digest, edit, same_revision,
        } => boards::Source::open(source, revision, source_digest)?.catalogue(
            part, fork, fork_version, fork_digest, edit, same_revision,
        )?,
        Request::Board {
            source,
            revision,
            edits,
            pins,
            nets,
            limits,
            stackup,
            probe,
            source_digest,
        } => {
            if pins.len() > 256 || nets.len() > 64 || edits.len() > 1024 {
                return Err("Split this board review into bounded changes".into());
            }
            let boards::Source { mut doc, hash } = boards::Source::open(source, revision, source_digest)?;
            let stack = stackup.unwrap_or(routing::Stackup::FR4);
            if stack.board_nm <= 0
                || stack.copper_nm <= 0
                || stack.plating_nm <= 0
                || stack.rise_k <= 0.
                || stack.permittivity <= 0.
            {
                return Err("Invalid board material or layer dimensions".into());
            }
            let mut reports = BTreeMap::new();
            for &net in &nets {
                reports.insert(net, json!({"before":measure(doc.design(),net,&stack)?}));
            }
            if !edits.is_empty() {
                doc.edit(revision, |design| {
                    for edit in edits {
                        edit.apply(design)?;
                    }
                    Ok(())
                })?;
            }
            for net in nets {
                let row = reports.get_mut(&net).ok_or("Lost net identity")?;
                row["after"] = measure(doc.design(), net, &stack)?;
                if row["before"].is_null() && row["after"].is_null() {
                    return Err(format!("Unknown net {net}"));
                }
            }
            let selected = pins
                .into_iter()
                .map(|p| routing::cross_select(doc.design(), p))
                .collect::<Result<Vec<_>, _>>()?;
            let check = rules::check(&doc, limits, &[])?;
            let response = probe.as_ref().map(|(net, circuit)| {
                super::process::board(doc.design(), *net, &stack, circuit)
            }).transpose()?;
            let reference_supplied = response.as_ref().is_some_and(|r|
                r.resistance_agrees.is_some() || r.capacitance_agrees.is_some());
            let electrical_pass = response.as_ref().is_some_and(|r| reference_supplied
                && r.resistance_agrees != Some(false) && r.capacitance_agrees != Some(false)
                && check.passes(&doc, limits));
            let after = doc.save()?;
            json!({"document":doc,"source_revision":revision,"revision":doc.revision(),
                "source_digest":hash,"digest":blake3::hash(&after).to_hex().to_string(),
                "stackup":stack,"nets":reports,"pins":selected,"limits":limits,
                "rules_pass":check.passes(&doc,limits),"findings":check.findings,
                "response":response, "reference_supplied":reference_supplied,"electrical_pass":electrical_pass,
                "fidelity":"Two-layer clearance and connectivity. Series tracks and vias with lumped plane capacitance. No network or fabrication qualification."})
        }
        Request::Experiment { study } => study.evaluate()?,
        Request::Die { layout, process, circuit, reference_ohm, tolerance_ohm } => {
            let (extraction, response) = match (&process, &circuit) {
                (Some(process), Some(circuit)) => {
                    let (sheet, response) = process.extract(&layout, circuit)?;
                    (sheet, Some(response))
                }
                (None, None) => (layout.extract()?, None),
                _ => return Err("A die response requires both a process deck and operating point".into()),
            };
            let value = response.as_ref().map_or(extraction.total_ohm, |r| r.series_ohm);
            let comparison = match (reference_ohm, tolerance_ohm) {
                (Some(r), Some(t)) if r > 0. && t >= 0. => Some(((value-r).abs(), t)),
                (None, None) => None,
                _ => return Err("Supply a positive reference with a nonnegative absolute tolerance".into()),
            };
            let agrees = comparison.map(|(e,t)| e <= t);
            let electrical_pass = response.as_ref().is_some_and(|r|
                agrees == Some(true) && r.capacitance_agrees == Some(true)
                    && r.resistance_agrees != Some(false));
            let status = match &response {
                None => "Missing process deck. Teaching sheet only.",
                Some(_) if agrees.is_none() => "Missing independent resistance reference.",
                Some(r) if r.capacitance_agrees.is_none() => "Missing independent parasitic reference.",
                Some(_) if electrical_pass => "Within supplied tolerances.",
                Some(_) => "Outside supplied tolerances.",
            };
            json!({"layout":layout, "process":process, "circuit":circuit, "response":response,
                "extraction":extraction,"reference_ohm":reference_ohm,"absolute_error_ohm":comparison.map(|v|v.0),
                "tolerance_ohm":tolerance_ohm,"matches_reference":agrees,
                "electrical_pass":electrical_pass, "status":status,
                "fidelity":"Two end bars, solved sheet cells and an optional declared stack with series vias and a lumped RC response."})
        }
        Request::Bolt {
            occurrence,
            history,
            chosen,
            length_mm,
            grip_mm,
            pocket_mm,
            joint,
            assembly,
        } => {
            let (updated, mass) =
                occurrence.rebuild(&history, chosen, length_mm, grip_mm, pocket_mm)?;
            let (fit, rebuild) = if let Some(source) = assembly {
                let joint = joint.as_deref().ok_or("Supply the selected mounting joint")?;
                let result = source.replace(&occurrence, &updated, grip_mm, pocket_mm, joint)?;
                let fit = result.products.iter().find(|p| p.bolt == updated)
                    .ok_or("The selected fastener no longer matches its mounting face")?.fit.clone();
                (Some(fit), Some(result))
            } else {
                (joint.map(|j|j.check(&updated,grip_mm,pocket_mm)).transpose()?, None)
            };
            let mut receipt = json!({"previous":occurrence,"occurrence":updated,"mass_kg":mass,"fit":fit,
                "fidelity":"Shank mass only. Optional seating, planar swept clearance and static friction under assumed preload."});
            if let Some(result) = rebuild {
                receipt["assembly"] = json!(result);
                receipt["fidelity"] = json!("Shank stock without kerf. Washer mass separate. Linear timber bending under end load and fastener weight. Planar sweep and static slip under assumed preload.");
            }
            receipt
        }
        Request::ReplaceBody {
            body,
            mass_kg,
            inertia,
            center_m,
        } => {
            let (updated, exchange) = body.replace(mass_kg, inertia, center_m)?;
            json!({"previous":body,"body":updated,"exchange_j":exchange})
        }
        Request::Beam {
            grain_rad,
            load_n,
            length_m,
            width_m,
            depth_m,
        } => {
            let deflection = cantilever_deflection(grain_rad, load_n, length_m, width_m, depth_m)?;
            if !deflection.is_finite() {
                return Err("Deflection exceeds model range".into());
            }
            json!({"deflection_m":deflection,"fidelity":"Linear elastic cantilever"})
        }
        Request::Reach {
            radius_m,
            payload_kg,
            acceleration_rad_s2,
            limit_nm,
        } => {
            json!(reach(radius_m, payload_kg, acceleration_rad_s2, limit_nm)?)
        }
    };
    let bytes = serde_json::to_vec(&result).map_err(|e| e.to_string())?;
    if bytes.len() > 32 << 20 {
        return Err("Request fewer simultaneous measurements".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editable_native_board_round_trips_as_a_worker_candidate() {
        let source: Value =
            serde_json::from_slice(include_bytes!("../../../../ecad/tests/fixtures/b43.json"))
                .unwrap();
        let id = source["design"]["instances"]
            .as_object()
            .unwrap()
            .keys()
            .next()
            .unwrap()
            .clone();
        let mut instance = source["design"]["instances"][&id].clone();
        instance["label"] = json!("An independently named occurrence");
        let mut request = json!({"operation":"board","source":source,"revision":source["revision"],
            "edits":[{"op":"part","id":1,"value":source["design"]["parts"]["1"]},
                     {"op":"instance","id":id.parse::<u64>().unwrap(),"value":instance}],
            "limits":{"clearance":200000,"min_width":200000,"min_drill":250000,"min_ring":100000,"edge":300000}});
        let run = |value: &Value| evaluate(&serde_json::to_vec(value).unwrap(), &[]);
        let answer: Value = serde_json::from_slice(&run(&request).unwrap()).unwrap();
        assert_ne!(answer["source_digest"], answer["digest"]);
        let saved = Document::reopen(&serde_json::to_vec(&answer["document"]).unwrap()).unwrap();
        assert_eq!(
            saved.design().instances[&id.parse().unwrap()].label,
            "An independently named occurrence"
        );
        request["source"] = answer["document"].clone();
        assert!(run(&request).is_err());
    }

    #[test]
    fn fastener_maps_a_numeric_face_through_the_tagged_request() {
        let request = json!({"operation":"bolt","occurrence":{"occurrence":1,"face":6,"length_mm":10.0,
            "radius_mm":2.0,"density_kg_m3":7800.0},"history":[{"6":[8]}],
            "length_mm":12.0,"grip_mm":9.0,"pocket_mm":15.0});
        let bytes = evaluate(&serde_json::to_vec(&request).unwrap(), &[]).unwrap();
        let response: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(response["occurrence"]["face"], 8);
    }

    #[test]
    fn extraction_reports_both_reference_match_and_disagreement() {
        let mut input = json!({"operation":"die","layout":Layout::default(),"reference_ohm":504.0,"tolerance_ohm":0.001});
        let run = |value: &Value| -> Value {
            serde_json::from_slice(&evaluate(&serde_json::to_vec(value).unwrap(), &[]).unwrap())
                .unwrap()
        };
        assert_eq!(run(&input)["matches_reference"], true);
        assert_eq!(run(&input)["electrical_pass"], false);
        input["reference_ohm"] = json!(505.0);
        assert_eq!(run(&input)["matches_reference"], false);
    }

    #[test]
    fn die_acceptance_requires_the_stack_and_both_independent_references() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../../tests/fixtures/geist/v1/die-process.json"))
                .unwrap();
        let run = |input: &Value| evaluate(&serde_json::to_vec(input).unwrap(), &[]);
        let report = |input: &Value| serde_json::from_slice::<Value>(&run(input).unwrap()).unwrap();
        let result = report(&fixture);
        // Five squares at 101 ohms plus 4 ohms of contacts and 0.5 ohms of vias.
        assert_eq!(result["extraction"]["area_nm2"], 50_000);
        assert_eq!(result["response"]["series_ohm"], 509.5);
        assert_eq!(result["electrical_pass"], true);
        let mut open = fixture.clone();
        open["process"]["vias"].as_array_mut().unwrap().pop();
        assert!(run(&open).is_err());
        let mut missing = fixture.clone();
        missing["circuit"]["reference_f"] = Value::Null;
        missing["circuit"]["tolerance_f"] = Value::Null;
        assert_eq!(report(&missing)["electrical_pass"], false);
        let mut mismatched = fixture;
        mismatched["circuit"]["reference_f"] = json!(5.0e-17);
        let failed = report(&mismatched);
        assert_eq!(failed["matches_reference"], true);
        assert_eq!(failed["response"]["capacitance_agrees"], false);
        assert_eq!(failed["electrical_pass"], false);
    }
}
