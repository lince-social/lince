pub(crate) use lince_circuit_review::erc::*;

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ecad::kicad::symbol::ElectricalType as E;

    fn pin(name: &str, role: E) -> Pin {
        Pin {
            name: name.to_owned(),
            part: name.split('.').next().unwrap_or(name).to_owned(),
            role,
            source: None,
            resistor: false,
            max_volts: None,
            limit_source: None,
            exception: None,
        }
    }

    fn net(names: &[&str], pins: Vec<Pin>) -> Net {
        Net {
            names: names.iter().map(|n| (*n).to_owned()).collect(),
            pins,
        }
    }

    #[test]
    fn pull_up_requires_a_resistor_reaching_a_different_supply_net() {
        let resistor = |name: &str| Pin { resistor: true, ..pin(name, E::Passive) };
        let bus = net(&["SDA"], vec![
            pin("U1.2", E::OpenCollector), pin("J1.2", E::Passive), resistor("R1.1")
        ]);
        for rail in ["GND", "SENSE", "+0V"] {
            let issue = check(&[bus.clone(), net(&[rail], vec![resistor("R1.2")])]);
            assert!(issue.iter().any(|f| f.rule == "missing pull-up" && f.pins == ["U1.2"]));
        }
        let supply = net(&["/pod/+3V3"], vec![resistor("R1.2")]);
        assert!(check(&[bus.clone(), supply.clone()]).is_empty());
        let mut unrelated = bus;
        unrelated.pins[2].part = "/other/R1".into();
        assert!(check(&[unrelated, supply]).iter().any(|f| f.rule == "missing pull-up"));
    }

    #[test]
    fn supply_rules_read_a_scoped_label_without_renaming_its_net() {
        assert!(is_return("/GND"));
        assert_eq!(supply_volts("/+3V3"), Some(3.3));
        assert_eq!(supply_volts("/branch/+5V"), Some(5.));
    }

    #[test]
    fn each_rule_names_its_pins_and_an_exception_keeps_its_basis() {
        let source = |n: &str, positive: bool| Pin {
            source: Some(positive),
            ..pin(n, E::Passive)
        };
        let healthy = vec![
            net(&["+5V"], vec![source("V1.1", true), pin("U1.8", E::PowerIn)]),
            net(&["GND"], vec![source("V1.2", false), pin("U1.4", E::PowerIn)]),
            net(&[], vec![pin("U1.1", E::Output), pin("R1.1", E::Passive)]),
        ];
        assert!(check(&healthy).is_empty(), "{:?}", check(&healthy));

        let broken = vec![
            net(&["+3V3"], vec![pin("U2.8", E::PowerIn)]),
            net(&["OUT"], vec![pin("U1.1", E::Output), pin("U3.1", E::Output)]),
            net(&["IN"], vec![pin("U4.2", E::Input)]),
            net(&["SDA"], vec![pin("U5.3", E::OpenCollector), pin("U6.3", E::Input)]),
            net(&["+5V", "+3V3"], vec![pin("C1.1", E::Passive)]),
        ];
        let found = check(&broken);
        let rule = |r: &str| found.iter().filter(|f| f.rule == r).collect::<Vec<_>>();
        assert_eq!(rule("missing supply")[0].pins, vec!["U2.8"]);
        assert_eq!(rule("conflicting drivers")[0].pins, vec!["U1.1", "U3.1"]);
        assert!(rule("incompatible pin roles").iter().any(|f| f.pins == vec!["U4.2"]));
        assert_eq!(rule("missing pull-up")[0].pins, vec!["U5.3"]);
        assert!(rule("voltage domains")[0].why.contains("3.3 V and 5 V"));
        assert!(rule("missing return path").iter().any(|f| f.pins == vec!["U2.8"]));

        let excused = vec![net(
            &["IN"],
            vec![Pin {
                exception: Some("driven by the test fixture through J9".into()),
                ..pin("U4.2", E::Input)
            }],
        )];
        let said = text(&check(&excused));
        assert!(said.starts_with("0 open finding(s)"), "{said}");
        assert!(said.contains("excused: driven by the test fixture through J9"), "{said}");

        let mut substituted = healthy.clone();
        substituted[0].pins[1].max_volts = Some(3.6);
        let found = check(&substituted);
        assert!(found.iter().any(|f| f.rule == "voltage domains" && f.pins == vec!["U1.8"]));
        assert_eq!(supply_volts("+3V3"), Some(3.3));
        assert_eq!(supply_volts("12V"), Some(12.0));
        assert_eq!(supply_volts("VCC"), None);
    }
}
