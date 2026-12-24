//! Embeds the package to install. `YARUMI_SETUP_PAYLOAD` names a .tar.gz of the assembled Yarumi Photo folder
//! (scripts/package-windows.ps1 makes it); without it the setup is built empty and says so when run.
use std::path::PathBuf;

fn main() {
    // The setup and uninstaller show Yarumi Photo's icon too.
    let rc = "../../assets/icons/yarumi-photo.rc";
    println!("cargo:rerun-if-changed={rc}");
    println!("cargo:rerun-if-changed=../../assets/icons/yarumi-photo.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile(rc, embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }

    println!("cargo:rerun-if-env-changed=YARUMI_SETUP_PAYLOAD");
    let path = match std::env::var_os("YARUMI_SETUP_PAYLOAD") {
        Some(p) => {
            let p = PathBuf::from(p);
            assert!(p.is_file(), "YARUMI_SETUP_PAYLOAD: {} is not a file", p.display());
            println!("cargo:rerun-if-changed={}", p.display());
            p
        }
        None => {
            let p = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("empty-payload.tar.gz");
            std::fs::write(&p, b"").unwrap();
            p
        }
    };
    println!("cargo:rustc-env=YARUMI_PAYLOAD={}", path.display());
}
