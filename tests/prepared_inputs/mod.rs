//! Fixtures shared by the prepared-input tests and their controls.
use cargo_test_support::{Execs, Project, basic_manifest, project};
use std::{fs, path::Path, time::UNIX_EPOCH};

#[allow(dead_code)]
#[path = "../testsuite/utils/ext.rs"]
mod ext;
use ext::CargoProjectExt;

pub const ONE: &str = "pub fn value() -> usize { 1 }";
pub const TWO: &str = "pub fn value() -> usize { 2 }";
pub const COMPILE: &str = "[COMPILING] cache-dep v0.1.0 [..]";
pub const FRESH: &str = "[FRESH] cache-dep v0.1.0 [..]";

pub fn fixture(dir: &str, source: &str) -> Project {
    project()
        .at(dir)
        .file(
            "Cargo.toml",
            &format!(
                "{}\n[dependencies]\ncache-dep = {{ path = 'dep' }}\n",
                basic_manifest("cache-root", "0.1.0")
            ),
        )
        .file(
            "src/main.rs",
            r#"fn main(){println!("{}",cache_dep::value());}"#,
        )
        .file("dep/Cargo.toml", &basic_manifest("cache-dep", "0.1.0"))
        .file("dep/src/lib.rs", source)
        .build()
}

pub fn build(p: &Project, prepare: bool) -> Execs {
    let mut cmd = p.cargo("build -v");
    cmd.masquerade_as_nightly_cargo(&["dependencies-only", "checksum-freshness"]);
    if prepare {
        cmd.arg("-Zunstable-options").arg("--dependencies-only");
    }
    cmd.env("RUSTC_BOOTSTRAP", "-1");
    cmd
}

pub fn output(p: &Project, expected: &'static str) {
    p.process(p.bin("cache-root"))
        .with_stdout_data(expected)
        .run();
}

pub fn old(path: &Path, bytes: &str) {
    fs::write(path, bytes).unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(946684800))
        .unwrap();
}

pub fn wrapper(p: &Project) -> std::path::PathBuf {
    let bin = p
        .root()
        .join(format!("hook{}", std::env::consts::EXE_SUFFIX));
    fs::write(p.root().join("hook.rs"),r#"
        use std::{env,process::{Command,exit}};
        fn main(){
            let mut args=env::args_os().skip(1);
            let compiler=args.next().unwrap();
            let args:Vec<_>=args.collect();
            let status=Command::new(compiler).args(&args).status().unwrap();
            if status.success() && args.windows(2).any(|a|a[0]=="--crate-name" && a[1]=="cache_dep"){
                if let Some(source)=env::var_os("SWAP_SOURCE"){
                    let source=std::path::PathBuf::from(source);
                    std::fs::rename(source.with_extension("next"),source).unwrap();
                }
                if env::var_os("STOP_REFRESH").is_some(){eprintln!("stopped refresh");exit(75);}
            }
            exit(status.code().unwrap_or(1))
        }
    "#).unwrap();
    p.process("rustc").arg("hook.rs").arg("-o").arg(&bin).run();
    bin
}

pub fn swap(p: &Project) -> std::path::PathBuf {
    let hook = wrapper(p);
    let src = p.root().join("dep/src/lib.rs");
    assert_eq!(ONE.len(), TWO.len());
    old(&src.with_extension("next"), TWO);
    build(p, true)
        .env("RUSTC_WRAPPER", &hook)
        .env("SWAP_SOURCE", &src)
        .run();
    assert_eq!(fs::read_to_string(src).unwrap(), TWO);
    hook
}
