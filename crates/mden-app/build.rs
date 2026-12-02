fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // GPUI's Windows backend loads the icon with resource ID 1 from the executable.
        let resource = "../../packaging/windows/mden.rc";
        println!("cargo:rerun-if-changed={resource}");
        println!("cargo:rerun-if-changed=../../assets/icons/mden/mden.ico");
        embed_resource::compile_for(resource, ["mden"], embed_resource::NONE)
            .manifest_required()
            .expect("could not embed the MDen Windows icon");
    }
}
