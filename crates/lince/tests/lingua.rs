use std::process::Command;

fn command(config: &std::path::Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lince"));
    command
        .args(["lingua"])
        .env_remove("LINCE_DATA_DIR")
        .env("XDG_CONFIG_HOME", config);
    command
}

#[test]
fn check_defaults_to_the_lince_record_in_trails() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let trails = root.join("institute/trails");
    std::fs::create_dir_all(&trails).unwrap();
    std::fs::write(trails.join("Lince.lingua"), "print(quantity(@missing));").unwrap();
    std::fs::write(trails.join("Other.lingua"), "Broken (0) {\n").unwrap();

    let config = root.join("unconfigured");
    let output = command(&config)
        .current_dir(root)
        .arg("check")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "checked 1 .lingua file(s)\n"
    );
    assert!(!root.join("institute/anicca").exists());
    assert!(!config.exists());
}

#[test]
fn lince_runs_pure_lingua_without_initializing_an_instance() {
    let directory = tempfile::tempdir().unwrap();
    let config = directory.path().join("unconfigured");
    let output = command(&config)
        .args(["eval", "0.1 + 0.2 == 0.3"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "true\n");
    let output = command(&config).args(["eval", "-1 + 2"]).output().unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "1\n");
    assert!(!config.exists());
}

#[test]
fn default_missing_database_is_a_clear_error_without_creating_files() {
    let directory = tempfile::tempdir().unwrap();
    let config = directory.path().join("unconfigured");
    let output = command(&config)
        .args(["eval", "quantity(@apples)"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("Cannot query Lince database"), "{error}");
    assert!(
        error.contains(&config.join("lince/lince.db").display().to_string()),
        "{error}"
    );
    assert!(!config.exists());
}

#[test]
fn passing_a_file_runs_it_and_checking_it_does_not_execute_it() {
    let directory = tempfile::tempdir().unwrap();
    let config = directory.path().join("unconfigured");
    let path = directory.path().join("calculation.lingua");
    std::fs::write(
        &path,
        "dir = \"absent\"; let amount = 10; print(amount + 2); print(false && quantity(@missing));",
    )
    .unwrap();
    let output = command(&config).arg(&path).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "12\nfalse\n");
    std::fs::write(&path, "print(quantity(@missing));").unwrap();
    let output = command(&config).arg("check").arg(&path).output().unwrap();
    assert!(output.status.success());
    assert!(!config.exists());
    assert!(!directory.path().join("absent").exists());
}

#[test]
fn control_flow_collects_an_array_without_initializing_an_instance() {
    let directory = tempfile::tempdir().unwrap();
    let config = directory.path().join("unconfigured");
    let path = directory.path().join("collection.lingua");
    let source = "dir = \"missing\"; let result = []; for value in [1, 2, 3, 4] { if value % 2 == 0 { let next = value; next = next * 10; result = push(result, next); } else { if false { print(quantity(@missing)); } } } if len(result) == 0 { print(\"empty\"); } else { print(result); }";
    std::fs::write(&path, source).unwrap();
    let output = command(&config).arg("check").arg(&path).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = command(&config).arg(&path).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "[20, 40]\n");
    let output = command(&config).arg("fmt").arg(&path).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let formatted = String::from_utf8(output.stdout).unwrap();
    assert_eq!(lingua::canonicalize(&formatted).unwrap(), formatted);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    assert!(!directory.path().join("missing").exists());
    assert!(!config.exists());
}

#[test]
fn query_filter_transform_and_print_use_the_selected_readonly_database() {
    let directory = tempfile::tempdir().unwrap();
    let config = directory.path().join("unconfigured");
    let instance = directory.path().join("instance");
    std::fs::create_dir(&instance).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let store =
            store::Store::open(&format!("sqlite://{}", instance.join("lince.db").display()))
                .await
                .unwrap();
        for (slug, head, amount) in [
            ("apples", "Apples", "9007199254740993"),
            ("bananas", "Bananas", "-1"),
        ] {
            store::records::create(
                &store.pool,
                store::records::NewRecord {
                    slug: Some(slug),
                    kind: nucleus::RecordKind::Plain,
                    head,
                    body: "",
                    quantity: nucleus::DecimalValue::parse_inferred(amount).unwrap(),
                },
            )
            .await
            .unwrap();
        }
        store.pool.close().await;
    });
    let path = directory.path().join("query-loop.lingua");
    let source = "dir = \"instance\"; let result = []; for row in query({source: \"record\", where: [{any: [{slug_eq: \"apples\"}, {slug_eq: \"bananas\"}]}], fields: [\"uid\", \"head\"], limit: 10}) { let value = quantity(get(row, \"uid\")); if value > 0 { value = value + 2; result = push(result, {head: get(row, \"head\"), quantity: value}); } } print(result);";
    std::fs::write(&path, source).unwrap();
    let output = command(&config).arg(&path).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "[{\"head\": \"Apples\", \"quantity\": 9007199254740995}]\n"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    assert!(!config.exists());
    runtime.block_on(async {
        let store = store::Store::open_readonly(&instance.join("lince.db"))
            .await
            .unwrap();
        let row = store::records::resolve(&store.pool, "apples")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.quantity.to_string(), "9007199254740993");
        store.pool.close().await;
    });
}

