fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/eve-weapon-intel.ico");

    // Embed a real Win32 icon resource in the GUI PE file, not just
    // the icon assigned to the window at runtime. The CLI stays unchanged.
    if matches!(std::env::var("CARGO_CFG_TARGET_OS").as_deref(), Ok("windows")) {
        embed_resource::compile_for("app.rc", &["eve-log-parser"], embed_resource::NONE)
            .manifest_required()
            .expect("could not embed the Windows application icon; install the Windows SDK resource compiler");
    }
}
