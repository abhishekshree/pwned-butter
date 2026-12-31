#![allow(clippy::expect_used, clippy::unwrap_used)]

use serde_json::{Value, json};

use super::*;

fn valid_action() -> Value {
    json!({
        "sourceIndex": 0,
        "establishment": "Sample Cafe",
        "area": null,
        "city": "Mumbai",
        "brand": null,
        "operator": null,
        "outletType": "restaurant",
        "actionType": "inspection",
        "actionDate": "2026-08-11",
        "violations": ["unlabelled food"],
        "complianceScore": null,
        "fssaiNumber": null,
        "details": "Inspectors found unlabelled food at the outlet.",
        "platforms": []
    })
}

#[test]
fn schemas_require_closed_objects_and_full_action_shape() {
    let extraction = extraction();
    assert_eq!(extraction["additionalProperties"], false);
    assert_eq!(extraction["required"], json!(["actions"]));
    let action = &extraction["properties"]["actions"]["items"];
    assert_eq!(action["additionalProperties"], false);
    let fields = valid_action();
    let required = action["required"].as_array().unwrap();
    assert_eq!(required.len(), fields.as_object().unwrap().len());
    for field in required {
        assert!(
            fields.get(field.as_str().unwrap()).is_some(),
            "unexpected schema field {field}"
        );
    }
    assert!(
        action["properties"]["actionType"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("improvement_notice"))
    );
    assert!(
        action["properties"]["outletType"]["anyOf"][0]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("cloud_kitchen"))
    );
    assert_eq!(
        action["properties"]["violations"]["items"]["type"],
        "string"
    );
    assert_eq!(action["properties"]["platforms"]["items"]["type"], "string");

    let triage = triage();
    assert_eq!(triage["additionalProperties"], false);
    assert_eq!(triage["required"], json!(["indices"]));
}

#[test]
fn parses_strict_actions_response() {
    let text = json!({"actions": [valid_action()]}).to_string();
    let actions = parse_actions(&text).expect("valid actions response");
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].establishment, "Sample Cafe");
}

#[test]
fn rejects_unknown_top_level_and_wrong_shape_action_fields() {
    let mut unknown = valid_action();
    unknown["surprise"] = json!(true);

    for response in [
        json!({"actions": [unknown]}),
        json!({"actions": [json!({"establishment": "Missing required fields"})]}),
        json!([valid_action()]),
        json!({"actions": [], "extra": true}),
        json!({"actions": [valid_action()], "extra": true}),
    ] {
        assert!(
            parse_actions(&response.to_string()).is_err(),
            "accepted invalid response {response}"
        );
    }
}

#[test]
fn indices_are_unique_and_in_input_order() -> AnyResult<()> {
    assert_eq!(
        parse_verdicts(r#"{"indices":[3,1,3]}"#, 4)?,
        BTreeSet::from([1, 3])
    );
    assert!(parse_verdicts(r#"{"indices":[]}"#, 2)?.is_empty());
    Ok(())
}

#[test]
fn invalid_indices_fail_the_whole_batch_for_fallback() {
    for text in [
        r#"{"indices":[0,2]}"#,
        r#"{"indices":[-1]}"#,
        r#"{"indices":[1,null]}"#,
        r#"{"indices":[],"extra":true}"#,
        "[0]",
        "```json\n{\"indices\":[0]}\n```",
        "no results",
    ] {
        assert!(parse_verdicts(text, 2).is_err(), "accepted {text}");
    }
}
