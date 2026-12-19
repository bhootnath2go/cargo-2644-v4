//! Ordinary compilation must respect the current compiler after preparation.

use cargo_test_support::prelude::*;
use cargo_test_support::{basic_manifest, project, str};

#[allow(dead_code)]
#[path = "testsuite/utils/ext.rs"]
mod ext;
use ext::CargoProjectExt;

#[cargo_test(nightly, reason = "exercise automatic nightly terminal URLs")]
fn dependencies_only_restricted_compiler() {
    let p = project()
        .file(
            "Cargo.toml",
            &format!(
                "{}\n[dependencies]\ncache-dep = {{ path = 'dep' }}\n",
                basic_manifest("cache-root", "0.1.0")
            ),
        )
        .file(
            "src/main.rs",
            r#"fn main() { println!("{}", cache_dep::value()); }"#,
        )
        .file("dep/Cargo.toml", &basic_manifest("cache-dep", "0.1.0"))
        .file("dep/src/lib.rs", "pub fn value() -> u32 { 1 }")
        .file(
            "wrapper.rs",
            r#"
            use std::{env, process::{Command, exit}};
            fn main() {
                let mut args = env::args_os().skip(1);
                let rustc = args.next().unwrap();
                let args: Vec<_> = args.collect();
                if args.iter().any(|arg| arg.to_string_lossy().starts_with("-Z")) {
                    if args.iter().any(|arg| arg == "--crate-name") {
                        std::fs::write(env::var_os("REJECT_LOG").unwrap(), b"unstable").unwrap();
                    }
                    exit(1);
                }
                exit(Command::new(rustc).args(args).status().unwrap().code().unwrap());
            }
        "#,
        )
        .build();

    let wrapper = p
        .root()
        .join(format!("restricted{}", std::env::consts::EXE_SUFFIX));
    p.process("rustc")
        .arg("wrapper.rs")
        .arg("-o")
        .arg(&wrapper)
        .run();
    let rejected = p.root().join("rejected");
    p.cargo("build -Zunstable-options --dependencies-only")
        .masquerade_as_nightly_cargo(&["dependencies-only"])
        .run();
    assert!(!p.bin("cache-root").exists());

    for mode in ["bootstrap", "wrapper", "default"] {
        // Force the root through rustc even when the previous build succeeded.
        p.change_file(
            "src/main.rs",
            &format!("fn main() {{ println!(\"{{}}\", cache_dep::value()); }} // {mode}\n"),
        );
        for target in ["target".to_owned(), format!("clean-{mode}")] {
            let mut build = p.cargo("build -v");
            build
                .masquerade_as_nightly_cargo(&["terminal-urls"])
                .arg("--config")
                .arg("term.hyperlinks=true")
                .arg("--target-dir")
                .arg(&target)
                .env_remove("RUSTC_BOOTSTRAP")
                .env_remove("RUSTC_WRAPPER")
                .with_stderr_contains("[COMPILING] cache-root [..]");
            match mode {
                "bootstrap" => {
                    build.env("RUSTC_BOOTSTRAP", "-1");
                }
                "wrapper" => {
                    build
                        .env("RUSTC_WRAPPER", &wrapper)
                        .env("REJECT_LOG", &rejected);
                }
                _ => {
                    build.with_stderr_contains("[..]-Zterminal-urls=yes[..]");
                }
            }
            if mode != "default" {
                build.with_stderr_does_not_contain("[..]-Zterminal-urls=yes[..]");
            }
            build.run();
            assert!(!rejected.exists());
            let bin = p
                .root()
                .join(&target)
                .join("debug")
                .join(p.bin("cache-root").file_name().unwrap());
            p.process(bin).with_stdout_data(str!["1\n"]).run();
        }
    }
}
