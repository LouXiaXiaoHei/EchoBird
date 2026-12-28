use serde_json::{json, Value};

use crate::services::commandcode_session::is_commandcode_url;

/// Command Code validates adjacent user messages as a single turn. Claude Code
/// can insert notifications between the results of parallel tool calls.
pub(crate) fn normalize_tool_results(url: &str, body: &mut Value) {
    if !is_commandcode_url(url) {
        return;
    }
    let lift_images = body["model"] == "deepseek/deepseek-v4.1-flash";
    let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) else {
        return;
    };
    for turn in messages.split_mut(|m| {
        m["role"] != "user" || !matches!(m["content"], Value::Array(_) | Value::String(_))
    }) {
        order_tool_results(turn);
        if lift_images {
            lift_tool_images(turn);
        }
    }
}

fn order_tool_results(turn: &mut [Value]) {
    let blocks = turn.iter().flat_map(|m| match &m["content"] {
        Value::Array(blocks) => blocks.as_slice(),
        text => std::slice::from_ref(text),
    });
    if blocks.is_sorted_by_key(|b| b["type"] != "tool_result") {
        return;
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

// Command Code's DeepSeek adapter accepts user images but rejects them inside
// tool_result, even in past turns. Keep a reference in the original position
// and move the image itself after ALL parallel results, before unrelated text.
fn lift_tool_images(turn: &mut [Value]) {
    let mut images = Vec::new();
    let mut destination = None;
    for message in turn {
        let Some(blocks) = message["content"].as_array_mut() else {
            continue;
        };
        let end = blocks.partition_point(|b| b["type"] == "tool_result");
        if end == 0 {
            continue;
        }
        for result in &mut blocks[..end] {
            let Some(parts) = result.get_mut("content").and_then(Value::as_array_mut) else {
                continue;
            };
            for part in parts.iter_mut().filter(|part| part["type"] == "image") {
                let label = format!("[Tool image {}]", images.len() + 1);
                let marker = json!({"type":"text","text":label});
                images.push([marker.clone(), std::mem::replace(part, marker)]);
            }
        }
        destination = Some((blocks, end));
    }
    if let Some((blocks, end)) = destination.filter(|_| !images.is_empty()) {
        blocks.splice(end..end, images.into_iter().flatten());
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
    fn lifts_mixed_images_in_history_and_resets_numbering_after_assistant() {
        let png = json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":"fixture"}});
        let other = json!({"type":"image","source":{"type":"url","url":"https://example.org/b"}});
        let text = json!({"type":"text","text":"caption"});
        let one = json!({"type":"text","text":"[Tool image 1]"});
        let two = json!({"type":"text","text":"[Tool image 2]"});
        let mut body = json!({"model":"deepseek/deepseek-v4.1-flash","stream":true,"messages":[
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"a","content":[png,text,other],"is_error":true},text,other]},
            {"role":"assistant","content":[{"type":"tool_use","id":"b"}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"b","content":[png],"cache_control":{"type":"ephemeral"}}]}
        ]});
        let original = body.clone();
        normalize_tool_results(
            "https://api.commandcode.ai.example.com/v1/messages",
            &mut body,
        );
        assert_eq!(body, original);
        let mut expected = original;
        let mut a = expected["messages"][0]["content"][0].take();
        a["content"] = json!([one, text, two]);
        expected["messages"][0]["content"] = json!([a, one, png, two, other, text, other]);
        let mut b = expected["messages"][2]["content"][0].take();
        b["content"] = json!([one]);
        expected["messages"][2]["content"] = json!([b, one, png]);
        normalize_tool_results(URL, &mut body);
        assert_eq!(body, expected);
        normalize_tool_results(URL, &mut body);
        assert_eq!(body, expected);
    }

    #[test]
    fn keeps_results_and_other_blocks_stable_within_each_turn() {
        let text = json!({"type":"text","text":"status"});
        let image = json!({"type":"image","source":{"type":"url","url":"https://example.org/a"}});
        let a = json!({"type":"tool_result","tool_use_id":"a","content":[text,image]});
        let b = json!({"type":"tool_result","tool_use_id":"b","content":"done"});
        let c = json!({"type":"tool_result","tool_use_id":"c","content":"ok"});
        let mut body = json!({"model":"claude-opus-5-5","messages":[
            {"role":"user","content":[text,a,image,b]},
            {"role":"assistant","content":[{"type":"tool_use","id":"c"}]},
            {"role":"user","content":"notice"},
            {"role":"user","content":[c]}
        ]});
        let mut expected = body.clone();
        expected["messages"][0]["content"] = json!([a, b, text, image]);
        expected["messages"][2]["content"] = json!([c]);
        expected["messages"][3]["content"] = json!([{"type":"text","text":"notice"}]);
        normalize_tool_results(URL, &mut body);
        assert_eq!(body, expected);
        normalize_tool_results(URL, &mut body);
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
        normalize_tool_results(URL, &mut body);
        assert_eq!(body, original);
    }
}
