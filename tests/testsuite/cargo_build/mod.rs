mod help;

use cargo_test_support::{Execs, Project, project};
use std::fs;
use std::time::{Duration, SystemTime};

use crate::prelude::*;

fn prepare(p: &Project) -> Execs {
    let mut cmd = p.cargo("build -Zunstable-options --dependencies-only -v");
    cmd.masquerade_as_nightly_cargo(&["dependencies-only"]);
    cmd
}

const REAL: &str = r#"fn main() { println!("cargo:rustc-env=NATIVE_VALUE=ready"); }"#;

fn native_app() -> Project {
    project()
        .file("Cargo.toml", "[package]\nname='app'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nnative.path='native'")
        .file("src/main.rs", "fn main() { println!(\"{}\", native::value()); }")
        .file("native/Cargo.toml", "[package]\nname='native'\nversion='0.1.0'\nedition='2024'\nlinks='native'")
        .file("native/src/lib.rs", r#"pub fn value() -> &'static str { option_env!("NATIVE_VALUE").unwrap_or("fallback") }"#)
        .build()
}

fn release(p: &Project) -> Execs {
    let mut cmd = p.cargo("build --release --locked -v");
    cmd.masquerade_as_nightly_cargo(&["dependencies-only"]);
    cmd
}

fn compare_release(p: &Project) {
    release(p).args(&["--target-dir", "clean"]).run();
    let cached = p.release_bin("app");
    let clean = p
        .root()
        .join("clean/release")
        .join(cached.file_name().unwrap());
    let run = |path| {
        let output = p.process(path).exec_with_output().unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    let control = run(clean);
    assert_eq!(control.trim(), "ready");
    assert_eq!(run(cached), control);
}

fn missing_native(p: &Project) {
    let output = prepare(p).build_command().output().unwrap();
    let error = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(101), "{error}");
    assert!(
        error.contains("does not have a custom build script"),
        "{error}"
    );
    assert!(
        error.contains("Copy") && error.contains("build.rs"),
        "{error}"
    );
    for unsafe_hint in ["placeholder", "fn main()", "build = false"] {
        assert!(!error.contains(unsafe_hint), "{error}");
    }
}

#[cargo_test]
fn dependencies_only_links_root_guidance() {
    let p = project()
        .file(
            "Cargo.toml",
            "[package]\nname='app'\nversion='0.1.0'\nedition='2024'\nlinks='native'",
        )
        .file(
            "src/main.rs",
            r#"fn main() { println!("{}", env!("NATIVE_VALUE")); }"#,
        )
        .build();
    missing_native(&p);
    p.change_file("build.rs", REAL);
    prepare(&p).arg("--release").run();
    assert!(!p.release_bin("app").exists());
    release(&p).run();
    compare_release(&p);
}

#[cargo_test]
fn dependencies_only_links_dependency_guidance() {
    let p = native_app();
    missing_native(&p);
    p.change_file("native/build.rs", REAL);
    prepare(&p).arg("--release").run();
    release(&p)
        .with_stderr_contains("[FRESH] native v0.1.0 [..]")
        .run();
    compare_release(&p);
}

#[cargo_test]
fn dependencies_only_uncertain_script_selection() {
    let p = project()
        .file("Cargo.toml", "[workspace]\nmembers=['app','shared']\nexclude=['helper']\nresolver='3'")
        .file("app/Cargo.toml", "[package]\nname='app'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nshared.path='../shared'")
        .file("app/src/main.rs", "fn main() { println!(\"{}\", shared::value()); }")
        .file("shared/Cargo.toml", "[package]\nname='shared'\nversion='0.1.0'\nedition='2024'\n[build-dependencies]\nhelper.path='../helper'")
        .file("shared/src/lib.rs", r#"pub fn value() -> &'static str { env!("NATIVE_VALUE") }"#)
        .file("helper/Cargo.toml", "[package]\nname='helper'\nversion='0.1.0'\nedition='2024'")
        .file("helper/src/lib.rs", "")
        .build();
    let output = prepare(&p)
        .arg("--workspace")
        .build_command()
        .output()
        .unwrap();
    let err = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(101), "{err}");
    assert!(
        err.contains("shared") && err.contains("build.rs") && err.contains("Copy"),
        "{err}"
    );
    assert!(
        !err.contains("placeholder") && !err.contains("fn main()"),
        "{err}"
    );
    p.change_file("shared/build.rs", REAL);
    prepare(&p).args(&["-p", "app", "--release"]).run();
    release(&p).run();
    compare_release(&p);
}

#[cargo_test]
fn dependencies_only_rechecks_native_script_contents() {
    let p = native_app();
    p.change_file("native/build.rs", REAL);
    p.cargo("generate-lockfile").run();
    fs::remove_file(p.root().join("native/build.rs")).unwrap();
    prepare(&p)
        .args(&["--release", "--locked"])
        .with_status(101)
        .with_stderr_contains(
            "  package specifies that it links to `native` but does not have a custom build script",
        )
        .run();
    p.change_file("native/build.rs", "fn main() {}");
    prepare(&p)
        .args(&["--release", "--locked"])
        .with_stderr_contains("[COMPILING] native v0.1.0 [..]")
        .run();
    p.change_file("native/build.rs", REAL);
    fs::File::options()
        .write(true)
        .open(p.root().join("native/build.rs"))
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    release(&p).run();
    compare_release(&p);
    release(&p)
        .with_stderr_contains("[FRESH] native v0.1.0 [..]")
        .run();
    p.process(&p.release_bin("app"))
        .with_stdout_data("ready\n")
        .run();
}

#[cargo_test]
fn dependencies_only_documented_script_safety() {
    let guide = include_str!("../../../doc/book/src/reference/unstable.md");
    let section = guide
        .split_once("## dependencies-only\n")
        .unwrap()
        .1
        .split("\n## ")
        .next()
        .unwrap();
    let prose = section.split_whitespace().collect::<Vec<_>>().join(" ");
    for rule in [
        "links",
        "real build script",
        "neither compiled nor executed",
        "explicit",
        "placeholder",
    ] {
        assert!(prose.contains(rule), "Missing Docker guidance: {rule}");
    }
    assert!(!prose.contains("its `build.rs` or a placeholder"));
    assert!(prose.find("COPY build.rs").unwrap() < prose.find("RUN cargo").unwrap());
}