#[tokio::test]
async fn lingua_cli_exports_manual_commands_without_changing_their_source_or_identity() {
    use engine::{Engine, actions::Action, commands::Language};
    let instance = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let db = instance.path().join("lince.db");
    let first = Engine::open(&format!("sqlite://{}", db.display()))
        .await
        .unwrap();
    let mut expected = Vec::new();
    for (slug, identity, source) in [
        ("simple-script", None, "print(42);"),
        ("report-script", Some("report"), "print(42);\n"),
        ("named-script", Some("command"), "print(\"Olá\");\n\n"),
    ] {
        let uid = first
            .act(
                Action::CreateRecord {
                    slug: Some(slug.into()),
                    kind: nucleus::RecordKind::Command,
                    head: slug.into(),
                    body: source.into(),
                    quantity: 0.0,
                },
                None,
            )
            .await
            .unwrap()
            .created
            .unwrap();
        if let Some(name) = identity {
            store::concepts::create(&first.store.pool, name, &[])
                .await
                .unwrap();
            first
                .act(
                    Action::SetIdentity {
                        subject: uid.clone(),
                        predicate: Some(name.into()),
                    },
                    None,
                )
                .await
                .unwrap();
        }
        assert_eq!(
            first.command_settings(&uid, None).await.unwrap(),
            (Language::Bash, false)
        );
        first
            .command_settings(&uid, Some(Language::Lingua))
            .await
            .unwrap();
        let output = command(instance.path())
            .args(["eval", &format!("record(@{slug})"), "--directory"])
            .arg(instance.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let printed = String::from_utf8(output.stdout).unwrap();
        let document = lingua::parse(&printed).unwrap();
        assert_eq!(lingua::command_in_file(&document).unwrap(), Some(source));
        let projection = lingua::project(&document).unwrap();
        let row = &projection.records[0];
        assert_eq!(row.uid, uid);
        assert_eq!(
            row.assertions
                .iter()
                .find(|a| a.identity)
                .map(|a| a.predicate.as_str()),
            identity
        );
        assert_eq!(
            first.command_settings(&uid, None).await.unwrap(),
            (Language::Lingua, false)
        );
        std::fs::write(files.path().join(format!("{slug}.lingua")), printed).unwrap();
        expected.push((uid, row.clone(), source));
    }
    first.store.pool.close().await;
    let second = Engine::open_memory().await.unwrap();
    let report = second.import_lingua_directory(files.path()).await.unwrap();
    assert!(report.conflicts.is_empty(), "{report:?}");
    assert_eq!(report.created.len(), expected.len());
    for (uid, original, source) in expected {
        let row = store::records::get(&second.store.pool, &uid)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.body, source);
        assert_eq!(row.kind, "command");
        assert_eq!(
            second.command_settings(&uid, None).await.unwrap(),
            (Language::Lingua, true)
        );
        let printed = engine::commands::script::render_record(&second.store, &uid)
            .await
            .unwrap();
        assert_eq!(
            lingua::project(&lingua::parse(&printed).unwrap())
                .unwrap()
                .records,
            [original]
        );
    }
    let again = second.import_lingua_directory(files.path()).await.unwrap();
    assert!(
        again.conflicts.is_empty()
            && again.created.is_empty()
            && again.updated_from_disk.is_empty(),
        "{again:?}"
    );
}

#[test]
fn lingua_cli_formats_only_the_program_and_reports_errors_on_its_line() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("example.lingua");
    let text = "oops (@example: 0, is #report) {\n~~~lingua-command no-eol\noops\n~~~\n}\n";
    std::fs::write(&file, text).unwrap();
    let error = command(tmp.path()).arg(&file).output().unwrap();
    assert!(!error.status.success());
    let stderr = String::from_utf8_lossy(&error.stderr);
    assert!(stderr.contains("example.lingua:3:"), "{stderr}");
    let multiline = text.replace("\noops\n", "\nprint(1);\noops\n");
    std::fs::write(&file, multiline).unwrap();
    for action in ["check", "fmt"] {
        let output = command(tmp.path()).arg(action).arg(&file).output().unwrap();
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("example.lingua:4:1:"), "{stderr}");
        assert!(!stderr.contains("at line 2"), "{stderr}");
    }
    let file_text = text.replace("\noops\n", "\nprint(  42  );\n");
    std::fs::write(&file, &file_text).unwrap();
    let output = command(tmp.path()).arg("fmt").arg(&file).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        file_text.replace("print(  42  );", "print(42);")
    );
    assert_eq!(std::fs::read_to_string(file).unwrap(), file_text);
}
