#[path = "../src/launch.rs"]
#[allow(
    dead_code,
    reason = "this test uses the driver settings' part; tests/children.rs the priority's"
)]
mod launch;

use std::process::Stdio;

fn main() {
    let user = std::env::var("ANV_DEBUG").ok();
    lince_stage::gpu::driver_env::set_for_process().expect("one thread: the settings are set");
    let ours = lince_stage::gpu::driver_env::in_effect()
        .into_iter()
        .find(|(n, _)| *n == "ANV_DEBUG")
        .and_then(|(_, v)| v);
    match &user {
        None => assert_eq!(ours.as_deref(), Some("no-slab"), "set for this process"),
        Some(u) => assert_eq!(ours.as_ref(), Some(u), "the user's own value kept"),
    }
    let out = launch::program(
        "echo \"${ANV_DEBUG-unset}\" \"$WAYLAND_DISPLAY\" \"${DISPLAY-none}\"",
        "wayland-test",
        None,
    )
    .stdout(Stdio::piped())
    .output()
    .expect("a launched program");
    assert!(out.status.success(), "the program ran: {out:?}");
    let seen = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    assert_eq!(
        seen,
        format!("{} wayland-test none", user.as_deref().unwrap_or("unset")),
        "the launched program's environment"
    );
    assert_eq!(
        launch::driver_vars(),
        if user.is_none() {
            vec![std::ffi::OsString::from("ANV_DEBUG")]
        } else {
            Vec::new()
        },
        "the names the Stage set"
    );

    println!(
        "driver_env: ANV_DEBUG {:?} in this process, {:?} in a launched program: ok",
        ours, user
    );
}
