// SPDX-License-Identifier: Apache-2.0

//! Builds the C implementation, and the C side of the checks on `ffi`.

use std::path::PathBuf;

fn main() {
    let sources = std::fs::read_dir("../c/src").expect("the C sources should be in ../c/src");
    let mut files: Vec<PathBuf> = sources
        .map(|entry| entry.expect("the C sources should be readable").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "c"))
        .collect();
    files.sort();
    files.push("c/check.c".into());

    cc::Build::new()
        .files(files)
        .include("../c/include")
        .std("c11")
        .warnings(true)
        .extra_warnings(true)
        .warnings_into_errors(true)
        .flag("-pedantic")
        // The C must work without a hosted environment.
        .flag("-ffreestanding")
        .compile("suitboot_c");

    println!("cargo::rerun-if-changed=../c");
    println!("cargo::rerun-if-changed=c");
    println!("cargo::rerun-if-changed=build.rs");
}
