//! Editable starting documents for the native Engineering panel. They use the
//! public worker input format, including the same references as the reviewer.

use super::{joint::Joint, layout::Layout, process::Probe};
use serde_json::{Value, json};

/// Two 8 mm traces from J1 to R1. Shift only the resistor 1 mm to the
/// right and extend both tracks, retaining the same schematic and pins.
pub fn board() -> Value {
    let terminal = |pin: &str, y: i64| {
        json!({
            "label":pin,"pin":pin,"pad":pin,"model_pin":pin,"role":"Passive",
            "required":true,"symbol_at":[0,y],"offset":[0,y],
            "diameter":1_000_000,"drill":400_000,"side":"Both"
        })
    };
    let part = |symbol: &str| {
        json!({
            "library":"Teaching board","version":"1","symbol":symbol,
            "footprint":"PTH_4mm","license":"CC0-1.0",
            "terminals":{"1":terminal("1",0),"2":terminal("2",4_000_000)}
        })
    };
    let instance = |id: u64, label: &str, x: i64| {
        json!({"part":id,"module":1,"label":label,"quarter_turns":0,
            "board_at":[x,2_000_000],"schematic_at":[x,2_000_000]})
    };
    let pin = |instance: u64, terminal: u64| json!({"instance":instance,"terminal":terminal});
    let net = |name: &str, n: u64| json!({"name":name,"pins":[pin(1,n),pin(2,n)]});
    let trace = |n: u64, y: i64| {
        json!({"net":n,"at":[2_000_000,y],
            "shape":{"Track":{"end":[10_000_000,y],"side":"Top","width":300_000}}})
    };
    let reroute = |n: u64, y: i64| {
        json!({"op":"route","route":{"net":n,"from":[2_000_000,y],
            "steps":[{"Track":{"to":[11_000_000,y],"side":"Top","width":300_000}}]}})
    };
    // Independent reference for the changed 9 mm signal trace. One ounce
    // of copper on 1.6 mm FR4, neglecting pad and via fringing.
    let resistance = 1.724e-8 * 0.009 / (0.0003 * 0.000035);
    let capacitance = 8.8541878128e-12 * 4.5 * 0.009 * 0.0003 / 0.0016;
    json!({
        "operation":"board","revision":1,
        "source":{"id":1,"schema":1,"revision":1,"design":{
            "parts":{"1":part("Connector"),"2":part("Resistor")},
            "instances":{"1":instance(1,"J1",2_000_000),"2":instance(2,"R1",10_000_000)},
            "modules":{"1":{"parent":null,"ports":{}}},
            "nets":{"1":net("Signal",1),"2":net("Return",2)},
            "wires":{
                "1":{"net":1,"path":[[2_000_000,2_000_000],[10_000_000,2_000_000]]},
                "2":{"net":2,"path":[[2_000_000,6_000_000],[10_000_000,6_000_000]]}
            },
            "board":{"min":[0,0],"max":[15_000_000,8_000_000],
                "copper":{"1":trace(1,2_000_000),"2":trace(2,6_000_000)}}
        }},
        "edits":[{"op":"unroute","net":1},{"op":"unroute","net":2},
            {"op":"place","instance":2,"at":[11_000_000,2_000_000],"quarter_turns":0},
            reroute(1,2_000_000),reroute(2,6_000_000)],
        "nets":[1,2],"pins":[pin(2,1),pin(2,2)],
        "limits":{"clearance":200_000,"min_width":200_000,"min_drill":250_000,
            "min_ring":100_000,"edge":300_000},
        "probe":[1,{"terminals":["1.1","2.1"],"source_v":1.0,"source_ohm":50.0,
            "load_ohm":10_000.0,"frequency_hz":1_000_000.0,"elapsed_s":1e-9,
            "reference_ohm":resistance,"tolerance_ohm":1e-9,
            "reference_f":capacitance,"tolerance_f":1e-19}]
    })
}

/// At the sheet's reference temperature the strip is 500 Ω. Two contacts
/// add 4 Ω. The vias are ideal conductors with 1 fF of capacitance each.
pub fn die() -> Value {
    let Probe { mut process, mut circuit } = Probe::five_squares();
    process.name = "Five squares at the reference temperature".into();
    process.temperature_k = process.reference_temperature_k;
    process.via_ohm = 0.;
    process.via_f = 1e-15;
    circuit.reference_ohm = Some(504.);
    circuit.tolerance_ohm = Some(1e-3);
    circuit.reference_f = Some(2.05e-15);
    circuit.tolerance_f = Some(1e-18);
    json!({"operation":"die","layout":Layout::default(),
        "reference_ohm":circuit.reference_ohm,"tolerance_ohm":circuit.tolerance_ohm,
        "process":process,"circuit":circuit})
}

pub fn fastener() -> Value {
    let bolt = super::Bolt {
        occurrence: 1, face: 6, length_mm: 10., radius_mm: 3., density_kg_m3: 7800.,
    };
    json!({
        "operation":"bolt",
        "occurrence":bolt,
        "assembly":super::mounts::Mounts::pair(&bolt,9.,15.),
        "history":[{"6":[7,8]}],"chosen":8,"joint":Joint::default(),
        "length_mm":12.0,"grip_mm":9.0,"pocket_mm":15.0
    })
}
