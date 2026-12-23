fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/4dm.rc");
        println!("cargo:rerun-if-changed=assets/4dm.ico");
        embed_resource::compile_for("assets/4dm.rc", ["4dm"], embed_resource::NONE)
            .manifest_required()
            .expect("failed to embed the 4dm Windows icon");
    }
}
