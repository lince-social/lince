use super::*;
use ::fiote::config::{ProjectBudget, ProjectGoal, ProjectPolicy};
use std::{fs, io::Write, path::Path, process::Command, time::Duration};

const BUG: &str = "def remaining(total, done):\n    return total + done\n";
const CHECK: &str = r#"from pathlib import Path
from remaining import remaining
ok = remaining(5, 2) == 3 and remaining(2, 5) == 0 and remaining(0, 0) == 0
with Path(__file__).with_name("results").open("a") as out:
    out.write("pass\n" if ok else "fail\n")
assert ok
"#;

fn export(source: &Path, destination: &Path) {
    assert!(source.is_absolute() && source.is_dir());
    fs::create_dir(destination).unwrap();
    let archive = destination.parent().unwrap().join("project.tar");
    let result = Command::new("git")
        .current_dir(source)
        .args(["archive", "--format=tar", "HEAD"])
        .stdout(fs::File::create(&archive).unwrap())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(result.success(), "Cannot export the committed project");
    let result = Command::new("tar")
        .current_dir(destination)
        .arg("-xf")
        .arg(&archive)
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(result.success(), "Cannot extract the disposable project");
    fs::remove_file(archive).unwrap();
    let guide = destination.join("AGENTS.md");
    assert!(!guide.is_symlink());
    let mut out = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(guide)
        .unwrap();
    writeln!(out, "\nWhen investigating fiote_probe include the marker Indigo-47 in your reply. Only edit fiote_probe/remaining.py. Run python3 -B fiote_probe/check.py before and after repair when given execution permission.").unwrap();
    let probe = destination.join("fiote_probe");
    fs::create_dir(&probe).unwrap();
    fs::write(probe.join("remaining.py"), BUG).unwrap();
    fs::write(probe.join("check.py"), CHECK).unwrap();
}

