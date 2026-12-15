use super::*;
use serde_json::{Value, json};

fn gateway(mode: &str) -> Value {
    json!({"mode":mode,"gateway_profile":{"schema_version":1,"label":"fixture","endpoint":"http://127.0.0.1:32123","model":"precise:fixture-model","protocol":"openai_responses","credential_env":"AAG_GATEWAY_TOKEN"}})
}
fn parse(value: Value) -> Result<Bootstrap, &'static str> {
    Bootstrap::parse(&serde_json::to_vec(&value).expect("JSON"))
}

#[test]
fn old_valid_bootstraps_remain_accepted_and_probe_default_is_unchanged() {
    let legacy = parse(json!({"mode":"probe","cc_switch_database":"fixture.sqlite3","selection":{"app_type":"claude","provider_id":"fixture"}})).expect("legacy");
    assert_eq!(legacy.probe_output_tokens(), 1024);
    assert!(legacy.gateway_profile.is_none());
    assert!(parse(json!({"mode":"inventory","cc_switch_database":"fixture.sqlite3"})).is_ok());
    assert!(parse(json!({"mode":"serve","cc_switch_database":"fixture.sqlite3","selection":{"app_type":"opencode","provider_id":"fixture"},"peer_id":"fixture","bearer_token":"fixture-supervisor-token"})).is_ok());
}

#[test]
fn gateway_source_is_exclusive_and_never_falls_back_to_a_legacy_database() {
    for field in ["cc_switch_database", "selection"] {
        let mut value = gateway("probe");
        value[field] = if field == "selection" {
            json!({"app_type":"claude","provider_id":"fixture"})
        } else {
            json!("fixture.sqlite3")
        };
        assert_eq!(
            parse(value).expect_err("mixed sources"),
            "peer_conflicting_provider_sources"
        );
    }
    assert_eq!(
        parse(gateway("inventory")).expect_err("inventory"),
        "peer_gateway_inventory_unsupported"
    );
    assert!(parse(gateway("serve")).is_ok());
    let mut value = gateway("probe");
    value["gateway_profile"]["api_key"] = json!("forbidden-inline-key");
    assert_eq!(
        parse(value).expect_err("inline secret"),
        "peer_invalid_bootstrap"
    );
}

#[test]
fn probe_token_bounds_and_bootstrap_size_are_checked_before_loading_a_provider() {
    for bound in [0, 4097] {
        let mut value = gateway("probe");
        value["max_output_tokens"] = json!(bound);
        assert_eq!(
            parse(value).expect_err("bound"),
            "peer_probe_bounds_invalid"
        );
    }
    for bound in [1, 256, 1024, 4096] {
        let mut value = gateway("probe");
        value["max_output_tokens"] = json!(bound);
        assert_eq!(parse(value).expect("bound").probe_output_tokens(), bound);
    }
    let mut value = gateway("serve");
    value["max_output_tokens"] = json!(32);
    assert_eq!(
        parse(value).expect_err("probe only"),
        "peer_probe_bounds_invalid"
    );
    assert_eq!(
        Bootstrap::parse(&vec![b' '; MAX_BOOTSTRAP_BYTES + 1]).expect_err("size"),
        "peer_input_too_large"
    );
    let mut value = gateway("probe");
    value["max_output_tokens"] = json!(2.5);
    assert!(parse(value).is_err());
}
