//! 汇总层：把一堆指标行变成一个能交的导出包。
//!
//! - `engine`：成员 × 指标矩阵，同成员多版本取最新；
//! - `provenance`：溯源完整率 100%（规则 R1/R2）；
//! - `merges`：人工确认表，decision 是唯一确认点；
//! - `export`：固定列序 CSV 写出；
//! - `manifest`：运行清单与幂等键。

pub mod engine;
pub mod export;
pub mod manifest;
pub mod merges;
pub mod provenance;
