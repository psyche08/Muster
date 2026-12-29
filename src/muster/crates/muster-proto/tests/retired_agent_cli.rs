use muster_proto::{Message, app, v1};

#[test]
fn retired_cli_creation_fields_cannot_dispatch_an_operation() {
    // Old length-delimited agent_create request 46 and intent 35, each with
    // an empty payload. Reserved fields must never be reused for new actions.
    let rpc = v1::Request::decode(&[0xf2, 0x02, 0x00][..]).unwrap();
    assert!(rpc.req.is_none());
    let intent = app::Intent::decode(&[0x9a, 0x02, 0x00][..]).unwrap();
    assert!(intent.it.is_none());
}

#[test]
fn unknown_gateway_operation_cannot_create_a_personal_session() {
    // Compatibility probe: even if the payload looks exactly like a valid
    // legacy creation request, a new top-level operation must not dispatch it.
    // Using another optional field on OrcaCreateRequest would fail this test.
    let create = v1::OrcaCreateRequest {
        directory: "/example".into(),
        agent: "codex-cli".into(),
        op_id: "example".into(),
        ..Default::default()
    };
    let mut bytes = vec![0xe2, 0x17]; // Unknown length-delimited oneof field 380.
    create.encode_length_delimited(&mut bytes).unwrap();
    assert!(v1::Request::decode(bytes.as_slice()).unwrap().req.is_none());
}

#[test]
fn managed_creation_never_reaches_a_personal_only_decoder() {
    #[derive(Clone, PartialEq, Message)]
    struct Legacy {
        #[prost(message, optional, tag = "63")]
        personal: Option<v1::OrcaCreateRequest>,
    }
    let request = v1::Request {
        req: Some(v1::request::Req::GatewayCliCreate(
            v1::GatewayCliCreateRequest {
                directory: "/example".into(),
                agent: "codex".into(),
                op_id: "example".into(),
                handle: "selection".into(),
                version: "group.version".into(),
                ..Default::default()
            },
        )),
    };
    let old = Legacy::decode(request.encode_to_vec().as_slice()).unwrap();
    assert!(old.personal.is_none());
    // Field 8 from an old sender remains visible for explicit rejection.
    let retired = v1::OrcaCreateRequest::decode(&[0x42, 0x03, b'o', b'l', b'd'][..]).unwrap();
    assert_eq!(retired.retired_model, "old");
    assert!(v1::multica_route::Kind::try_from(4).is_err());
}