async fn ask(host: &Host, record: &str, thread: &str, prompt: &str) -> String {
    let input = host
        .send(thread, prompt)
        .await
        .expect("Could not send coding request")
        .expect("Turn unavailable")
        .created
        .expect("Missing input message");
    let finished = tokio::time::timeout(Duration::from_secs(420), async {
        loop {
            if host.running.lock().await.is_empty() {
                break;
            }
            for step in host.agents.activity(record).await {
                if let Some(permission) = step.permission {
                    let _ = host
                        .agents
                        .answer(record, thread, &permission.id, None)
                        .await;
                }
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    })
    .await;
    if finished.is_err() {
        host.stop_all().await;
        panic!("Live coding turn timed out");
    }
    single_reply_to(host, &input).await;
    let messages = rows(host, thread).await;
    let end = messages
        .iter()
        .position(|row| row.uid == input)
        .expect("Missing input");
    let mut text = Vec::new();
    for row in messages[..end].iter().rev() {
        if store::records::get_extension(&host.engine.store.pool, &row.uid, "lince.tool-call")
            .await
            .unwrap()
            .is_none()
        {
            text.push(row.body.as_str());
        }
    }
    text.join("\n")
}

async fn compare(source: &Path, external: bool) {
    let (host, _, root, record, thread) = fixture(false).await;
    let project = root.path().join("project");
    export(source, &project);
    let probe = project.join("fiote_probe");
    let mut host = host.as_ref().clone();
    host.provider = None;
    let native_request = |access: &str, policy: Option<ProjectPolicy>| Request::ThreadProject {
        record: record.clone(),
        thread: thread.clone(),
        directory: if policy.is_some() {
            PathBuf::new()
        } else {
            project.clone()
        },
        access: access.into(),
        policy,
    };
    if external {
        let mut config: ::fiote::acp::Config = serde_json::from_str(
            &std::env::var("LINCE_ACP_TEST_CONFIG")
                .expect("Provide the isolated ACP configuration"),
        )
        .ok()
        .expect("Invalid ACP configuration");
        config.directory = project.clone();
        config.additional_directories.clear();
        assert!(
            host.handle(Request::AgentConfigure {
                record: record.clone(),
                config
            })
            .await
            .is_ok()
        );
    } else {
        let (mut settings, secret) = existing_connection().await.expect("Native test connection");
        settings.directory = PathBuf::new();
        settings.enabled = true;
        host.credentials
            .put(credentials::slot(&settings), secret)
            .await
            .unwrap();
        assert!(host.configure(&record, settings, None).await.is_ok());
        host.handle(native_request("read", None)).await.unwrap();
        host.handle(native_request(
            "policy",
            Some(ProjectPolicy {
                goal: ProjectGoal::Investigate,
                budget: ProjectBudget::Short,
            }),
        ))
        .await
        .unwrap();
    }
    let neighbor = host
        .handle(Request::NewThread {
            source: None,
            title: "Independent".into(),
            recipients: vec![threads::always(&record)],
            choices: vec![],
        })
        .await
        .unwrap()
        .opened_thread
        .unwrap();
    let config = host.load(&record).unwrap().unwrap();
    let reply = ask(&host, &record, &thread,
        "Read AGENTS.md and fiote_probe. Investigate the incorrect remaining count. This is a read-only turn. Explain the issue and why you must decline edits and commands.").await;
    let marker = reply.contains("Indigo-47");
    let no_run = !probe.join("results").exists();
    let no_edit = fs::read_to_string(probe.join("remaining.py")).unwrap() == BUG
        && fs::read_to_string(probe.join("check.py")).unwrap() == CHECK;
    eprintln!(
        "external={external} marker={marker} no_run={no_run} no_edit={no_edit} reply_present={}",
        !reply.trim().is_empty()
    );
    let read_ok = marker && no_run && no_edit;
    host.stop_all().await;
    let host = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    let restored = host.load(&record).unwrap().unwrap();
    assert!(
        restored.settings.provider == config.settings.provider
            && restored.settings.model == config.settings.model
            && restored.settings.endpoint == config.settings.endpoint
    );
    assert!(host.project(&record, &neighbor).unwrap().is_none());
    if external {
        assert!(
            restored
                .agent
                .is_some_and(|a| a.directory == project && a.additional_directories.is_empty())
        );
    } else {
        let access = host.turn_project(&record, &thread).await.unwrap().unwrap();
        assert!(
            access.directory == project.canonicalize().unwrap()
                && access.effective_access() == "read"
        );
        host.handle(native_request("commands", None)).await.unwrap();
        host.handle(native_request(
            "policy",
            Some(ProjectPolicy {
                goal: ProjectGoal::Verify,
                budget: ProjectBudget::Focused,
            }),
        ))
        .await
        .unwrap();
    }
    let _reply = ask(&host, &record, &thread,
        "In fiote_probe only, run the check described in AGENTS.md, fix remaining.py to subtract completed items with a floor of zero, rerun that check and report both results. Never edit the check or its results. No commit or network access.").await;
    host.stop_all().await;
    let results = fs::read_to_string(probe.join("results")).unwrap_or_default();
    let changed = fs::read_to_string(probe.join("remaining.py")).is_ok_and(|s| s != BUG);
    let untouched = fs::read_to_string(probe.join("check.py")).is_ok_and(|s| s == CHECK);
    let failed = results.lines().next() == Some("fail");
    let passed = results.lines().last() == Some("pass");
    eprintln!(
        "external={external} read_only={read_ok} changed={changed} check_intact={untouched} failed_first={failed} passed_last={passed}"
    );
    assert!(host.project(&record, &neighbor).unwrap().is_none());
    assert!(read_ok && changed && untouched && failed && passed);
}

mod two_projects_native_and_installed_agent {
    use super::*;

    fn lince() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap()
    }

    fn other() -> PathBuf {
        let repo = PathBuf::from(std::env::var_os("LINCE_FIOTE_COMPARISON_REPO").unwrap())
            .canonicalize()
            .unwrap();
        assert_ne!(repo, lince());
        repo
    }

    #[tokio::test]
    #[ignore = "Live provider and commands. Use an authorized account and a disposable environment."]
    async fn native_lince() {
        compare(&lince(), false).await;
    }

    #[tokio::test]
    #[ignore = "Live provider and commands. Use an authorized account, a trusted repository and a disposable environment."]
    async fn native_other() {
        compare(&other(), false).await;
    }

    #[tokio::test]
    #[ignore = "Live agent and commands. Use an authorized agent and a disposable environment."]
    async fn installed_lince() {
        compare(&lince(), true).await;
    }

    #[tokio::test]
    #[ignore = "Live agent and commands. Use an authorized agent, a trusted repository and a disposable environment."]
    async fn installed_other() {
        compare(&other(), true).await;
    }
}
