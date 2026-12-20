//! Application outputs and configuration boundaries after dependency preparation.
use cargo_test_support::prelude::*;
use cargo_test_support::{Execs, Project, basic_manifest, project};
use std::fs;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

#[allow(dead_code)]
#[path = "testsuite/utils/ext.rs"]
mod ext;
use ext as prelude;
use ext::CargoProjectExt;
#[path = "testsuite/utils/cross_compile.rs"]
mod cross_compile;

fn build(p: &Project, prepare: bool) -> Execs {
    let mut cmd = p.cargo("build -v");
    cmd.masquerade_as_nightly_cargo(&["dependencies-only", "fine grain locking"]);
    if prepare {
        cmd.arg("-Zunstable-options").arg("--dependencies-only");
    }
    cmd
}

fn run(p: &Project, bin: &Path) -> String {
    let out = p.process(bin).exec_with_output().unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn replace_old(path: &Path, contents: &str) {
    fs::write(path, contents).unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000))
        .unwrap();
}

fn preserve(script: bool) {
    let main = r#"fn main(){println!("A{}",env!("TAG"));}"#;
    let build_rs = r#"fn main(){
        println!("cargo::rerun-if-changed=anchor");
        println!("cargo::rustc-env=TAG=1");
    }"#;
    let p = project()
        .file("Cargo.toml", &basic_manifest("app", "0.1.0"))
        .file("anchor", "fixed")
        .file("src/main.rs", main)
        .file("build.rs", build_rs)
        .build();
    let bin = p.bin("app");
    build(&p, false).run();
    assert_eq!(run(&p, &bin), "A1");
    let original = fs::read(&bin).unwrap();
    let stamp = fs::metadata(&bin).unwrap().modified().unwrap();
    build(&p, true)
        .with_stderr_does_not_contain("[COMPILING] app [..]")
        .run();
    assert!(
        fs::read(&bin).unwrap() == original,
        "preparation replaced the binary"
    );
    assert_eq!(fs::metadata(&bin).unwrap().modified().unwrap(), stamp);
    assert_eq!(run(&p, &bin), "A1");

    if script {
        replace_old(
            &p.root().join("build.rs"),
            &build_rs.replace("TAG=1", "TAG=2"),
        );
    } else {
        replace_old(&p.root().join("src/main.rs"), &main.replace("A{}", "B{}"));
    }
    build(&p, false).run();
    let cached = run(&p, &bin);
    build(&p, false).arg("--target-dir").arg("clean").run();
    let clean = run(
        &p,
        &p.root().join("clean/debug").join(bin.file_name().unwrap()),
    );
    assert_eq!(clean, if script { "A2" } else { "B1" });
    assert_eq!(cached, clean, "skipped application used stale input");
    build(&p, false)
        .with_stderr_contains("[FRESH] app v0.1.0 [..]")
        .run();
}

#[cargo_test]
fn skipped_application_source() {
    preserve(false);
}

#[cargo_test]
fn skipped_application_script() {
    preserve(true);
}

const MAIN: &str = r#"fn main(){println!("{}",probe::value());}"#;
fn fixture(placeholder: bool) -> Project {
    project()
        .file(
            "Cargo.toml",
            &format!(
                "{}\n[dependencies]\nprobe={{path='probe'}}\n[features]\nextra=['probe/extra']\n",
                basic_manifest("app", "0.1.0")
            ),
        )
        .file(
            "src/main.rs",
            if placeholder { "fn main(){}" } else { MAIN },
        )
        .file("build.rs", "fn main(){}")
        .file(
            "probe/Cargo.toml",
            &format!(
                "{}\n[features]\nextra=[]\n",
                basic_manifest("probe", "0.1.0")
            ),
        )
        .file(
            "probe/src/lib.rs",
            r#"
            #[allow(unexpected_cfgs)]
            pub fn value() -> String {
                format!("{}-{}-{}-{}",cfg!(feature="extra"),cfg!(debug_assertions),
                    cfg!(switched),option_env!("S8_TRACKED").unwrap_or("unset"))
            }
        "#,
        )
        .build()
}

const FRESH: &str = "[FRESH] probe v0.1.0 [..]";
const COMPILE: &str = "[COMPILING] probe v0.1.0 [..]";
const DEFAULT: &str = "false-true-false-unset";

