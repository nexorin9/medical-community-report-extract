//! 任务 20 —— 模型网关：错误分类、超时重试与指数退避（源证据：README「凭据只从环境变量读、
//! 模型只做语义提议不推进业务状态」；定性：失败必须显式分类，绝不静默吞掉或 panic）。
//!
//! 401/403 是凭据问题，重试无意义且可能放大风险；429/5xx 才是可恢复的瞬时故障。

use thiserror::Error;

/// 网关错误：每一类都能被上层翻译成明确的降级动作。
#[derive(Debug, Error)]
pub enum GatewayError {
    #[error("配置错误：{0}")]
    Config(String),
    #[error("请求超时：{0}")]
    Timeout(String),
    #[error("HTTP 状态异常：{0}")]
    HttpStatus(u16),
    #[error("结构化校验失败：{0}")]
    Schema(String),
    #[error("服务不可达：{0}")]
    Unreachable(String),
    #[error("鉴权失败：{0}")]
    Auth(String),
}

/// 重连/超时与重试次数策略。
#[derive(Debug, Clone)]
pub struct RetryPolicy {
    /// 建连超时（秒）。
    pub connect_timeout_secs: u64,
    /// 读取响应超时（秒）。
    pub read_timeout_secs: u64,
    /// 最大重试次数（不含首次请求）。
    pub max_retries: u32,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            connect_timeout_secs: 5,
            read_timeout_secs: 30,
            max_retries: DEFAULT_MAX_RETRIES,
        }
    }
}

/// 默认最多重试 2 次。
pub const DEFAULT_MAX_RETRIES: u32 = 2;
/// 退避基数（毫秒）。
const BASE_BACKOFF_MS: u64 = 200;
/// 移位上限，防止 attempt 过大导致溢出。
const MAX_BACKOFF_SHIFT: u32 = 10;

/// 哪些 HTTP 状态值得重试：429 与 5xx；401/403 一律立即失败。
pub fn should_retry(status: u16) -> bool {
    status == 429 || (500..=599).contains(&status)
}

/// 指数退避：第 0 次重试等 200ms，之后逐次翻倍。
pub fn backoff_ms(attempt: u32) -> u64 {
    BASE_BACKOFF_MS.saturating_mul(1u64 << attempt.min(MAX_BACKOFF_SHIFT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 限流与服务端错误重试() {
        assert!(should_retry(429));
        assert!(should_retry(500));
        assert!(should_retry(503));
        assert!(should_retry(599));
    }

    #[test]
    fn 鉴权与其他状态不重试() {
        assert!(!should_retry(401));
        assert!(!should_retry(403));
        assert!(!should_retry(200));
        assert!(!should_retry(404));
    }

    #[test]
    fn 退避逐次递增且默认重试两次() {
        assert!(backoff_ms(1) > backoff_ms(0));
        assert!(backoff_ms(2) > backoff_ms(1));
        assert_eq!(RetryPolicy::default().max_retries, DEFAULT_MAX_RETRIES);
    }
}
