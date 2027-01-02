fn main() {
    println!("cargo:rerun-if-changed=proto/muster.proto");
    println!("cargo:rerun-if-changed=proto/app.proto");
    println!("cargo:rerun-if-changed=proto/desk.proto");
    let mut config = prost_build::Config::new();
    // Keep complete session projections off the RPC dispatch future's stack.
    config.boxed(".muster.v1.AgentSideAnswer.session");
    // Keep `Req::PolicySet` (and so every Request) small: the desk policy
    // inline would size the whole oneof (ADR 0017).
    config.boxed(".muster.v1.Policy.desk");
    config.boxed(".muster.v1.PolicySetRequest.expected");
    // The sharing view is about 3 KB: inline it would grow every
    // ViewModel the core copies through its stack (ADR 0017).
    config.boxed(".muster.app.ViewModel.desk");
    config.boxed(".muster.app.ViewModel.receiver");
    // Gateway profiles are only needed for settings. Keep ordinary
    // operations and their scheduler entries small (ADR 0010).
    config.boxed(".muster.v1.LlmRequest.config");
    config.boxed(".muster.v1.LlmReply.config");
    config.boxed(".muster.app.GatewaySettings.config");
    config.boxed(".muster.app.GatewayView.config");
    config.boxed(".muster.v1.LlmReply.inspection");
    config.boxed(".muster.app.GatewayView.inspection");
    // Preserve the exact legacy settings representation for ordinary profiles.
    for (field, test) in [
        ("LlmRoute.codex", "std::ops::Not::not"),
        ("LlmRoute.claude", "std::ops::Not::not"),
        ("LlmRoute.remote_cli", "std::ops::Not::not"),
        ("LlmRoute.multica", "std::ops::Not::not"),
        ("LlmRoute.paused", "std::ops::Not::not"),
        ("LlmConfig.routes", "Vec::is_empty"),
        ("LlmGateway.adapter", "String::is_empty"),
        ("LlmGateway.disabled", "std::ops::Not::not"),
        ("LlmGateway.device", "Option::is_none"),
        ("LlmGateway.api_key_header", "std::ops::Not::not"),
        ("LlmGateway.keyless", "std::ops::Not::not"),
    ] {
        config.field_attribute(
            format!(".muster.v1.{field}"),
            format!(r#"#[serde(skip_serializing_if = "{test}")]"#),
        );
    }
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
