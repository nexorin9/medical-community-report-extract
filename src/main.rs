//! 医共体报送报表抽取汇总 —— 命令行入口。
//!
//! 一条命令把一批成员单位报送 PDF 变成能交的《医共体运营数据汇总表》，
//! 每个数字都带着取自哪个文件第几页的锚点。

use std::process::ExitCode;

use clap::Parser;
use medcom_report::cli;

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();

    cli::run(cli::Cli::parse())
}
