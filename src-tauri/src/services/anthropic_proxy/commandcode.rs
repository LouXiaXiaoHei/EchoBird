use serde_json::{json, Value};

use crate::services::commandcode_session::is_commandcode_url;

/// Command Code validates adjacent user messages as a single turn. Claude Code
/// can insert notifications between the results of parallel tool calls.
pub(crate) fn order_tool_results(url: &str, body: &mut Value) {
    if !is_commandcode_url(url) {
        return;
    }
    let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) else {
        return;
    };
    for turn in messages.split_mut(|m| {
        m["role"] != "user" || !matches!(m["content"], Value::Array(_) | Value::String(_))
    }) {
        let blocks = turn.iter().flat_map(|m| match &m["content"] {
            Value::Array(blocks) => blocks.as_slice(),
            text => std::slice::from_ref(text),
        });
        if blocks.is_sorted_by_key(|b| b["type"] != "tool_result") {
            continue;
        }

        // Move blocks, not messages. Keep message metadata and the relative
        // order of both groups, including nested results and cache markers.
        for message in &mut *turn {
            let content = &mut message["content"];
            if content.is_string() {
                *content = json!([{"type":"text","text":content.take()}]);
            }
        }
        let (results, rest): (Vec<_>, Vec<_>) = content_blocks(turn)
            .map(Value::take)
            .partition(|b| b["type"] == "tool_result");
        for (slot, block) in content_blocks(turn).zip(results.into_iter().chain(rest)) {
            *slot = block;
        }
    }
}

fn content_blocks(turn: &mut [Value]) -> impl Iterator<Item = &mut Value> {
    turn.iter_mut()
        .filter_map(|m| m["content"].as_array_mut())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://api.commandcode.ai/provider/v1/messages";

    #[test]
    fn keeps_results_and_other_blocks_stable_within_each_turn() {
        let text = json!({"type":"text","text":"status"});
        let image = json!({"type":"image","source":{"type":"url","url":"https://example.org/a"}});
        let a = json!({"type":"tool_result","tool_use_id":"a","content":[text,image]});
        let b = json!({"type":"tool_result","tool_use_id":"b","content":"done"});
        let c = json!({"type":"tool_result","tool_use_id":"c","content":"ok"});
        let mut body = json!({"messages":[
            {"role":"user","content":[text,a,image,b]},
            {"role":"assistant","content":[{"type":"tool_use","id":"c"}]},
            {"role":"user","content":"notice"},
            {"role":"user","content":[c]}
        ]});
        let mut expected = body.clone();
        expected["messages"][0]["content"] = json!([a, b, text, image]);
        expected["messages"][2]["content"] = json!([c]);
        expected["messages"][3]["content"] = json!([{"type":"text","text":"notice"}]);
        order_tool_results(URL, &mut body);
        assert_eq!(body, expected);
        order_tool_results(URL, &mut body);
        assert_eq!(body, expected);
    }

    #[test]
    fn preserves_ordered_turns_and_unknown_message_shapes() {
        let mut body = json!({"messages":[
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"a","content":"done"}]},
            {"role":"user","content":"keep this string"},
            {"role":"user","content":null},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"b","content":"done"}]},
            {"role":"assistant","content":[{"type":"text"},{"type":"tool_result"}]}
        ]});
        let original = body.clone();
        order_tool_results(URL, &mut body);
        assert_eq!(body, original);
    }
}