#[cargo_test]
fn placeholder_reuse() {
    let p = fixture(true);
    p.cargo("generate-lockfile").run();
    build(&p, true)
        .arg("--locked")
        .with_stderr_contains(COMPILE)
        .with_stderr_does_not_contain("[COMPILING] app [..]")
        .run();
    assert!(!p.bin("app").exists());
    p.change_file(
        "build.rs",
        r#"fn main(){println!("cargo::rustc-env=REAL=real");}"#,
    );
    p.change_file(
        "src/main.rs",
        r#"fn main(){println!("{}-{}",env!("REAL"),probe::value());}"#,
    );
    build(&p, false)
        .arg("--locked")
        .with_stderr_contains(FRESH)
        .run();
    assert_eq!(run(&p, &p.bin("app")), format!("real-{DEFAULT}"));
}

#[cargo_test]
fn profile_feature_isolation() {
    let p = fixture(false);
    build(&p, true).arg("--features=extra").run();
    build(&p, false)
        .arg("--features=extra")
        .arg("--release")
        .with_stderr_contains(COMPILE)
        .run();
    assert_eq!(run(&p, &p.release_bin("app")), "true-false-false-unset");
    build(&p, false)
        .arg("--features=extra")
        .with_stderr_contains(FRESH)
        .run();
    assert_eq!(run(&p, &p.bin("app")), "true-true-false-unset");
    build(&p, false).with_stderr_contains(COMPILE).run();
    assert_eq!(run(&p, &p.bin("app")), DEFAULT);
    build(&p, false)
        .arg("--features=extra")
        .with_stderr_contains(FRESH)
        .run();
    assert_eq!(run(&p, &p.bin("app")), "true-true-false-unset");
}

#[cargo_test]
fn flags_environment_reuse() {
    let p = fixture(false);
    let command = |prepare, flags: &str, tracked: &str| {
        let mut cmd = build(&p, prepare);
        cmd.arg("-Zfine-grain-locking")
            .env("RUSTFLAGS", flags)
            .env("S8_TRACKED", tracked);
        cmd
    };
    command(true, "", "a").run();
    for (flags, tracked, expected) in [
        ("", "a", "false-true-false-a"),
        ("--cfg switched", "a", "false-true-true-a"),
        ("", "a", "false-true-false-a"),
        ("", "b", "false-true-false-b"),
        ("", "a", "false-true-false-a"),
    ] {
        command(false, flags, tracked).run();
        assert_eq!(run(&p, &p.bin("app")), expected);
        command(false, flags, tracked)
            .with_stderr_contains(FRESH)
            .run();
    }
}

#[cargo_test]
fn relocated_workspace() {
    let p = fixture(false);
    build(&p, true).run();
    let moved = p.root().with_file_name("moved");
    fs::rename(p.root(), &moved).unwrap();
    let bin = moved
        .join("target/debug")
        .join(p.bin("app").file_name().unwrap());
    let command = || {
        let mut cmd = build(&p, false);
        cmd.cwd(&moved);
        cmd
    };
    command().with_stderr_contains(FRESH).run();
    let cached = std::process::Command::new(&bin).output().unwrap();
    assert!(cached.status.success());
    command()
        .env("CARGO_BUILD_BUILD_DIR", "separate")
        .with_stderr_contains(COMPILE)
        .run();
    let clean = std::process::Command::new(&bin).output().unwrap();
    assert!(clean.status.success());
    assert_eq!(cached.stdout, clean.stdout);
    assert_eq!(String::from_utf8(clean.stdout).unwrap().trim(), DEFAULT);
    command()
        .env("CARGO_BUILD_BUILD_DIR", "separate")
        .with_stderr_contains(FRESH)
        .run();
    command().with_stderr_contains(FRESH).run();
}

#[cargo_test]
fn host_target_isolation() {
    if cross_compile::disabled() {
        return;
    }
    let p = fixture(false);
    let target = cargo_test_support::cross_compile::alternate();
    build(&p, true).run();
    build(&p, false)
        .arg("--target")
        .arg(target)
        .with_stderr_contains(COMPILE)
        .run();
    assert!(p.target_bin(target, "app").is_file());
    if cross_compile::can_run_on_host() {
        assert_eq!(run(&p, &p.target_bin(target, "app")), DEFAULT);
    }
    build(&p, false)
        .arg("--target")
        .arg(target)
        .with_stderr_contains(FRESH)
        .run();
    build(&p, false).with_stderr_contains(FRESH).run();
    assert_eq!(run(&p, &p.bin("app")), DEFAULT);
}
