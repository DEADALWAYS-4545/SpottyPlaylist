use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/spottyplaylist.rc");
    println!("cargo:rerun-if-changed=assets/spottyplaylist.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let rc_file = manifest_dir.join("assets").join("spottyplaylist.rc");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let res_file = out_dir.join("spottyplaylist.res");

    // Compile the Windows .ico resource into the binary using Windows SDK rc.exe (zero extra crates).
    let status = Command::new("rc.exe")
        .args([
            "/nologo",
            "/fo",
            &res_file.to_string_lossy(),
            &rc_file.to_string_lossy(),
        ])
        .status();

    match status {
        Ok(s) if s.success() && res_file.exists() => {
            println!(
                "cargo:rustc-link-arg-bin=SpottyPlaylist={}",
                res_file.display()
            );
        }
        Ok(s) => {
            println!("cargo:warning=rc.exe exited with {s}; SpottyPlaylist.exe will use default icon");
        }
        Err(err) => {
            println!(
                "cargo:warning=rc.exe not found ({err}); run from MSVC vcvars64 to embed exe icon"
            );
        }
    }
}
