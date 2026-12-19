//! Compiled output must agree with the input bytes Cargo credits.
use cargo_test_support::prelude::*;
use std::fs;
mod prepared_inputs;
use prepared_inputs::*;

#[cargo_test]
fn dependencies_only_swap_after_compile() {
    for (dir, bump, repeat) in [
        ("bump", true, false),
        ("repeat-bump", true, true),
        ("same", false, false),
        ("repeat", false, true),
    ] {
        let p = fixture(dir, ONE);
        let hook = swap(&p);
        if bump {
            p.change_file("dep/src/lib.rs", TWO);
        }
        let run = |prepare| {
            let mut cmd = build(&p, prepare);
            cmd.env("RUSTC_WRAPPER", &hook);
            cmd
        };
        run(repeat).with_stderr_contains(COMPILE).run();
        if repeat {
            run(true).with_stderr_contains(FRESH).run();
            run(false).run();
        }
        output(&p, "2\n");
        run(false).with_stderr_contains(FRESH).run();
        output(&p, "2\n");
    }
}

#[cargo_test]
fn dependencies_only_empty_embedded_text() {
    let p = fixture(
        "empty",
        r#"pub fn value()->usize{include_str!("empty file").len()}"#,
    );
    let path = p.root().join("dep/src/empty file");
    old(&path, "");
    build(&p, true).run();
    old(&path, " ");
    build(&p, false).run();
    output(&p, "1\n");
    build(&p, false).with_stderr_contains(FRESH).run();
}

#[cargo_test(nightly, reason = "nightly checksum controls")]
fn dependencies_only_input_matrix() {
    let stable = std::env::var_os("S5_STABLE_RUSTC");
    for checksums in [true, false] {
        let p = fixture(
            if checksums { "nightly" } else { "restricted" },
            r#"
        mod a;
        #[path="b file.rs"] mod b;
        pub fn value()->usize{
            a::value()+b::value()+include_str!("txt").len()+include_str!("more text").len()
            +include_bytes!("bin").len()+include_bytes!("more bytes").len()
        }"#,
        );
        let files = ["a.rs", "b file.rs", "txt", "more text", "bin", "more bytes"];
        let path = |name: &str| p.root().join("dep/src").join(name);
        for name in files {
            old(&path(name), if name.ends_with(".rs") { ONE } else { "1" });
        }
        let run = |prepare| {
            let mut cmd = build(&p, prepare);
            if checksums {
                cmd.env_remove("RUSTC_BOOTSTRAP")
                    .arg("-Zchecksum-freshness")
                    .env("CARGO_BUILD_FINGERPRINT", "content");
            } else if let Some(compiler) = &stable {
                cmd.env("RUSTC", compiler);
            }
            cmd
        };
        run(true).run();
        for (name, want) in files
            .into_iter()
            .zip(["7\n", "8\n", "9\n", "10\n", "11\n", "12\n"])
        {
            old(&path(name), if name.ends_with(".rs") { TWO } else { "22" });
            run(false).run();
            output(&p, want);
            run(false).with_stderr_contains(FRESH).run();
        }
    }
}

#[cargo_test]
fn dependencies_only_damage_recovery() {
    let p = fixture("damage", ONE);
    build(&p, true).run();
    let json = p
        .glob("target/**/lib-cache_dep.json")
        .next()
        .unwrap()
        .unwrap();
    for damage in [None, Some("garbage"), Some("{\"rustc\":")] {
        match damage {
            None => fs::remove_file(&json).unwrap(),
            Some(bytes) => fs::write(&json, bytes).unwrap(),
        }
        build(&p, false).with_stderr_contains(COMPILE).run();
        output(&p, "1\n");
        build(&p, false).with_stderr_contains(FRESH).run();
        output(&p, "1\n");
    }
}
