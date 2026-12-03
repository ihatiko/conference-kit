fn main() {
    tauri_build::build();

    let schema_dir = "src/pipeline/keynote_native/schema";
    let protos: Vec<_> = std::fs::read_dir(schema_dir)
        .expect("keynote_native schema dir must exist")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("proto"))
        .collect();

    prost_build::Config::new()
        .out_dir(std::env::var("OUT_DIR").unwrap())
        .compile_protos(&protos, &[schema_dir])
        .expect("failed to compile vendored iWork .proto schemas");

    // The directory too, so an added .proto regenerates the bindings.
    println!("cargo:rerun-if-changed={schema_dir}");
    for proto in &protos {
        println!("cargo:rerun-if-changed={}", proto.display());
    }
}
