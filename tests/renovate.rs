//! `renovate.json`: green minor and patch updates merge themselves.

use serde_json::Value;

fn config() -> Value {
    serde_json::from_str(include_str!("../renovate.json")).unwrap()
}

fn rules(config: &Value) -> &[Value] {
    config["packageRules"].as_array().map_or(&[], Vec::as_slice)
}

#[test]
fn minor_and_patch_updates_automerge() {
    let config = config();
    let rule = rules(&config)
        .iter()
        .find(|r| r["automerge"] == true)
        .expect("a rule with automerge");
    assert_eq!(rule["platformAutomerge"], true);
    let types: Vec<_> = rule["matchUpdateTypes"]
        .as_array()
        .expect("matchUpdateTypes")
        .iter()
        .map(|t| t.as_str().unwrap())
        .collect();
    assert_eq!(types, ["minor", "patch", "pin", "digest"]);
}

#[test]
fn releases_age_a_week_before_merging() {
    assert_eq!(config()["minimumReleaseAge"], "7 days");
}

#[test]
fn kube_and_k8s_openapi_share_one_pr() {
    let config = config();
    let rule = rules(&config)
        .iter()
        .find(|r| r["groupName"] == "kube")
        .expect("a kube group");
    assert_eq!(
        rule["matchPackageNames"],
        serde_json::json!(["kube", "k8s-openapi"])
    );
}
