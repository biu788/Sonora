fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-env-changed=SONORA_PACKAGED");
        println!("cargo:rerun-if-changed=LICENSE");
        println!("cargo:rerun-if-changed=assets/licenses.rc");
        let packaged = std::env::var_os("SONORA_PACKAGED").is_some();
        if packaged {
            println!("cargo:rerun-if-changed=target/sonora-licenses.txt");
        }
        for name in ["client", "server"] {
            println!("cargo:rerun-if-changed=assets/{name}.ico");
            println!("cargo:rerun-if-changed=assets/{name}.rc");
            let defines = if packaged {
                &["SONORA_PACKAGED"][..]
            } else {
                &[]
            };
            embed_resource::compile_for(format!("assets/{name}.rc"), [name], defines)
                .manifest_required()
                .expect("Windows resource compilation failed");
        }
    }
}
