//! 任务 20 —— OpenAI-compatible 网关实现（源证据：README「凭据一律只从环境变量读，不硬编码、
//! 不进仓库、不落日志；调用元数据留痕但不落业务原文」；
//! 定性：这是唯一的出网出口，超时/鉴权/限流/校验失败都要显式映射，不允许 panic）。
//!
//! 单测只覆盖纯函数（请求体构造、端点拼接、环境变量必填校验）；真实 HTTP 不进单测。

use std::env;
use std::time::Duration;

use reqwest::blocking::Client;
use serde_json::{json, Value};

use crate::gateway::retry::{backoff_ms, should_retry, GatewayError, RetryPolicy};
use crate::gateway::schema::{validate_response, MergeRequest, MergeResponse};
use crate::gateway::ModelGateway;

/// 服务地址环境变量。
pub const ENV_BASE_URL: &str = "OPENAI_BASE_URL";
/// 密钥环境变量。
pub const ENV_API_KEY: &str = "OPENAI_API_KEY";
/// 模型名环境变量。
pub const ENV_MODEL: &str = "OPENAI_MODEL";
/// 超时（秒）环境变量。
pub const ENV_TIMEOUT: &str = "OPENAI_TIMEOUT_SECS";

/// 系统提示：把候选限定在请求给出的目录内，并要求固定 verdict 枚举。
const SYSTEM_PROMPT: &str = "你是指标表头归并助手。只允许从用户给出的 catalog_candidates 中选择 metric_id，不得新造指标。只输出 JSON 对象，不要 Markdown 和解释文字。格式：{\"candidates\":[{\"metric_id\":\"...\",\"confidence\":0.0,\"reason\":\"...\",\"evidence_spans\":[\"...\"]}],\"verdict\":\"match|ambiguous|no_match\"}。verdict 必须是这三个枚举之一；无合适候选时 candidates 为空且 verdict=no_match；两个候选同样合理时 verdict=ambiguous。";

/// OpenAI-compatible（或自建兼容网关）的阻塞式实现。
#[derive(Debug, Clone)]
pub struct OpenAiGateway {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub retry: RetryPolicy,
}

impl OpenAiGateway {
    /// 从环境变量构造；四个变量全部必填，缺失时报 `Config` 并点名变量。
    pub fn from_env() -> Result<Self, GatewayError> {
        let base_url = required_env(ENV_BASE_URL)?;
        let api_key = required_env(ENV_API_KEY)?;
        let model = required_env(ENV_MODEL)?;
        let timeout_raw = required_env(ENV_TIMEOUT)?;
        let timeout_secs = timeout_raw.parse::<u64>().map_err(|_| {
            GatewayError::Config(format!(
                "环境变量 {ENV_TIMEOUT} 必须是正整数秒，当前值：{timeout_raw}"
            ))
        })?;
        if timeout_secs == 0 {
            return Err(GatewayError::Config(format!(
                "环境变量 {ENV_TIMEOUT} 必须大于 0"
            )));
        }
        Ok(Self {
            base_url,
            api_key,
            model,
            retry: RetryPolicy {
                connect_timeout_secs: timeout_secs.min(5),
                read_timeout_secs: timeout_secs,
                ..RetryPolicy::default()
            },
        })
    }

    /// 构造 chat/completions 请求体（纯函数，便于单测）。
    ///
    /// `model` 字段留空占位，真实调用前由 [`ModelGateway::merge`] 写入本实例的模型名。
    pub fn build_request_body(req: &MergeRequest) -> Value {
        let payload = serde_json::to_string(req).unwrap_or_default();
        json!({
            "model": "",
            "messages": [
                {"role": "system", "content": SYSTEM_PROMPT},
                {"role": "user", "content": format!("请按系统提示输出严格 JSON。请求：\n{payload}")}
            ],
            "response_format": {"type": "json_object"},
            "temperature": 0
        })
    }

    /// 拼接 chat/completions 端点，兼容 base 结尾带 `/` 的写法。
    pub fn endpoint(base: &str) -> String {
        format!("{}/chat/completions", base.trim_end_matches('/'))
    }
}

/// 读取必填环境变量；缺失或空串都点名变量。
fn required_env(name: &str) -> Result<String, GatewayError> {
    match env::var(name) {
        Ok(value) if !value.trim().is_empty() => Ok(value),
        _ => Err(GatewayError::Config(format!("缺少环境变量 {name}"))),
    }
}

/// 请求体构造的自由函数入口（与关联函数等价，便于按模块路径调用）。
pub fn build_request_body(req: &MergeRequest) -> Value {
    OpenAiGateway::build_request_body(req)
}

/// 端点拼接的自由函数入口（与关联函数等价，便于按模块路径调用）。
pub fn endpoint(base: &str) -> String {
    OpenAiGateway::endpoint(base)
}

