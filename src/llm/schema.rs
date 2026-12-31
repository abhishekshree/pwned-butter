use std::collections::BTreeSet;

use anyhow::{Context, Result as AnyResult, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use strum::VariantNames;

use crate::models::{ActionType, CoveredCity, LlmAction, OutletType};

// Groq strict mode requires every property, even when its value can be null.
fn object(properties: &Value) -> Value {
    let required: Vec<_> = properties
        .as_object()
        .map_or_default(|map| map.keys().collect());
    json!({"type":"object", "properties":properties, "required":required, "additionalProperties":false})
}

pub fn extraction() -> Value {
    let nullable = json!({"anyOf": [{"type": "string"}, {"type": "null"}]});
    let strings = json!({"type":"array","items":{"type":"string"}});
    let action = object(&json!({
        "sourceIndex": {"type": "integer", "minimum": 0},
        "establishment": {"type":"string"},
        "area": nullable,
        "city": {"anyOf":[{"type":"string","enum":CoveredCity::VARIANTS},{"type":"null"}]},
        "brand": nullable,
        "operator": nullable,
        "outletType": {"anyOf":[{"type":"string","enum":OutletType::VARIANTS},{"type":"null"}]},
        "actionType": {"type":"string","enum":ActionType::VARIANTS},
        "actionDate": {"type":"string"},
        "violations": strings,
        "complianceScore": {"anyOf":[{"type":"integer","minimum":0,"maximum":100},{"type":"null"}]},
        "fssaiNumber": nullable,
        "details": {"type":"string"},
        "platforms": strings
    }));
    object(&json!({"actions":{"type":"array","items":action}}))
}

pub fn triage() -> Value {
    object(&json!({"indices":{"type":"array","items":{"type":"integer","minimum":0}}}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionsResponse {
    actions: Vec<LlmAction>,
}

pub fn parse_actions(text: &str) -> AnyResult<Vec<LlmAction>> {
    let response: ActionsResponse =
        serde_json::from_str(text).context("invalid extraction actions response")?;
    Ok(response.actions)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TriageResponse {
    indices: BTreeSet<usize>,
}

pub fn parse_verdicts(text: &str, count: usize) -> AnyResult<BTreeSet<usize>> {
    let TriageResponse { indices } =
        serde_json::from_str(text).context("invalid triage indices")?;
    ensure!(indices.iter().all(|&i| i < count), "unknown triage source");
    Ok(indices)
}

#[cfg(test)]
#[path = "schema_test.rs"]
mod tests;
