pub(crate) use lince_circuit_review::values::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_readings_are_shown_only_where_they_differ() {
        assert_eq!(
            interpretations("1M", "Ω").as_deref(),
            Some(
                "1M: a Lince value field reads it as 1000000 Ω; the passive SPICE reader \
                 (spice-passive/1) reads it as 0.001 Ω"
            )
        );
        assert_eq!(
            interpretations("1Meg", "Ω").as_deref(),
            Some(
                "1Meg: a Lince value field does not read it as a value in Ω; the passive SPICE \
                 reader (spice-passive/1) reads it as 1000000 Ω"
            )
        );
        assert_eq!(
            interpretations("1F", "F").as_deref(),
            Some(
                "1F: a Lince value field reads it as 1 F; the passive SPICE reader \
                 (spice-passive/1) reads it as 0.000000000000001 F"
            )
        );
        assert_eq!(interpretations("10k", "Ω"), None);
        assert_eq!(interpretations("4.7u", "F"), None);
        assert_eq!(interpretations("1 MΩ", "Ω"), None);
    }

    #[test]
    fn the_import_preview_names_both_readings_of_an_ambiguous_value() {
        let source = "* legs\n.SUBCKT legs top mid bot\nR1 top mid 1M\nR2 mid bot 1k\n.ENDS legs\n";
        assert_eq!(
            spice_preview(source),
            [
                "the passive SPICE reader admits subcircuit legs with ports top, mid, bot",
                "R1 1M: the passive SPICE reader takes 0.001 Ω · both readings differ: 1M: a \
                 Lince value field reads it as 1000000 Ω; the passive SPICE reader \
                 (spice-passive/1) reads it as 0.001 Ω",
                "R2 1k: the passive SPICE reader takes 1000 Ω",
            ]
        );
        let control = ".SUBCKT x a b\nR1 a b 1k\n.tran 1u 1m\n.ENDS x\n";
        let preview = spice_preview(control);
        assert!(
            preview[0].starts_with("the passive SPICE reader refuses it: line 3"),
            "{preview:?}"
        );
        assert_eq!(preview[1], "R1 1k: the passive SPICE reader takes 1000 Ω");
    }

    #[test]
    fn a_member_is_previewed_by_its_path() {
        assert_eq!(
            member_preview(
                "experiments/legs.cir",
                b".SUBCKT legs a b\nR1 a b 10k\n.ENDS\n"
            ),
            "experiments/legs.cir · the passive SPICE reader admits subcircuit legs with ports a, \
             b\nR1 10k: the passive SPICE reader takes 10000 Ω"
        );
        assert_eq!(
            member_preview("experiments/x.cir", &[0xff, 0xfe]),
            "experiments/x.cir is not text, so it is no SPICE source."
        );
        let broken = member_preview("electronics/parts/Diodes/LED-RED-0603/fork.json", b"{}");
        assert!(
            broken.starts_with(
                "electronics/parts/Diodes/LED-RED-0603/fork.json is not a kept part's fork: "
            ),
            "{broken}"
        );
    }

    #[test]
    fn a_typed_value_needs_its_unit_and_shows_its_quantity() {
        assert_eq!(
            reading("Track resistance", "10 kΩ"),
            Ok((
                "track_ohm",
                10_000.0,
                "Track resistance: 10 kΩ is 10000 Ω".to_owned()
            ))
        );
        assert_eq!(
            reading("Track resistance", "1 MΩ").map(|r| r.1),
            Ok(1_000_000.0)
        );
        let bare = reading("Track resistance", "1M").expect_err("no unit");
        assert!(bare.contains("needs an explicit unit"), "{bare}");
        assert!(
            bare.contains("a Lince value field reads it as 1000000 Ω")
                && bare.contains("reads it as 0.001 Ω"),
            "{bare}"
        );
        assert!(reading("Track resistance", "5 V").is_err());
        assert_eq!(reading("Control position", "50 %").map(|r| r.1), Ok(0.5));
        assert_eq!(reading("Control position", "0.25").map(|r| r.1), Ok(0.25));
        assert!(reading("Control position", "1.5").is_err());
        assert_eq!(reading("Shaft angle", "180°").map(|r| r.1), Ok(180.0));
        assert_eq!(reading("Shaft angle", "90 deg").map(|r| r.1), Ok(90.0));
        assert_eq!(
            reading("Shaft angle", "180"),
            Err("Shaft angle: 180 states no unit; write degrees, such as 180°".to_owned())
        );
    }
}
