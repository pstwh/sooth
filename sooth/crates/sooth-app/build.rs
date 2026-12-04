use std::path::{Path, PathBuf};
use std::process::Command;

fn output(command: &mut Command) -> String {
    command
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn main() {
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    println!("cargo:rustc-env=SOOTH_RUSTC={}", output(Command::new(rustc).arg("-V")));
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let root = manifest.ancestors().nth(3).map(Path::to_path_buf).unwrap_or_default();
    let root = root.canonicalize().unwrap_or(root);
    let commit = output(
        Command::new("git")
            .args(["-c", "safe.directory=*", "-C"])
            .arg(&root)
            .args(["rev-parse", "HEAD"]),
    );
    println!("cargo:rustc-env=SOOTH_SOURCE_DIR={}", root.display());
    println!("cargo:rustc-env=SOOTH_COMMIT={commit}");
    let git = root.join(".git");
    for watched in ["HEAD", "refs/heads", "packed-refs"] {
        let path = git.join(watched);
        if path.exists() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
    sooth_i18n::build::bundle();
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/icon.ico");
        if let Err(error) = resource.compile() {
            println!("cargo:warning=could not embed the Windows icon: {error}");
        }
    }
}
