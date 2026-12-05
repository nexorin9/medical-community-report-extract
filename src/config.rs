//! 配置面（任务 41）——凭据只从环境变量读，按通道校验，不硬编码默认值。
//!
//! 证据：README「凭据类配置……一律只从环境变量读，缺哪个就点名报错，不静默用空值继续跑」
//! 与「安全与合规边界」。定性：配置是运行的前置闸门，不是容错点；
//! 三路取数 + 模型网关各用各的变量，只在实际启用该通道时才要求其变量齐备，
//! 避免只跑文件投递的用户被无关的模型密钥卡住。凭据绝不进 Debug/日志。

use anyhow::{bail, Result};

/// 区域平台通道所需变量及用途（名字 → 用途，报错时逐字点名）。
pub const PLATFORM_VARS: &[(&str, &str)] = &[
    ("REGIONAL_PLATFORM_BASE_URL", "区域平台接口地址（报送清单读取与汇总写回）"),
    ("REGIONAL_PLATFORM_TOKEN", "区域平台访问令牌（Bearer）"),
];

/// 只读库通道所需变量及用途。
pub const DB_VARS: &[(&str, &str)] = &[
    ("REGIONAL_DB_DSN", "区域报送库只读连接串"),
    ("REGIONAL_DB_USER", "区域报送库只读账号"),
    ("REGIONAL_DB_PASSWORD", "区域报送库只读口令"),
];

/// 模型网关通道所需变量及用途。
pub const OPENAI_VARS: &[(&str, &str)] = &[
    ("OPENAI_BASE_URL", "OpenAI-compatible 模型服务地址"),
    ("OPENAI_API_KEY", "模型服务密钥"),
    ("OPENAI_MODEL", "模型名"),
    ("OPENAI_TIMEOUT_SECS", "模型调用超时秒数"),
];

/// 全部环境变量名（`.env.example` 与文档对齐用）。
pub const ALL_ENV_VARS: &[&str] = &[
    "REGIONAL_PLATFORM_BASE_URL",
    "REGIONAL_PLATFORM_TOKEN",
    "REGIONAL_DB_DSN",
    "REGIONAL_DB_USER",
    "REGIONAL_DB_PASSWORD",
    "OPENAI_BASE_URL",
    "OPENAI_API_KEY",
    "OPENAI_MODEL",
    "OPENAI_TIMEOUT_SECS",
];

/// 运行配置：全部来自环境变量或命令行，不内嵌任何真实凭据。
#[derive(Clone, Default)]
pub struct Config {
    pub regional_platform_base_url: String,
    pub regional_platform_token: String,
    pub regional_db_dsn: String,
    pub regional_db_user: String,
    pub regional_db_password: String,
    pub openai_base_url: String,
    pub openai_api_key: String,
    pub openai_model: String,
    pub openai_timeout_secs: u64,
    pub catalog_path: String,
    pub out_dir: String,
    pub period: String,
}

impl std::fmt::Debug for Config {
    /// 凭据字段一律打码：防止 `tracing::debug!("{:?}", cfg)` 之类把口令写进日志。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let masked = |v: &str| {
            if v.is_empty() {
                "<未设置>".to_string()
            } else {
                format!("<已设置 {} 字符>", v.chars().count())
            }
        };
        f.debug_struct("Config")
            .field("regional_platform_base_url", &self.regional_platform_base_url)
            .field("regional_platform_token", &masked(&self.regional_platform_token))
            .field("regional_db_dsn", &masked(&self.regional_db_dsn))
            .field("regional_db_user", &self.regional_db_user)
            .field("regional_db_password", &masked(&self.regional_db_password))
            .field("openai_base_url", &self.openai_base_url)
            .field("openai_api_key", &masked(&self.openai_api_key))
            .field("openai_model", &self.openai_model)
            .field("openai_timeout_secs", &self.openai_timeout_secs)
            .field("catalog_path", &self.catalog_path)
            .field("out_dir", &self.out_dir)
            .field("period", &self.period)
            .finish()
    }
}

impl Config {
    /// 从环境变量读取配置；缺变量本身不算错（通道可能不用），
    /// 由 `require_platform` / `require_db` / `require_openai` 按实际启用的通道点名报错。
    /// 唯一的读取错误是数值型变量写了非数字——同样点名变量与用途。
    pub fn from_env() -> Result<Config> {
        let env = collect_env();
        let timeout_raw = value_of(&env, "OPENAI_TIMEOUT_SECS");
        let openai_timeout_secs = if timeout_raw.is_empty() {
            0
        } else {
            timeout_raw.parse::<u64>().map_err(|_| {
                anyhow::anyhow!(
                    "配置错误：环境变量 OPENAI_TIMEOUT_SECS（模型调用超时秒数）必须是非负整数，当前值无法解析"
                )
            })?
        };
        Ok(Config {
            regional_platform_base_url: value_of(&env, "REGIONAL_PLATFORM_BASE_URL"),
            regional_platform_token: value_of(&env, "REGIONAL_PLATFORM_TOKEN"),
            regional_db_dsn: value_of(&env, "REGIONAL_DB_DSN"),
            regional_db_user: value_of(&env, "REGIONAL_DB_USER"),
            regional_db_password: value_of(&env, "REGIONAL_DB_PASSWORD"),
            openai_base_url: value_of(&env, "OPENAI_BASE_URL"),
            openai_api_key: value_of(&env, "OPENAI_API_KEY"),
            openai_model: value_of(&env, "OPENAI_MODEL"),
            openai_timeout_secs,
            catalog_path: String::new(),
            out_dir: String::new(),
            period: String::new(),
        })
    }

