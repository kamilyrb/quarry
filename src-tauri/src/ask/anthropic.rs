//! The Anthropic Messages API as a [`Provider`]: one streamed request per model turn.

use std::time::Duration;

use serde_json::{Value, json};

use super::{Message, Provider, ProviderSettings, ToolCall, ToolSpec, Turn};
use crate::error::{AppError, AppResult};

const API_VERSION: &str = "2026-10-21";
const MAX_TOKENS: u32 = 16_000;

pub struct Anthropic {
    http: reqwest::Client,
    url: String,
    model: String,
    key: String,
}

fn failed(what: impl std::fmt::Display) -> AppError {
    AppError::Invalid(format!("the model provider: {what}"))
}

impl Anthropic {
    pub fn new(settings: &ProviderSettings, key: &str) -> AppResult<Self> {
        let http = reqwest::Client::builder()
            // The key and the data go to the saved endpoint only, never where it points next.
            .redirect(reqwest::redirect::Policy::none())
            // Nor through HTTP_PROXY: that hop is neither sealed nor shown, and for a local
            // gateway it would carry the key in clear.
            .no_proxy()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(120))
            .build()
            .map_err(failed)?;
        Ok(Self {
            http,
            url: format!("{}/v1/messages", settings.base_url()),
            model: settings.model.clone(),
            key: key.to_string(),
        })
    }

    fn body(&self, system: &str, messages: &[Message], tools: &[ToolSpec]) -> Value {
        let messages: Vec<Value> = messages
            .iter()
            .map(|m| match m {
                Message::User(text) => json!({"role": "user", "content": text}),
                // Sent back unchanged: thinking blocks are only valid exactly as they came.
                Message::Assistant(raw) => json!({"role": "assistant", "content": raw}),
                Message::ToolResults(results) => json!({
                    "role": "user",
                    "content": results.iter().map(|r| json!({
                        "type": "tool_result",
                        "tool_use_id": r.id,
                        "content": r.content,
                        "is_error": r.is_error,
                    })).collect::<Vec<_>>(),
                }),
            })
            .collect();
        json!({
            "model": self.model,
            "max_tokens": MAX_TOKENS,
            "stream": true,
            "system": system,
            "tools": tools.iter().map(|t| json!({
                "name": t.name,
                "description": t.description,
                "input_schema": t.input_schema,
            })).collect::<Vec<_>>(),
            "messages": messages,
        })
    }
}

impl Provider for Anthropic {
    async fn turn(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolSpec],
        on_text: &(dyn Fn(&str) + Send + Sync),
    ) -> AppResult<Turn> {
        let mut response = self
            .http
            .post(&self.url)
            .header("x-api-key", &self.key)
            .header("anthropic-version", API_VERSION)
            .header("content-type", "application/json")
            .body(self.body(system, messages, tools).to_string())
            .send()
            .await
            // The URL is the saved endpoint; reqwest's message never holds headers.
            .map_err(failed)?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            let message = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
                .unwrap_or_else(|| body.chars().take(300).collect());
            return Err(failed(format!("{status}: {message}")));
        }
        let mut reader = Reader::default();
        let mut buffer: Vec<u8> = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(failed)? {
            buffer.extend_from_slice(&chunk);
            if buffer.len() > 8 << 20 {
                return Err(failed("a stream line is too long"));
            }
            while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buffer.drain(..=end).collect();
                // Server-sent events: only `data:` lines carry anything; each is one JSON event.
                if let Some(data) = std::str::from_utf8(&line)
                    .ok()
                    .and_then(|l| l.trim_end().strip_prefix("data:"))
                {
                    let event: Value = serde_json::from_str(data.trim_start())
                        .map_err(|e| failed(format!("unreadable stream ({e})")))?;
                    reader.event(&event, on_text)?;
                }
            }
        }
        reader.finish()
    }
}

/// Rebuilds the message from its stream events. Blocks are kept as the API sent them, whatever
/// their type, because the next request must return them unchanged.
#[derive(Default)]
struct Reader {
    blocks: Vec<Value>,
    /// The JSON of a tool call's input arrives in pieces, per block.
    inputs: Vec<String>,
    stop_reason: Option<String>,
}

