// SPDX-License-Identifier: Apache-2.0

//! Builds the C implementation, the C side of the checks on `ffi`, and the
//! parts of TF-PSA-Crypto that they need.

use std::path::{Path, PathBuf};
use std::{env, fs};

use minijinja::value::Kwargs;
use minijinja::{AutoEscape, Environment, Value, context};
use minijinja_contrib::pycompat::unknown_method_callback;

/// Whether the C can do whole upgrades in the same way as the Rust. If this is
/// false, the tests of whole upgrades are ignored for the C, but always compiled.
/// The other tests always run on both.
const C_UPGRADES: bool = true;

/// The submodule. Nothing here may change it.
const PSA: &str = "../third_party/tf-psa-crypto";

/// The configuration, which is in `psa`.
const PSA_CONFIG: &str = "\"psa_config.h\"";

/// The files of TF-PSA-Crypto that `psa/psa_config.h` needs. Another option
/// there may need more.
const PSA_SOURCES: [&str; 11] = [
    "core/psa_crypto.c",
    "core/psa_crypto_client.c",
    "core/psa_crypto_slot_management.c",
    "drivers/builtin/src/psa_crypto_hash.c",
    "drivers/builtin/src/psa_crypto_rsa.c",
    "drivers/builtin/src/sha256.c",
    "drivers/p256-m/p256-m/p256-m.c",
    "drivers/p256-m/p256-m_driver_entrypoints.c",
    "platform/platform_util.c",
    "platform/threading.c",
    "utilities/constant_time.c",
];

/// The headers that anything using the PSA Crypto API needs.
const PSA_PUBLIC: [&str; 2] = ["include", "drivers/builtin/include"];

/// The other headers that the library itself needs.
const PSA_PRIVATE: [&str; 7] = [
    "core",
    "dispatch",
    "drivers/builtin/src",
    "drivers/pqcp/include",
    "extras",
    "platform",
    "utilities",
];

/// These calls to PSA in the C go to `src/ffi/psa.rs`, which can make them fail.
/// They are all that it uses.
const PSA_SHIMS: [&str; 7] = [
    "hash_setup",
    "hash_update",
    "hash_finish",
    "hash_abort",
    "import_key",
    "verify_hash",
    "destroy_key",
];

fn main() {
    println!("cargo::rustc-check-cfg=cfg(c_upgrades)");
    if C_UPGRADES {
        println!("cargo::rustc-cfg=c_upgrades");
    }

    let psa = Path::new(PSA);
    assert!(
        psa.join("core").is_dir(),
        "TF-PSA-Crypto is missing: run `git submodule update --init`"
    );

    // The linker looks for what each of these needs in those after it.
    build_suitboot(psa);
    build_psa(psa);
    ours(psa)
        .files(["psa/random.c", "c/verify.c"])
        .compile("sim_psa");

    println!("cargo::rerun-if-changed=../c");
    println!("cargo::rerun-if-changed=c");
    println!("cargo::rerun-if-changed=psa");
    println!("cargo::rerun-if-changed=build.rs");
    for directory in ["core", "scripts/data_files", "drivers", "platform"]
        .into_iter()
        .chain(PSA_PUBLIC)
        .chain(PSA_PRIVATE)
    {
        println!("cargo::rerun-if-changed={PSA}/{directory}");
    }
}

/// How to build C that uses the PSA Crypto API.
fn with_psa(psa: &Path) -> cc::Build {
    let mut build = cc::Build::new();
    build
        .include("psa")
        .includes(PSA_PUBLIC.map(|path| psa.join(path)))
        .define("TF_PSA_CRYPTO_CONFIG_FILE", PSA_CONFIG);
    build
}

/// How to build the C of this project.
fn ours(psa: &Path) -> cc::Build {
    let mut build = with_psa(psa);
    build
        .std("c11")
        .warnings(true)
        .extra_warnings(true)
        .warnings_into_errors(true)
        .flag("-pedantic")
        // The C must work without a hosted environment.
        .flag("-ffreestanding");
    build
}

/// Whether a feature of this crate is selected.
fn has_feature(name: &str) -> bool {
    env::var_os(format!("CARGO_FEATURE_{name}")).is_some()
}

/// The image formats: the feature, the file in `c/src/front_end`, and whether it has
/// signatures. At most one can be selected.
const FRONT_ENDS: [(&str, &str, bool); 3] = [
    ("FRONT_END_TEST", "accept_list", false),
    ("FRONT_END_MCUBOOT", "mcuboot", true),
    ("FRONT_END_SUIT", "suit", true),
];

/// The levels of rollback protection: the feature, and the files in `c/src/rollback`.
const ROLLBACK: [(&str, &[&str]); 2] = [
    ("ROLLBACK_COMPARISON", &["comparison", "without_counter"]),
    ("ROLLBACK_COUNTER", &["counter"]),
];

/// The files without any of them.
const NO_ROLLBACK: &[&str] = &["none", "without_counter"];

