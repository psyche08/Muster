fn main() {
    println!("cargo:rerun-if-changed=proto/muster.proto");
    println!("cargo:rerun-if-changed=proto/app.proto");
    println!("cargo:rerun-if-changed=proto/desk.proto");
    let mut config = prost_build::Config::new();
    // Keep complete session projections off the RPC dispatch future's stack.
    config.boxed(".muster.v1.AgentSideAnswer.session");
    // Keep `Req::PolicySet` (and so every Request) small: the desk policy
    // inline would size the whole oneof (ADR 0426).
    config.boxed(".muster.v1.Policy.desk");
    // The sharing view is about 3 KB: inline it would grow every
    // ViewModel the core copies through its stack (ADR 0436).
    config.boxed(".muster.app.ViewModel.desk");
    config.type_attribute(".", "#[derive(serde::Serialize, serde::Deserialize)]");
    config.message_attribute(".", "#[serde(default, deny_unknown_fields)]");
    config.enum_attribute(".", "#[serde(rename_all = \"snake_case\")]");
    config.protoc_executable(protoc_bin_vendored::protoc_bin_path().expect("vendored protoc"));
    config
        .compile_protos(
            &["proto/muster.proto", "proto/app.proto", "proto/desk.proto"],
            &["proto"],
        )
        .expect("compile muster.proto, app.proto and desk.proto");
}
