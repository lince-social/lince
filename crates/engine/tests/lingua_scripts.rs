#[tokio::test]
async fn importing_a_script_rejects_the_file_before_importing_its_records() {
    let engine = engine::Engine::open_memory().await.unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("script.lingua");
    let source = "print(query_command(@never-run));\nNever import (@never-import-script: 7) {\nData mixed with executable statements.\n}\n";
    std::fs::write(&path, source).unwrap();
    let report = engine
        .import_lingua_directory(directory.path())
        .await
        .unwrap();
    assert_eq!(report.conflicts.len(), 1);
    assert!(report.conflicts[0].reason.contains("do not execute"));
    assert!(
        store::records::resolve(&engine.store.pool, "never-import-script")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), source);
}

#[tokio::test]
async fn only_an_explicit_command_is_a_script_and_import_cannot_retype_it() {
    let engine = engine::Engine::open_memory().await.unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("lesson.lingua");
    let program = nucleus::new_uid("r");
    let lesson = nucleus::new_uid("r");
    let block = "```lingua\nprint(\n```";
    let text = format!(
        "Lesson (@lesson: 0) {{ {lesson}\n{block}\n}} {lesson}\n\nExample (@example: 0, is #command) {{ {program}\n{block}\n}} {program}\n"
    );
    std::fs::write(&path, &text).unwrap();
    let report = engine
        .import_lingua_directory(directory.path())
        .await
        .unwrap();
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
    let pool = &engine.store.pool;
    assert_eq!(
        store::records::get(pool, &lesson)
            .await
            .unwrap()
            .unwrap()
            .kind,
        "plain"
    );
    assert_eq!(
        store::records::get(pool, &program)
            .await
            .unwrap()
            .unwrap()
            .body,
        "print(\n"
    );
    for invalid in [
        text.replace(", is #command", ""),
        text.replace("@lesson: 0", "@lesson: 0, is #command"),
        text.replace("```lingua", "```other"),
    ] {
        std::fs::write(&path, &invalid).unwrap();
        let report = engine
            .import_lingua_directory(directory.path())
            .await
            .unwrap();
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), invalid);
    }
    let change = engine::actions::Action::SetExtension {
        target: program.clone(),
        namespace: "lince.command-language".into(),
        fds: serde_json::json!({"language": "bash"}),
    };
    assert!(engine.act(change, None).await.is_err());
    assert_eq!(
        engine::commands::Language::for_record(&engine.store, &program)
            .await
            .unwrap(),
        engine::commands::Language::Lingua
    );
}