impl Reader {
    fn event(&mut self, event: &Value, on_text: &(dyn Fn(&str) + Send + Sync)) -> AppResult<()> {
        let index = event["index"].as_u64().unwrap_or(0) as usize;
        if index > 256 {
            return Err(failed("too many blocks in one message"));
        }
        match event["type"].as_str().unwrap_or_default() {
            "content_block_start" => {
                self.blocks.resize(index + 1, Value::Null);
                self.inputs.resize(index + 1, String::new());
                self.blocks[index] = event["content_block"].clone();
            }
            "content_block_delta" => {
                let (Some(block), Some(input)) =
                    (self.blocks.get_mut(index), self.inputs.get_mut(index))
                else {
                    return Err(failed("stream out of order"));
                };
                let delta = &event["delta"];
                let piece = |field: &str| delta[field].as_str().unwrap_or_default();
                let append = |block: &mut Value, field: &str| {
                    let so_far = block[field].as_str().unwrap_or_default().to_string();
                    block[field] = Value::String(so_far + piece(field));
                };
                match delta["type"].as_str().unwrap_or_default() {
                    "text_delta" => {
                        append(block, "text");
                        on_text(piece("text"));
                    }
                    "thinking_delta" => append(block, "thinking"),
                    "signature_delta" => block["signature"] = delta["signature"].clone(),
                    "input_json_delta" => input.push_str(piece("partial_json")),
                    _ => {}
                }
            }
            "content_block_stop" => {
                if let (Some(block), Some(input)) =
                    (self.blocks.get_mut(index), self.inputs.get(index))
                    && block["type"] == "tool_use"
                    && !input.is_empty()
                {
                    block["input"] = serde_json::from_str(input)
                        .map_err(|e| failed(format!("unreadable tool call ({e})")))?;
                }
            }
            "message_delta" => {
                if let Some(reason) = event["delta"]["stop_reason"].as_str() {
                    self.stop_reason = Some(reason.to_string());
                }
            }
            "error" => {
                return Err(failed(
                    event["error"]["message"].as_str().unwrap_or("stream error"),
                ));
            }
            _ => {}
        }
        Ok(())
    }

    fn finish(self) -> AppResult<Turn> {
        match self.stop_reason.as_deref() {
            None => return Err(failed("the answer stopped before it was complete")),
            Some("refusal") => return Err(failed("the model declined to answer this")),
            Some("max_tokens") => return Err(failed("the answer was cut off at its length limit")),
            Some(_) => {}
        }
        let calls = self
            .blocks
            .iter()
            .filter(|b| b["type"] == "tool_use")
            .map(|b| ToolCall {
                id: b["id"].as_str().unwrap_or_default().to_string(),
                name: b["name"].as_str().unwrap_or_default().to_string(),
                input: b["input"].clone(),
            })
            .collect();
        Ok(Turn {
            calls,
            raw: Value::Array(self.blocks),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;
    use crate::ask::{ProviderKind, ToolResult};

    const STREAM: &str = r#"event: message_start
data: {"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","content":[]}}

event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig=="}}

event: content_block_stop
data: {"type":"content_block_stop","index":0}

event: ping
data: {"type":"ping"}

event: content_block_start
data: {"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Looking "}}

event: content_block_delta
data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"it up."}}

event: content_block_stop
data: {"type":"content_block_stop","index":1}

event: content_block_start
data: {"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_1","name":"search_schema","input":{}}}

event: content_block_delta
data: {"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"text\": \"us"}}

event: content_block_delta
data: {"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"ers\"}"}}

event: content_block_stop
data: {"type":"content_block_stop","index":2}

event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":20}}

event: message_stop
data: {"type":"message_stop"}

