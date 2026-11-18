use super::*;
use serde_json::json;

fn profile(protocol: GatewayProtocol) -> GatewayProfile {
    GatewayProfile {
        schema_version: 1,
        label: "fixture gateway".into(),
        endpoint: "http://127.0.0.1:32123".into(),
        model: "precise:fixture-model".into(),
        protocol,
        credential_env: "AAG_GATEWAY_TOKEN".into(),
        anthropic_auth: None,
    }
}

#[test]
fn all_protocols_derive_fixed_paths_and_native_auth_without_rewriting_models() {
    for (protocol, path) in [
        (GatewayProtocol::AnthropicMessages, "/v1/messages"),
        (
            GatewayProtocol::OpenaiChatCompletions,
            "/v1/chat/completions",
        ),
        (GatewayProtocol::OpenaiResponses, "/v1/responses"),
        (
            GatewayProtocol::GeminiGenerateContent,
            "/v1beta/models/precise%3Afixture-model:generateContent",
        ),
    ] {
        let profile = profile(protocol);
        let provider = load_with_credential(&profile, |name| {
            assert_eq!(name, "AAG_GATEWAY_TOKEN");
            Some("fixture_gateway_key".into())
        })
        .expect("profile");
        assert_eq!(profile.validated_endpoint().expect("endpoint").path(), path);
        assert_eq!(provider.wire_model, profile.model);
        assert!(
            profile
                .validated_endpoint()
                .expect("endpoint")
                .query()
                .is_none()
        );
    }
    let mut profile = profile(GatewayProtocol::AnthropicMessages);
    profile.anthropic_auth = Some(AnthropicAuth::Bearer);
    assert!(load_with_credential(&profile, |_| Some("fixture_gateway_key".into())).is_ok());
}

#[test]
fn models_are_encoded_as_one_path_segment_and_localhost_cannot_resolve_remotely() {
    let mut profile = profile(GatewayProtocol::GeminiGenerateContent);
    profile.model = "vendor/model:variant?#%".into();
    profile.endpoint = "http://localhost:32123/".into();
    let endpoint = profile.validated_endpoint().expect("endpoint");
    assert_eq!(endpoint.host_str(), Some("127.0.0.1"));
    assert_eq!(
        endpoint.path(),
        "/v1beta/models/vendor%2Fmodel%3Avariant%3F%23%25:generateContent"
    );
    assert!(endpoint.query().is_none());
    assert!(endpoint.fragment().is_none());
    profile.endpoint = "http://[::1]:32123".into();
    assert!(profile.validate().is_ok());
}

#[test]
fn invalid_profiles_refuse_before_any_credential_lookup() {
    let base = profile(GatewayProtocol::AnthropicMessages);
    for endpoint in [
        "https://127.0.0.1:32123",
        "http://example.invalid:32123",
        "http://localhost.example:32123",
        "http://0.0.0.0:32123",
        "http://192.0.2.1:32123",
        "http://[::]:32123",
        "http://127.0.0.1:0",
        "http://user@127.0.0.1:32123",
        "http://127.0.0.1:32123/v1",
        "http://127.0.0.1:32123?key=forbidden",
        "http://127.0.0.1:32123#fragment",
    ] {
        let mut value = base.clone();
        value.endpoint = endpoint.into();
        assert!(
            load_with_credential(&value, |_| panic!("invalid profile read credential")).is_err(),
            "accepted invalid endpoint"
        );
    }
    for name in [
        "",
        "1KEY",
        "AAG-KEY",
        "KEY=value",
        "${AAG_GATEWAY_TOKEN}",
        "KEY\n",
        "KEY NAME",
    ] {
        let mut value = base.clone();
        value.credential_env = name.into();
        assert!(value.validate().is_err());
    }
    for model in ["", "a b", "a\n", ".", ".."] {
        let mut value = base.clone();
        value.model = model.into();
        assert!(value.validate().is_err());
    }
    let mut value = base.clone();
    value.model = "m".repeat(257);
    assert!(value.validate().is_err());
    value = base.clone();
    value.schema_version = 2;
    assert!(value.validate().is_err());
    value = base;
    value.protocol = GatewayProtocol::OpenaiResponses;
    value.anthropic_auth = Some(AnthropicAuth::Bearer);
    assert!(value.validate().is_err());
}

#[test]
fn missing_or_malformed_credentials_fail_without_exposing_values() {
    let profile = profile(GatewayProtocol::OpenaiResponses);
    assert!(matches!(
        load_with_credential(&profile, |_| None),
        Err(ProviderError::CredentialUnavailable)
    ));
    for key in [
        "".to_string(),
        "with space".into(),
        "line\nbreak".into(),
        "\0".into(),
        "非ASCII".into(),
        "k".repeat(8193),
    ] {
        assert!(matches!(
            load_with_credential(&profile, |_| Some(key)),
            Err(ProviderError::CredentialInvalid)
        ));
    }
    let provider =
        load_with_credential(&profile, |_| Some("fixture_gateway_key".into())).expect("credential");
    for debug in [format!("{profile:?}"), format!("{provider:?}")] {
        for secret in [
            "fixture_gateway_key",
            "fixture gateway",
            "precise:fixture-model",
            "127.0.0.1",
            "AAG_GATEWAY_TOKEN",
        ] {
            assert!(!debug.contains(secret));
        }
    }
    let mut encoded = serde_json::to_value(profile).expect("json");
    encoded["api_key"] = json!("forbidden-inline-key");
    assert!(serde_json::from_value::<GatewayProfile>(encoded).is_err());
}
