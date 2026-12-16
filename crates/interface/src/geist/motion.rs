//! Convert only the fields used by the selected action. The bench still
//! validates the occurrence, travel and current clearance before execution.
use lince_laboratory::geist::control::scene::motion::Program;
use serde_json::{Value, json};

pub(super) enum Field {
    Position(usize),
    Turn,
    Duration,
    Impulse,
    Floor,
}

pub(super) fn program(kind: usize, selection: String, read: impl Fn(Field) -> String)
    -> Result<Value, String>
{
    if selection.trim().is_empty() {
        return Err("Choose an occurrence on the bench".into());
    }
    let number = |field, min: f64, max: f64, unit: &str| {
        read(field).trim().parse::<f64>().ok()
            .filter(|x| (min..=max).contains(x))
            .ok_or_else(|| format!("Choose a value between {min} and {max} {unit}"))
    };
    let mut cues = vec![];
    let mut settings = json!({});
    let (period_ns, periods) = if kind == 1 {
        let upward = number(Field::Impulse, 0., 12., "N·s")?;
        let floor = number(Field::Floor, -1e5, 1e5, "m for the floor height")?;
        cues.push(json!({"id":1,"selection":0,"at_ns":0,
            "operation":{"add_momentum":{"space":"world","offset_m":[0,0,0],"impulse_ns":[0,0,upward]}}}));
        settings = json!({"max_impulse_ns":12,"body":{"mass_kg":12},"gravity_m_s2":[0,0,-9.81],
            "program":{"floor_z_m":floor}});
        (1_000_000u64, 300u64)
    } else {
        let (points, angle, span) = match kind {
            0 => {
                let limits = Program::default();
                let axis = |i| number(Field::Position(i), -1e5, 1e5, "m");
                let turn = limits.max_turn_rad.to_degrees();
                let degrees = number(Field::Turn, -turn, turn, "degrees")?;
                let seconds = number(Field::Duration, 0.001, limits.max_duration_ns as f64 / 1e9, "s")?;
                (vec![[axis(0)?, axis(1)?, axis(2)?]], degrees.to_radians(),
                    (seconds * 1e9).round() as u64)
            }
            2 => (vec![[2.,0.,1.],[0.,2.,1.],[0.,0.,1.]], std::f64::consts::TAU/3., 4_000_000_000u64),
            _ => return Err("Choose a motion action".into()),
        };
        for (i,point) in points.iter().enumerate() {
            cues.push(json!({"id":i+1,"selection":0,"at_ns":span*i as u64,
                "operation":{"move_object":{"coordinates_m":point,"axis":[0,0,1],"angle_rad":angle,
                    "duration_ns":span,"space":"world","relative":false,"release":"rest","interpolation":"linear"}}}));
        }
        (20_000_000u64, (span*points.len() as u64).div_ceil(20_000_000))
    };
    settings["program"]["cues"] = Value::Array(cues);
    Ok(json!({"selection":selection,"settings":settings,"simulate":true,
        "period_ns":period_ns,"periods":periods}))
}

#[test]
fn action_fields_are_independent_and_converted_to_owner_units() {
    let impulse = |value: &str, floor: &str| program(1, "part".into(), |field| match field {
        Field::Impulse => value.into(),
        Field::Floor => floor.into(),
        _ => panic!("Impulse read a move field"),
    });
    let jump = impulse("12","1").unwrap();
    assert_eq!(jump["settings"]["program"]["floor_z_m"],1.);
    assert_eq!(impulse("1","-0.25").unwrap()["settings"]["program"]["floor_z_m"],-0.25);
    assert_eq!(jump["settings"]["program"]["cues"][0]["operation"]["add_momentum"]["impulse_ns"],
        json!([0,0,12.0]));
    for bad in ["", "NaN", "inf", "-0.1", "12.1"] {
        assert!(impulse(bad,"0").is_err());
    }
    for bad in ["", "  ", "one", "1m", "inf", "-inf", "NaN", "-100001", "100001"] {
        assert!(impulse("12",bad).is_err());
    }
    let path = program(2, "part".into(), |_| panic!("Fixed path read a manual input")).unwrap();
    assert_eq!(path["settings"]["program"]["cues"].as_array().unwrap().len(), 3);
    assert_eq!(path["periods"], 600);
    let pose = |angle: &str, duration: &str| program(0, "part".into(), |field| match field {
        Field::Position(i) => ["0.1", "-1.2", "3"][i].into(),
        Field::Turn => angle.into(),
        Field::Duration => duration.into(),
        Field::Impulse | Field::Floor => panic!("Move object read an impulse field"),
    });
    let movement = pose("-180", "0.125").unwrap();
    let request = &movement["settings"]["program"]["cues"][0]["operation"]["move_object"];
    assert_eq!(request["coordinates_m"], json!([0.1,-1.2,3.0]));
    assert_eq!(request["angle_rad"], -std::f64::consts::PI);
    assert_eq!(request["duration_ns"], 125_000_000);
    assert!(pose("360", "60").is_ok());
    assert!(pose("361", "1").is_err());
    assert!(pose("1", "60.01").is_err());
    assert!(pose("1", "0").is_err());
    assert!(program(2, " ".into(), |_| unreachable!()).is_err());
}
