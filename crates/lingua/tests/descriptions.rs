#[test]
fn fenced_braces_preserve_the_body_and_following_records() {
    for fence in ["```", "~~~", "   ```", "   ~~~"] {
        let body = format!(
            "Before.\n{fence}bash\ncat <<EOF\nfoo.com {{\n    reverse_proxy 127.0.0.1:6174\n}}\nEOF\n{fence}\nAfter.\n"
        );
        let source = format!(
            "Installation (@installation: 0) {{\n{body}}}\nNext (@next: 0) {{\nNext body.\n}}\n"
        );
        let (identified, minted) = lingua::ensure_uids(&source).unwrap();
        assert_eq!(minted.len(), 2);
        let document = lingua::parse(&identified).unwrap();
        let projected = lingua::project(&document).unwrap();
        assert_eq!(projected.records.len(), 2);
        assert_eq!(projected.records[0].body, body);
        assert_eq!(projected.records[1].body, "Next body.\n");
        assert_eq!(lingua::canonicalize(&identified).unwrap(), identified);
        assert!(lingua::ensure_uids(&identified).unwrap().1.is_empty());
    }
}

#[test]
fn adjacent_records_with_fences_keep_their_own_boundaries() {
    for fence in ["```", "~~~", "   ```", "   ~~~"] {
        let body = format!("{fence}text\nAn example.\n{fence}\n");
        let source = format!("First (0) {{\n{body}}}\nSecond (0) {{\n{body}}}\n");
        let (identified, _) = lingua::ensure_uids(&source).unwrap();
        let projected = lingua::project(&lingua::parse(&identified).unwrap()).unwrap();
        assert_eq!(projected.records.len(), 2);
        assert_eq!(projected.records[0].body, body);
        assert_eq!(projected.records[1].body, body);
    }
}

#[test]
fn bundled_lince_document_can_receive_identities_and_be_projected() {
    let source = include_str!("../../../institute/trails/Lince.lingua");
    let (identified, _) = lingua::ensure_uids(source).unwrap();
    let projected = lingua::project(&lingua::parse(&identified).unwrap()).unwrap();
    let installation = projected
        .records
        .iter()
        .find(|record| record.slug.as_deref() == Some("installation"))
        .unwrap();
    assert!(installation.body.contains("\n}\nEOF\n"));
    assert!(
        projected
            .records
            .iter()
            .any(|record| record.slug.as_deref() == Some("record"))
    );
}

#[test]
fn formatting_a_command_preserves_its_wrapper_and_newline_convention() {
    for header in ["", ", is #report", ", is #command"] {
        let language = if header == ", is #command" {
            "lingua"
        } else {
            "lingua-command"
        };
        for marker in ["", " no-eol"] {
            let text = format!(
                "Olá (@sample: 0{header}) {{\n~~~{language}{marker}\nprint(  42  );\n~~~\n}}\n"
            );
            let program = lingua::parse_program(&text, true).unwrap();
            assert_eq!(program.source.ends_with('\n'), marker.is_empty());
            let formatted = program.formatted().unwrap();
            assert_eq!(formatted, text.replace("print(  42  );", "print(42);"));
            assert_eq!(
                lingua::parse_program(&formatted, true)
                    .unwrap()
                    .formatted()
                    .unwrap(),
                formatted
            );
        }
    }
    let lesson = "Lesson (@lesson: 0, is #report) {\n~~~lingua\nprint(  42  );\n~~~\n}\n";
    assert_eq!(lingua::parse_program(lesson, true).unwrap().source, lesson);
}

#[test]
fn program_errors_point_to_the_original_line_in_the_file() {
    let text = "oops (@example: 0) {\n~~~lingua-command no-eol\nprint(\"Olá\");\noops\n~~~\n}\n";
    let error = lingua::parse_program(text, true).unwrap_err();
    assert_eq!(error.offset(), text.rfind("oops").unwrap());
    assert_eq!(lingua::parse_program(text, false).unwrap().source, text);
}