    /// 校验区域平台通道：缺哪个变量就点名哪个，不静默用空值继续跑。
    pub fn require_platform(&self) -> Result<()> {
        require_group(&[
            ("REGIONAL_PLATFORM_BASE_URL", self.regional_platform_base_url.as_str()),
            ("REGIONAL_PLATFORM_TOKEN", self.regional_platform_token.as_str()),
        ], PLATFORM_VARS)
    }

    /// 校验只读库通道。
    pub fn require_db(&self) -> Result<()> {
        require_group(&[
            ("REGIONAL_DB_DSN", self.regional_db_dsn.as_str()),
            ("REGIONAL_DB_USER", self.regional_db_user.as_str()),
            ("REGIONAL_DB_PASSWORD", self.regional_db_password.as_str()),
        ], DB_VARS)
    }

    /// 校验模型网关通道。模型名与超时也是必填：没有可信默认值，
    /// 由调用方在 `.env` 中显式给出，避免悄悄换模型/换超时改变口径。
    pub fn require_openai(&self) -> Result<()> {
        require_group(&[
            ("OPENAI_BASE_URL", self.openai_base_url.as_str()),
            ("OPENAI_API_KEY", self.openai_api_key.as_str()),
            ("OPENAI_MODEL", self.openai_model.as_str()),
        ], OPENAI_VARS)?;
        if self.openai_timeout_secs == 0 {
            bail!("配置错误：缺少或无效的环境变量 OPENAI_TIMEOUT_SECS（模型调用超时秒数），请显式设置正整数");
        }
        Ok(())
    }
}

/// 收集当前进程的环境变量，供 `from_env` 使用，便于与纯函数测试共用同一套键名。
fn collect_env() -> Vec<(String, String)> {
    ALL_ENV_VARS
        .iter()
        .map(|name| {
            (
                (*name).to_string(),
                std::env::var(name).unwrap_or_default(),
            )
        })
        .collect()
}

/// 取环境变量的值；空串视为未设置。
fn value_of(env: &[(String, String)], name: &str) -> String {
    env.iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
        .unwrap_or_default()
}

/// 纯函数：在给定的环境变量集合中找缺失项（未出现或空串都算缺失）。
/// 返回变量名列表，顺序与 `required` 一致，供上层点名报错。
pub fn missing_vars(env: &[(String, String)], required: &[&str]) -> Vec<String> {
    required
        .iter()
        .filter(|name| value_of(env, name).is_empty())
        .map(|name| (*name).to_string())
        .collect()
}

/// 按「变量名 → 当前值」校验一组变量，缺失时报配置错误并同时点名用途。
fn require_group(values: &[(&str, &str)], specs: &[(&str, &str)]) -> Result<()> {
    let mut missing = Vec::new();
    for (name, value) in values {
        if value.trim().is_empty() {
            missing.push(*name);
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    let detail = missing
        .iter()
        .map(|name| {
            let purpose = specs
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, p)| *p)
                .unwrap_or("该通道必填");
            format!("{}（{}）", name, purpose)
        })
        .collect::<Vec<_>>()
        .join("、");
    bail!("配置错误：缺少环境变量 {}", detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 缺少变量时逐个点名变量名() {
        let env = vec![
            ("REGIONAL_PLATFORM_BASE_URL".to_string(), "https://example.test".to_string()),
            ("REGIONAL_PLATFORM_TOKEN".to_string(), String::new()),
        ];
        assert_eq!(
            missing_vars(&env, &["REGIONAL_PLATFORM_BASE_URL", "REGIONAL_PLATFORM_TOKEN"]),
            vec!["REGIONAL_PLATFORM_TOKEN".to_string()]
        );
        assert!(missing_vars(&env, &["REGIONAL_PLATFORM_BASE_URL"]).is_empty());
    }

    #[test]
    fn 未出现的变量也算缺失且保持给定顺序() {
        let env = vec![("OPENAI_MODEL".to_string(), "m".to_string())];
        assert_eq!(
            missing_vars(&env, &["OPENAI_API_KEY", "OPENAI_MODEL", "OPENAI_TIMEOUT_SECS"]),
            vec![
                "OPENAI_API_KEY".to_string(),
                "OPENAI_TIMEOUT_SECS".to_string()
            ]
        );
    }

    #[test]
    fn 分通道校验只要求本通道变量() {
        let cfg = Config {
            regional_platform_base_url: "https://p.example.test".to_string(),
            regional_platform_token: "t".to_string(),
            ..Config::default()
        };
        assert!(cfg.require_platform().is_ok());
        assert!(cfg.require_db().is_err()); // 没启用只读库，不该被平台通道的成功误导
        assert!(cfg.require_openai().is_err());
        let err = cfg.require_db().unwrap_err().to_string();
        assert!(err.contains("REGIONAL_DB_DSN"));
        assert!(err.contains("只读连接串"));
    }

    #[test]
    fn 调试输出不泄露凭据() {
        let cfg = Config {
            regional_platform_token: "super-secret-token".to_string(),
            regional_db_password: "super-secret-password".to_string(),
            openai_api_key: "super-secret-key".to_string(),
            ..Config::default()
        };
        let text = format!("{:?}", cfg);
        assert!(!text.contains("super-secret-token"));
        assert!(!text.contains("super-secret-password"));
        assert!(!text.contains("super-secret-key"));
        assert!(text.contains("已设置"));
    }
}
