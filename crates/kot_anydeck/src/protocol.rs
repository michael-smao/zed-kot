//! Protocol v1 wire types and action parsing compatible with the Anydeck
//! Python extension (`bridge.py` / `vskot_actions.py`).

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, Deserialize)]
pub struct BridgeRequest {
    pub id: Value,
    pub method: String,
    #[serde(default)]
    pub params: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeErrorPayload {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeResponse {
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<BridgeErrorPayload>,
}

impl BridgeResponse {
    pub fn ok(id: Value, result: Value) -> Self {
        Self {
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: Value, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            id,
            result: None,
            error: Some(BridgeErrorPayload {
                code: code.into(),
                message: message.into(),
            }),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewStatePayload {
    pub enabled: bool,
    pub files: usize,
    pub pending: usize,
    pub claude: usize,
    pub requests: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaudeStatePayload {
    pub connected: bool,
    #[serde(rename = "lastHeard", skip_serializing_if = "Option::is_none")]
    pub last_heard: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompletionTodayPayload {
    pub accepted: u64,
    pub lines: u64,
    pub shown: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompletionStatePayload {
    pub enabled: bool,
    pub healthy: bool,
    pub state: String,
    pub model: String,
    pub today: CompletionTodayPayload,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormattingStatePayload {
    pub running: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowStatePayload {
    pub protocol: u32,
    pub folders: Vec<String>,
    pub name: String,
    pub focused: bool,
    #[serde(rename = "lastFocused")]
    pub last_focused: u64,
    pub review: ReviewStatePayload,
    pub claude: ClaudeStatePayload,
    #[serde(rename = "tabCompletion")]
    pub tab_completion: CompletionStatePayload,
    pub formatting: FormattingStatePayload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeAction {
    ApproveChange,
    ApproveFile,
    RequestChange,
    NextChange,
    PreviousChange,
    NextFile,
    PreviousFile,
    UndoRequest,
    CopyRequests,
    ToggleReview,
    AcceptSuggestion,
    AcceptWord,
    AcceptLine,
    DismissSuggestion,
    Suggest,
    ToggleTabCompletion,
    FormatProject,
    Focus,
}

impl BridgeAction {
    pub fn from_wire_name(name: &str) -> Option<Self> {
        Some(match name {
            "approve-change" => Self::ApproveChange,
            "approve-file" => Self::ApproveFile,
            "request-change" => Self::RequestChange,
            "next-change" => Self::NextChange,
            "previous-change" => Self::PreviousChange,
            "next-file" => Self::NextFile,
            "previous-file" => Self::PreviousFile,
            "undo-request" => Self::UndoRequest,
            "copy-requests" => Self::CopyRequests,
            "toggle-review" => Self::ToggleReview,
            "accept-suggestion" => Self::AcceptSuggestion,
            "accept-word" => Self::AcceptWord,
            "accept-line" => Self::AcceptLine,
            "dismiss-suggestion" => Self::DismissSuggestion,
            "suggest" => Self::Suggest,
            "toggle-tab-completion" => Self::ToggleTabCompletion,
            "format-project" => Self::FormatProject,
            "focus" => Self::Focus,
            _ => return None,
        })
    }
}

pub fn parse_request_line(line: &str) -> Result<BridgeRequest> {
    Ok(serde_json::from_str(line.trim())?)
}

pub fn serialize_response_line(resp: &BridgeResponse) -> String {
    let mut s = serde_json::to_string(resp).unwrap_or_else(|_| {
        r#"{"id":null,"error":{"code":"internal","message":"serialization failed"}}"#.to_string()
    });
    s.push('\n');
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_protocol_v1_requests_and_all_wire_actions() {
        let req = parse_request_line(r#"{"id": 7, "method": "run", "params": {"action": "approve-change"}}"#).unwrap();
        assert_eq!(req.id, json!(7));
        assert_eq!(req.method, "run");
        assert_eq!(
            BridgeAction::from_wire_name("approve-change"),
            Some(BridgeAction::ApproveChange)
        );

        for name in [
            "approve-change",
            "approve-file",
            "request-change",
            "next-change",
            "previous-change",
            "next-file",
            "previous-file",
            "undo-request",
            "copy-requests",
            "toggle-review",
            "accept-suggestion",
            "accept-word",
            "accept-line",
            "dismiss-suggestion",
            "suggest",
            "toggle-tab-completion",
            "format-project",
            "focus",
        ] {
            assert!(
                BridgeAction::from_wire_name(name).is_some(),
                "missing wire action: {name}"
            );
        }
        assert_eq!(BridgeAction::from_wire_name("unknown-op"), None);
    }

    #[test]
    fn serializes_ok_and_error_responses_as_single_json_lines() {
        let ok = serialize_response_line(&BridgeResponse::ok(json!(1), json!({"protocol": 1})));
        assert!(ok.ends_with('\n'));
        assert_eq!(ok.matches('\n').count(), 1);

        let err = serialize_response_line(&BridgeResponse::err(json!(2), "unknown", "no such action"));
        assert!(err.contains(r#""code":"unknown""#));
    }

    #[test]
    fn window_state_payload_matches_anydeck_values_schema() {
        let state = WindowStatePayload {
            protocol: PROTOCOL_VERSION,
            folders: vec!["/tmp/repo".into()],
            name: "repo".into(),
            focused: true,
            last_focused: 123456,
            review: ReviewStatePayload {
                enabled: true,
                files: 2,
                pending: 3,
                claude: 1,
                requests: 1,
                file: Some("src/main.rs".into()),
            },
            claude: ClaudeStatePayload {
                connected: true,
                last_heard: Some(123450),
            },
            tab_completion: CompletionStatePayload {
                enabled: true,
                healthy: true,
                state: "ready".into(),
                model: "qwen2.5-coder:1.5b-base".into(),
                today: CompletionTodayPayload {
                    accepted: 10,
                    lines: 24,
                    shown: 30,
                },
            },
            formatting: FormattingStatePayload { running: false },
        };
        let v = serde_json::to_value(state).unwrap();
        assert_eq!(v["focused"], json!(true));
        assert_eq!(v["lastFocused"], json!(123456));
        assert_eq!(v["review"]["pending"], json!(3));
        assert_eq!(v["review"]["claude"], json!(1));
        assert_eq!(v["review"]["requests"], json!(1));
        assert_eq!(v["review"]["file"], json!("src/main.rs"));
        assert_eq!(v["claude"]["connected"], json!(true));
        assert_eq!(v["claude"]["lastHeard"], json!(123450));
        assert_eq!(v["tabCompletion"]["enabled"], json!(true));
        assert_eq!(v["tabCompletion"]["healthy"], json!(true));
        assert_eq!(v["tabCompletion"]["today"]["accepted"], json!(10));
        assert_eq!(v["tabCompletion"]["today"]["lines"], json!(24));
        assert_eq!(v["formatting"]["running"], json!(false));
    }
}