/// The C is built with the same image format and level of rollback protection as the
/// Rust.
fn build_suitboot(psa: &Path) {
    let sources = fs::read_dir("../c/src").expect("the C sources should be in ../c/src");
    let mut files: Vec<PathBuf> = sources
        .map(|entry| entry.expect("the C sources should be readable").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "c"))
        .collect();
    let signature = PathBuf::from("../c/src/signature.c");
    assert!(files.contains(&signature));

    let mut build = ours(psa);
    let selected: Vec<_> = (FRONT_ENDS.into_iter())
        .filter(|(feature, ..)| has_feature(feature))
        .collect();
    assert!(
        selected.len() <= 1,
        "more than one image format is selected"
    );
    let (front_end, has_signatures) = match selected.first() {
        Some((feature, front_end, has_signatures)) => {
            build.define(&format!("SIM_{feature}"), "1");
            (*front_end, *has_signatures)
        }
        None => ("none", false),
    };
    if has_signatures {
        build.define("SUITBOOT_SIG_ECDSA_P256", "1");
    } else {
        files.retain(|path| *path != signature);
    }
    files.push(format!("../c/src/front_end/{front_end}.c").into());
    let mut levels = ROLLBACK
        .into_iter()
        .filter(|(feature, _)| has_feature(feature));
    let level = levels.next();
    assert!(
        levels.next().is_none(),
        "more than one level of rollback protection is selected"
    );
    if let Some((feature, _)) = level {
        build.define(&format!("SIM_{feature}"), "1");
    }
    let level = level.map_or(NO_ROLLBACK, |(_, files)| files);
    files.extend(
        level
            .iter()
            .map(|name| format!("../c/src/rollback/{name}.c").into()),
    );
    // This is for the front end for SUIT. It needs no keys, so every build can test
    // it.
    files.extend(
        ["cbor", "metadata"].map(|name| format!("../c/src/front_end/suit/{name}.c").into()),
    );
    files.sort();

    for call in PSA_SHIMS {
        let shim = format!("sim_psa_{call}");
        build.define(&format!("psa_{call}"), shim.as_str());
    }
    build.include("../c/include");

    // This is what asks the front end for commands. The calls go to
    // `c/internals.c` first, so that a test can see what they are given.
    let boot = PathBuf::from("../c/src/boot.c");
    assert!(files.contains(&boot));
    files.retain(|path| *path != boot);
    let watched = build
        .clone()
        .define("sb_front_end_next", "sim_front_end_next")
        .file(boot)
        .compile_intermediates();
    build
        .objects(watched)
        .files(files)
        .files(["c/check.c", "c/internals.c"])
        .compile("suitboot_c");
}

fn build_psa(psa: &Path) {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo should set OUT_DIR"));
    generate_wrappers(&psa.join("scripts/data_files"), &out);
    with_psa(psa)
        .files(PSA_SOURCES.map(|path| psa.join(path)))
        .file(out.join("psa_crypto_driver_wrappers_no_static.c"))
        .include(&out)
        .includes(PSA_PRIVATE.map(|path| psa.join(path)))
        .warnings(false)
        // Nearly all of the time of the tests goes on hashing.
        .opt_level(2)
        .compile("tfpsacrypto");
}

/// Generate the two files that are missing from TF-PSA-Crypto.
///
/// Its own `scripts/generate_driver_wrappers.py` needs Python packages and
/// another submodule. All that it does is to fill in these templates, which
/// this does as well, and the result is the same.
fn generate_wrappers(data: &Path, out: &Path) {
    let read = |path: PathBuf| {
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    };
    let json = |name: &str| read(data.join("driver_jsons").join(name));
    let names: Vec<String> = serde_json::from_str(&json("driverlist.json")).unwrap();
    let drivers: Vec<Value> = names
        .iter()
        .map(|name| serde_json::from_str(&json(name)).unwrap())
        .collect();

    let mut templates = Environment::new();
    // These make it behave as Jinja2 does.
    templates.set_keep_trailing_newline(true);
    templates.set_auto_escape_callback(|_| AutoEscape::None);
    templates.set_unknown_method_callback(unknown_method_callback);
    templates.add_filter("indent", indent);
    let outputs = [
        "psa_crypto_driver_wrappers.h",
        "psa_crypto_driver_wrappers_no_static.c",
    ];
    let included = ["OS-template-opaque", "OS-template-transparent"];
    for name in outputs.iter().chain(&included) {
        let name = format!("{name}.jinja");
        let source = read(data.join("driver_templates").join(&name));
        templates.add_template_owned(name, source).unwrap();
    }
    for name in outputs {
        let template = templates.get_template(&format!("{name}.jinja")).unwrap();
        let text = template.render(context! { drivers }).unwrap();
        fs::write(out.join(name), text).unwrap();
    }
}

/// The `indent` filter of Jinja2. The one in minijinja drops a newline at the
/// end, which would put an `#endif` at the end of a line of code.
fn indent(text: &str, width: Option<usize>, options: Kwargs) -> Result<String, minijinja::Error> {
    let width = match width {
        Some(width) => width,
        None => options.get("width")?,
    };
    options.assert_all_used()?;
    let mut result = String::new();
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            result.push('\n');
            if !line.is_empty() {
                result.push_str(&" ".repeat(width));
            }
        }
        result.push_str(line);
    }
    Ok(result)
}