/// 从 chat/completions 响应中取 `choices[0].message.content` 并做结构化校验。
fn parse_chat_content(raw: &str) -> Result<MergeResponse, GatewayError> {
    let envelope: Value = serde_json::from_str(raw)
        .map_err(|err| GatewayError::Schema(format!("网关响应不是 JSON：{err}")))?;
    let content = envelope
        .get("choices")
        .and_then(|v| v.get(0))
        .and_then(|v| v.get("message"))
        .and_then(|v| v.get("content"));
    let text = match content {
        Some(Value::String(s)) => s.clone(),
        Some(value @ Value::Object(_)) | Some(value @ Value::Array(_)) => {
            serde_json::to_string(value)
                .map_err(|err| GatewayError::Schema(format!("无法序列化模型内容：{err}")))?
        }
        _ => {
            return Err(GatewayError::Schema(
                "网关响应缺少 choices[0].message.content".to_string(),
            ))
        }
    };
    validate_response(&text)
}

impl ModelGateway for OpenAiGateway {
    fn merge(&self, req: &MergeRequest) -> Result<MergeResponse, GatewayError> {
        let mut body = Self::build_request_body(req);
        body["model"] = json!(self.model);

        let client = Client::builder()
            .connect_timeout(Duration::from_secs(self.retry.connect_timeout_secs))
            .timeout(Duration::from_secs(self.retry.read_timeout_secs))
            .build()
            .map_err(|err| GatewayError::Config(format!("构造 HTTP 客户端失败：{err}")))?;
        let url = Self::endpoint(&self.base_url);

        // attempt=0 是首次请求；max_retries 额外重试这么多次。
        for attempt in 0..=self.retry.max_retries {
            let sent = client
                .post(&url)
                .bearer_auth(&self.api_key)
                .json(&body)
                .send();

            match sent {
                Ok(response) => {
                    let status = response.status();
                    if status.is_success() {
                        let raw = response.text().map_err(|err| {
                            GatewayError::Unreachable(format!("读不到响应正文：{err}"))
                        })?;
                        return parse_chat_content(&raw);
                    }
                    let code = status.as_u16();
                    // 401/403 是凭据问题，立即失败；其余按 should_retry 判定。
                    let error = if code == 401 || code == 403 {
                        GatewayError::Auth(format!("HTTP {code}：鉴权失败"))
                    } else {
                        GatewayError::HttpStatus(code)
                    };
                    let terminal = matches!(error, GatewayError::Auth(_))
                        || !should_retry(code)
                        || attempt == self.retry.max_retries;
                    if terminal {
                        return Err(error);
                    }
                }
                Err(err) => {
                    let error = if err.is_timeout() {
                        GatewayError::Timeout(format!("请求超时：{err}"))
                    } else {
                        GatewayError::Unreachable(format!("连接模型服务失败：{err}"))
                    };
                    if attempt == self.retry.max_retries {
                        return Err(error);
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(backoff_ms(attempt)));
        }
        Err(GatewayError::Unreachable(
            "重试次数已耗尽，仍未得到可用响应".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_request() -> MergeRequest {
        MergeRequest {
            header_text: "门诊人次（人次）".to_string(),
            unit: "人次".to_string(),
            sibling_headers: vec!["住院人次".to_string()],
            template_version: "v1".to_string(),
            catalog_candidates: vec![crate::gateway::schema::Candidate {
                metric_id: "M001".to_string(),
                name: "门诊诊疗人次".to_string(),
                unit: "人次".to_string(),
                caliber: "统计期内门诊接诊人次".to_string(),
            }],
        }
    }

    #[test]
    fn 请求体带结构化约束与目录候选() {
        let body = OpenAiGateway::build_request_body(&sample_request());
        assert_eq!(body["response_format"]["type"], "json_object");
        let messages = body["messages"].as_array().expect("messages 是数组");
        assert_eq!(messages.len(), 2);
        let user = messages[1]["content"].as_str().expect("user content 是字符串");
        assert!(user.contains("门诊人次"));
        assert!(user.contains("M001"));
        assert!(body["model"].is_string());
    }

    #[test]
    fn 端点拼接去掉结尾斜杠() {
        assert_eq!(
            OpenAiGateway::endpoint("http://127.0.0.1:1234/v1/"),
            "http://127.0.0.1:1234/v1/chat/completions"
        );
    }

    #[test]
    fn 缺失环境变量报配置错误并点名变量() {
        let err = required_env("__MEDCOM_GATEWAY_ABSENT_VAR__").expect_err("必须报错");
        match err {
            GatewayError::Config(msg) => {
                assert!(msg.contains("__MEDCOM_GATEWAY_ABSENT_VAR__"));
            }
            other => panic!("错误类型不对：{other:?}"),
        }
    }

    #[test]
    fn 网关响应缺内容时结构化校验失败() {
        let raw = r#"{"choices":[{"message":{}}]}"#;
        assert!(matches!(
            parse_chat_content(raw),
            Err(GatewayError::Schema(_))
        ));
    }
}