"#;

    /// A one-request HTTP server on this machine: answers with `status` and `body`, returns what
    /// it was sent. No request in these tests leaves the machine.
    async fn serve(status: &str, body: &str) -> (String, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let response = format!(
            "HTTP/1.1 {status}\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = socket.read(&mut chunk).await.unwrap();
                request.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&request);
                let Some(head) = text.find("\r\n\r\n") else {
                    continue;
                };
                let length: usize = text[..head]
                    .lines()
                    .find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("content-length:")?
                            .trim()
                            .parse()
                            .ok()
                    })
                    .unwrap_or(0);
                if request.len() >= head + 4 + length {
                    break;
                }
            }
            // Written in two pieces, split mid-line: events do not arrive aligned to reads.
            let (a, b) = response.as_bytes().split_at(response.len() / 2);
            socket.write_all(a).await.unwrap();
            socket.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            socket.write_all(b).await.unwrap();
            String::from_utf8(request).unwrap()
        });
        (endpoint, handle)
    }

    fn provider(endpoint: String) -> Anthropic {
        let settings = ProviderSettings {
            provider: ProviderKind::Anthropic,
            model: "claude-test".into(),
            endpoint: Some(endpoint),
        };
        Anthropic::new(&settings, "sk-test-key").unwrap()
    }

    #[tokio::test]
    async fn a_streamed_turn_gives_text_tool_calls_and_the_blocks_unchanged() {
        let (endpoint, server) = serve("200 OK", STREAM).await;
        let text = Mutex::new(String::new());
        let history = [
            Message::User("how many users?".into()),
            Message::Assistant(json!([{"type": "thinking", "thinking": "", "signature": "old"}])),
            Message::ToolResults(vec![ToolResult {
                id: "toolu_0".into(),
                content: "nope".into(),
                is_error: true,
            }]),
        ];
        let tools = super::super::tool_specs(crate::domain::AiAccess::Schema);
        let turn = provider(endpoint)
            .turn("be brief", &history, &tools, &|t| {
                text.lock().unwrap().push_str(t)
            })
            .await
            .unwrap();
        assert_eq!(*text.lock().unwrap(), "Looking it up.");
        assert_eq!(
            turn.calls,
            [ToolCall {
                id: "toolu_1".into(),
                name: "search_schema".into(),
                input: json!({"text": "users"}),
            }]
        );
        // The empty thinking block and its signature go back as they came.
        assert_eq!(
            turn.raw[0],
            json!({"type": "thinking", "thinking": "", "signature": "sig=="})
        );
        assert_eq!(turn.raw[1]["text"], "Looking it up.");

        let request = server.await.unwrap();
        let (head, body) = request.split_once("\r\n\r\n").unwrap();
        let head = head.to_lowercase();
        assert!(head.starts_with("post /v1/messages "), "{head}");
        assert!(head.contains("x-api-key: sk-test-key"));
        assert!(head.contains("anthropic-version: 2026-10-21"));
        let body: Value = serde_json::from_str(body).unwrap();
        assert_eq!(body["model"], "claude-test");
        assert_eq!(body["stream"], true);
        assert_eq!(body["system"], "be brief");
        assert_eq!(body["tools"].as_array().unwrap().len(), 2);
        assert_eq!(
            body["messages"][0],
            json!({"role": "user", "content": "how many users?"})
        );
        assert_eq!(body["messages"][1]["content"][0]["signature"], "old");
        assert_eq!(
            body["messages"][2]["content"][0],
            json!({"type": "tool_result", "tool_use_id": "toolu_0", "content": "nope", "is_error": true})
        );
        assert!(
            !body.to_string().contains("sk-test-key"),
            "the key is a header only"
        );
    }

    #[tokio::test]
    async fn an_api_error_is_reported_without_the_key() {
        let (endpoint, _server) = serve(
            "401 Unauthorized",
            r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#,
        )
        .await;
        let err = provider(endpoint)
            .turn("s", &[Message::User("q".into())], &[], &|_| {})
            .await
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("401") && err.contains("invalid x-api-key"),
            "{err}"
        );
        assert!(!err.contains("sk-test-key"), "{err}");
    }

    #[test]
    fn a_stream_that_errors_stops_early_or_is_refused_is_an_error() {
        let ev = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        let mut reader = Reader::default();
        assert!(
            reader
                .event(
                    &ev(r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#),
                    &|_| {}
                )
                .unwrap_err()
                .to_string()
                .contains("Overloaded")
        );
        assert!(
            Reader::default().finish().is_err(),
            "no stop reason: the stream broke"
        );
        for reason in ["refusal", "max_tokens"] {
            let mut reader = Reader::default();
            reader
                .event(
                    &ev(&format!(
                        r#"{{"type":"message_delta","delta":{{"stop_reason":"{reason}"}}}}"#
                    )),
                    &|_| {},
                )
                .unwrap();
            assert!(reader.finish().is_err(), "{reason}");
        }
    }
}
