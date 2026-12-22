use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=icon.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    // Only needed for the GNU toolchain (the one used to build this project).
    // For MSVC, the resource can be embedded with `rc.exe`/link.exe instead.
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let obj = out_dir.join("icon.o");
    let status = Command::new("windres")
        .arg("icon.rc")
        .arg("-O")
        .arg("coff")
        .arg("-o")
        .arg(&obj)
        .current_dir(&manifest)
        .status();
    match status {
        Ok(s) if s.success() => {
            println!("cargo:rustc-link-arg={}", obj.display());
        }
        _ => {
            println!("cargo:warning=windres not found; building without the embedded app icon");
        }
    }
}
