//! Matching ordinary builds must reuse a prepared registry dependency.
use cargo_test_support::prelude::*;
use cargo_test_support::registry::Package;
use cargo_test_support::{paths, project};
use std::fs;
use std::process::Command;

#[cargo_test]
fn registry_script_reuse() {
    let config = paths::root().join(".cargo");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("config.toml"),
        "[source.crates-io]\nreplace-with='fixture'\n[source.fixture]\nlocal-registry='registry'\n",
    )
    .unwrap();
    Package::new("probe", "1.0.0")
        .local(true)
        .file("watched", "ready")
        .file(
            "build.rs",
            r#"
            fn main() {
                println!("cargo:rerun-if-changed=watched");
                println!("cargo:rustc-env=VALUE={}", std::fs::read_to_string("watched").unwrap());
            }
        "#,
        )
        .file("src/lib.rs", r#"pub const VALUE: &str = env!("VALUE");"#)
        .publish();
    let p = project()
        .file("Cargo.toml", "[package]\nname='consumer'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nprobe='1'\n")
        .file("src/main.rs", r#"fn main() { print!("{}", probe::VALUE); }"#)
        .build();
    let build = |prepare| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_cargo"));
        cmd.current_dir(p.root())
            .env_remove("CARGO_TARGET_DIR")
            .env("CARGO_HOME", paths::home().join(".cargo"))
            .env("__CARGO_TEST_CHANNEL_OVERRIDE_DO_NOT_USE_THIS", "nightly")
            .args(["build", "--offline", "-v"]);
        if prepare {
            cmd.args(["-Zunstable-options", "--dependencies-only"]);
        }
        let out = cmd.output().unwrap();
        let log = String::from_utf8(out.stderr).unwrap();
        assert!(out.status.success(), "{log}");
        log
    };
    let prep = build(true);
    assert!(prep.contains("Compiling probe v1.0.0"), "{prep}");
    for _ in 0..2 {
        let log = build(false);
        assert!(log.contains("Fresh probe v1.0.0"), "{log}");
        assert!(!log.contains("Compiling probe v1.0.0"), "{log}");
        assert!(
            !log.lines()
                .any(|line| line.contains("Running `") && line.contains("build_script_build`")),
            "{log}"
        );
        let out = Command::new(p.bin("consumer")).output().unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, b"ready");
    }
}
