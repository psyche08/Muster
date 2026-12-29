// Adapted from CC Switch c4c6674, Copyright (c) 2025 Jason Young. See LICENSE-CC-Switch.
use serde_json::Value as JsonValue;
/// Codex 会话中途切换推理档位时，只在 `input` 末尾追加一条 `configuration_update`，顶层
/// `reasoning.effort` 仍是会话起始档位（#11005）。返回最后一条带非空档位的更新；没有就是
/// `None`，以顶层为准。
pub(crate) fn codex_configuration_update_effort(body: &JsonValue) -> Option<&str> {
    body.get("input")?
        .as_array()?
        .iter()
        .rev()
        .filter(|item| item.get("type").and_then(JsonValue::as_str) == Some("configuration_update"))
        .filter_map(|item| item.pointer("/reasoning/effort")?.as_str())
        .find(|effort| !effort.trim().is_empty())
}

/// 把 [`codex_configuration_update_effort`] 写进顶层 `reasoning.effort`，给不认更新条目的
/// 上游和只读顶层的格式转换用；`reasoning` 的其余字段不动。没有更新条目时请求不变。返回
/// 是否改了请求。
pub(crate) fn sync_codex_configuration_update_effort(body: &mut JsonValue) -> bool {
    let Some(effort) = codex_configuration_update_effort(body).map(str::to_owned) else {
        return false;
    };
    if body
        .pointer("/reasoning/effort")
        .and_then(JsonValue::as_str)
        == Some(effort.as_str())
    {
        return false;
    }
    match body.get_mut("reasoning").and_then(JsonValue::as_object_mut) {
        Some(reasoning) => {
            reasoning.insert("effort".to_string(), JsonValue::String(effort));
        }
        None => body["reasoning"] = serde_json::json!({ "effort": effort }),
    }
    true
}
