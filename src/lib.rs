//! 医共体报送报表抽取汇总 —— 库入口。
//!
//! 分层：
//! - [`extract`]：版面分类、逐页路由、表格检出、格级绑定、行 → 指标行；
//! - [`catalog`]：区域指标目录（抽取白名单 + 归并目标集）；
//! - [`merge`]：区域口径归并（归一化 / 修饰词 / 三级判定）；
//! - [`gateway`]：模型网关（OpenAI-compatible，provider 中立）；
//! - [`ingest`]：取数适配层（投递目录 / 只读视图 / 正式接口）；
//! - [`platform`]：出站写回与回读校验；
//! - [`summarize`]：导出包三张表 + 人工确认表 + 清单；
//! - [`state`]：三层状态机与幂等；
//! - [`config`]：环境变量配置面；
//! - [`audit`]：审计留痕；
//! - [`model`]：各表的行结构与固定枚举；
//! - [`cli`]：子命令与跑批流水线。

pub mod audit;
pub mod catalog;
pub mod cli;
pub mod config;
pub mod extract;
pub mod gateway;
pub mod ingest;
pub mod merge;
pub mod model;
pub mod platform;
pub mod state;
pub mod summarize;
