use sha2::{Digest, Sha256};
use std::{fs, path::Path};

fn collect(path: &Path, files: &mut Vec<std::path::PathBuf>) {
    if path.is_dir() {
        for child in fs::read_dir(path).expect("read engine source directory") {
            collect(&child.expect("read engine source entry").path(), files);
        }
    } else {
        files.push(path.to_owned());
    }
}

fn main() {
    let mut files = Vec::new();
    for input in ["src", "schemas", "packs", "Cargo.lock", "build.rs"] {
        println!("cargo:rerun-if-changed={input}");
        collect(Path::new(input), &mut files);
    }
    files.sort();
    let mut fingerprint = Sha256::new();
    for path in files {
        let name = path.to_string_lossy().replace('\\', "/");
        fingerprint.update((name.len() as u64).to_le_bytes());
        fingerprint.update(name);
        let data = fs::read(path).expect("read engine source file");
        fingerprint.update((data.len() as u64).to_le_bytes());
        fingerprint.update(data);
    }
    let digest = format!("{:x}", fingerprint.finalize());
    println!(
        "cargo:rustc-env=ULPF_ENGINE_FINGERPRINT=ulpf-{}-{}",
        env!("CARGO_PKG_VERSION"),
        &digest[..16]
    );
}
