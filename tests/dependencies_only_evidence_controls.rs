//! Preparation controls for changed profiles and interrupted refresh.
use cargo_test_support::prelude::*;
use std::process::Stdio;
mod prepared_inputs;
use prepared_inputs::*;

#[cargo_test]
fn dependencies_only_changed_profile_swap() {
    let p = fixture("changed", ONE);
    let hook = swap(&p);
    build(&p, false)
        .env("RUSTC_WRAPPER", hook)
        .arg("--config")
        .arg("profile.dev.opt-level=1")
        .with_stderr_contains(COMPILE)
        .run();
    output(&p, "2\n");
}

#[cargo_test]
fn dependencies_only_spaced_path_profile() {
    let p = fixture(
        "spaces",
        r#"#[path="with spaces.rs"] mod inner; pub use inner::value;"#,
    );
    let path = p.root().join("dep/src/with spaces.rs");
    old(&path, ONE);
    build(&p, true).run();
    old(&path, TWO);
    build(&p, false)
        .arg("--config")
        .arg("profile.dev.opt-level=1")
        .with_stderr_contains(COMPILE)
        .run();
    output(&p, "2\n");
}

#[cargo_test]
fn dependencies_only_refresh_recovery() {
    let p = fixture("refresh", ONE);
    let hook = wrapper(&p);
    let run = |prepare| {
        let mut cmd = build(&p, prepare);
        cmd.env("RUSTC_WRAPPER", &hook);
        cmd
    };
    run(true).run();
    p.change_file("dep/src/lib.rs", r#"compile_error!("failed refresh");"#);
    run(true)
        .with_status(101)
        .with_stderr_contains("[ERROR] failed refresh")
        .run();
    p.change_file("dep/src/lib.rs", TWO);
    run(true)
        .env("STOP_REFRESH", "1")
        .with_status(101)
        .with_stderr_contains("stopped refresh")
        .run();
    let jobs: Vec<_> = (0..3)
        .map(|_| {
            run(false)
                .build_command()
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let mut compiled = 0;
    for job in jobs {
        let out = job.wait_with_output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{stderr}");
        compiled += stderr.matches("Compiling cache-dep").count();
    }
    assert_eq!(compiled, 1);
    output(&p, "2\n");
    run(false).with_stderr_contains(FRESH).run();
    output(&p, "2\n");
}
