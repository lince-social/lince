use lince_content::vocab::{AreaDestination, AreaNavigation, AreaVelocity, HostedArrival};

#[derive(Clone, Copy)]
pub enum Field {
    Destination,
    Linear,
    Angular,
    Rotation,
}

pub const FIELDS: [(&str, Field); 4] = [
    ("area.navigation.destination", Field::Destination),
    ("area.navigation.linear", Field::Linear),
    ("area.navigation.angular", Field::Angular),
    ("area.navigation.rotation", Field::Rotation),
];

fn vector(text: &str) -> Option<[f64; 3]> {
    let mut words = text.split_whitespace();
    let mut result = [0.0; 3];
    for value in &mut result {
        *value = words.next()?.parse().ok()?;
        if !(-1_000_000.0..=1_000_000.0).contains(value) {
            return None;
        }
    }
    words.next().is_none().then_some(result)
}

fn operation(text: &str) -> (&str, &str) {
    text.split_once(char::is_whitespace)
        .map_or((text, ""), |(op, rest)| (op, rest.trim()))
}

fn velocity(text: &str) -> Option<AreaVelocity> {
    let (op, rest) = operation(text);
    let amount = vector(rest)?;
    match op {
        "add" => Some(AreaVelocity::Add(amount)),
        "subtract" => Some(AreaVelocity::Subtract(amount)),
        "multiply" => Some(AreaVelocity::Multiply(amount)),
        "divide" if !amount.contains(&0.0) => Some(AreaVelocity::Divide(amount)),
        _ => None,
    }
}

fn destination(text: &str) -> Option<AreaDestination> {
    let (op, rest) = operation(text);
    match op {
        "organ" => {
            let (organ, rest) = operation(rest);
            let (target, point) = operation(rest);
            let valid = |id: &str| {
                !id.is_empty()
                    && id.len() <= 128
                    && id
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
            };
            if !valid(organ) || !valid(target) {
                return None;
            }
            Some(AreaDestination::Hosted(
                HostedArrival {
                    organ: organ.into(),
                    target: target.into(),
                    position: vector(point)?,
                }
                .into(),
            ))
        }
        "workspace" => {
            let (uid, point) = operation(rest);
            if uid.len() != 26
                || uid.as_bytes()[0] > b'7'
                || !uid
                    .bytes()
                    .all(|c| b"0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(&c.to_ascii_uppercase()))
            {
                return None;
            }
            Some(AreaDestination::Workspace(
                uid.to_ascii_uppercase().into(),
                vector(point)?,
            ))
        }
        "position" => vector(rest).map(AreaDestination::Position),
        "offset" => vector(rest).map(AreaDestination::Offset),
        "area" if !rest.is_empty() && rest.chars().count() <= super::MAX_NAME => {
            Some(AreaDestination::Area(rest.into()))
        }
        _ => None,
    }
}

fn show_vector([x, y, z]: [f64; 3]) -> String {
    format!("{x} {y} {z}")
}

fn show_velocity(effect: AreaVelocity) -> String {
    let (op, amount) = match effect {
        AreaVelocity::Add(v) => ("add", v),
        AreaVelocity::Subtract(v) => ("subtract", v),
        AreaVelocity::Multiply(v) => ("multiply", v),
        AreaVelocity::Divide(v) => ("divide", v),
    };
    format!("{op} {}", show_vector(amount))
}

impl Field {
    pub fn label(self) -> &'static str {
        match self {
            Self::Destination => "Destination",
            Self::Linear => "Linear velocity",
            Self::Angular => "Angular velocity",
            Self::Rotation => "Fixed rotation",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Self::Destination => {
                "Enter position X Y Z, offset X Y Z, workspace ULID X Y Z, organ HOST WORKSPACE X Y Z, or area followed by its unique name."
            }
            Self::Linear => {
                "Enter add, subtract, multiply, or divide followed by X Y Z values, in units per second for addition and subtraction."
            }
            Self::Angular => {
                "Enter add, subtract, multiply, or divide followed by X Y Z values, in degrees per second for addition and subtraction."
            }
            Self::Rotation => "Enter yaw, pitch and roll in degrees, separated by spaces.",
        }
    }

    pub fn read(self, nav: &AreaNavigation) -> String {
        match self {
            Self::Destination => match &nav.destination {
                Some(AreaDestination::Hosted(link)) => format!(
                    "organ {} {} {}",
                    link.organ,
                    link.target,
                    show_vector(link.position)
                ),
                Some(AreaDestination::Workspace(uid, v)) => {
                    format!("workspace {uid} {}", show_vector(*v))
                }
                Some(AreaDestination::Position(v)) => format!("position {}", show_vector(*v)),
                Some(AreaDestination::Offset(v)) => format!("offset {}", show_vector(*v)),
                Some(AreaDestination::Area(name)) => format!("area {name}"),
                None => String::new(),
            },
            Self::Linear => nav.linear.map(show_velocity).unwrap_or_default(),
            Self::Angular => nav.angular.map(show_velocity).unwrap_or_default(),
            Self::Rotation => nav.rotation.map(show_vector).unwrap_or_default(),
        }
    }

    pub fn write(self, nav: &mut AreaNavigation, value: &str) -> bool {
        let value = value.trim();
        match self {
            Self::Destination => assign(&mut nav.destination, value, destination),
            Self::Linear => assign(&mut nav.linear, value, velocity),
            Self::Angular => assign(&mut nav.angular, value, velocity),
            Self::Rotation => assign(&mut nav.rotation, value, vector),
        }
    }
}

fn assign<T>(field: &mut Option<T>, value: &str, parse: fn(&str) -> Option<T>) -> bool {
    let parsed = parse(value);
    if parsed.is_none() && !value.is_empty() {
        return false;
    }
    *field = parsed;
    true
}

#[test]
fn workspace_position_requires_a_stable_id_and_finite_point() {
    let mut nav = AreaNavigation::default();
    let value = "workspace 01ARZ3NDEKTSV4RRFFQ69G5FAV 12 -5 0";
    assert!(Field::Destination.write(&mut nav, value));
    assert!(!Field::Destination.write(&mut nav, "workspace 5 0 0 0"));
    assert!(!Field::Destination.write(&mut nav, "workspace 01ARZ3NDEKTSV4RRFFQ69G5FAV 0 NaN 0"));
    assert_eq!(Field::Destination.read(&nav), value);
}

#[test]
fn hosted_arrival_preserves_record_ids_and_refuses_bad_coordinates() {
    let mut nav = AreaNavigation::default();
    let value = "organ r_host r_workspace 12 -5 0";
    assert!(Field::Destination.write(&mut nav, value));
    for bad in [
        "organ r_host 0 0 0",
        "organ r_host r_workspace 0 1e10 2",
        "organ r_host r_workspace 0 0 0 extra",
        "organ /other r_workspace 0 0 0",
    ] {
        assert!(!Field::Destination.write(&mut nav, bad));
    }
    assert_eq!(Field::Destination.read(&nav), value);
}
