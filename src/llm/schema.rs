use anyhow::{Context, Result as AnyResult};
use serde_json::{Value, json};

use crate::models::LlmAction;

const CITIES: &[&str] = &["Mumbai", "Navi Mumbai", "Pune", "Thane", "Lonavala"];
const ACTION_TYPES: &[&str] = &[
    "licence_suspension",
    "stop_business",
    "improvement_notice",
    "sealing",
    "seizure",
    "inspection",
    "reopened",
];
const OUTLET_TYPES: &[&str] = &[
    "restaurant",
    "cloud_kitchen",
    "quick_commerce",
    "warehouse",
    "dhaba",
    "hotel",
    "bakery",
    "club",
    "mess",
    "dairy",
    "street_vendor",
    "other",
];

/// Strict provider schema for extraction responses. Optional values are nullable
/// because strict JSON Schema requires every property to be present.
pub(crate) fn extraction() -> Value {
    let nullable_string = json!({
        "anyOf": [{"type": "string"}, {"type": "null"}]
    });
    json!({
        "type": "object",
        "properties": {
            "actions": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "sourceIndex": {"type": "integer", "minimum": 0},
                        "establishment": {"type": "string"},
                        "area": nullable_string,
                        "city": {
                            "anyOf": [
                                {"type": "string", "enum": CITIES},
                                {"type": "null"}
                            ]
                        },
                        "brand": nullable_string,
                        "operator": nullable_string,
                        "outletType": {
                            "anyOf": [
                                {"type": "string", "enum": OUTLET_TYPES},
                                {"type": "null"}
                            ]
                        },
                        "actionType": {"type": "string", "enum": ACTION_TYPES},
                        "actionDate": {"type": "string"},
                        "violations": {"type": "array", "items": {"type": "string"}},
                        "complianceScore": {
                            "anyOf": [
                                {"type": "integer", "minimum": 0, "maximum": 100},
                                {"type": "null"}
                            ]
                        },
                        "fssaiNumber": nullable_string,
                        "details": {"type": "string"},
                        "platforms": {"type": "array", "items": {"type": "string"}}
                    },
                    "required": [
                        "sourceIndex", "establishment", "area", "city", "brand",
                        "operator", "outletType", "actionType", "actionDate", "violations",
                        "complianceScore", "fssaiNumber", "details", "platforms"
                    ],
                    "additionalProperties": false
                }
            }
        },
        "required": ["actions"],
        "additionalProperties": false
    })
}

/// Strict provider schema for triage responses.
pub(crate) fn triage() -> Value {
    json!({
        "type": "object",
        "properties": {
            "indices": {
                "type": "array",
                "items": {"type": "integer", "minimum": 0}
            }
        },
        "required": ["indices"],
        "additionalProperties": false
    })
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionsResponse {
    actions: Vec<LlmAction>,
}

pub(crate) fn parse_actions(text: &str) -> AnyResult<Vec<LlmAction>> {
    let response: ActionsResponse =
        serde_json::from_str(text).context("invalid extraction actions response")?;
    Ok(response.actions)
}

#[cfg(test)]
#[path = "schema_test.rs"]
mod tests;
