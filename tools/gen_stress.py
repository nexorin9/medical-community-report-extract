#!/usr/bin/env python3
"""生成压力集（开发期工具，不参与运行期链路）。

压力集只测鲁棒性与规模，**不参与通过判定**，也不进 tests/gold/。
生成两类脏数据：
1. 脏指标目录：GBK 文件名字段、生僻字、超长字段、缺列、全角数字、千分位；
2. 大量报送件：把现有脱敏样例件按 member_code 复制成 N 份（10–30 份），
   形成 ≥300 条指标记录的规模压测输入。

用法：
    python3 tools/gen_stress.py --out tests/stress --copies 12
"""

from __future__ import annotations

import argparse
import csv
import shutil
from pathlib import Path

SAMPLE = Path("tests/samples/2026-01/MEMBER_A/member_unit_a_2026_01.pdf")
PERIOD = "2026-01"


def gen_dirty_catalog(out: Path) -> Path:
    """造一份含各种脏字段的指标目录（仅供鲁棒性测试，不进运行期）。"""
    path = out / "catalog_dirty.csv"
    rows = [
        ["metric_id", "name", "aliases", "unit", "caliber", "template_version"],
        ["M001", "门诊诊疗人次", "门急诊诊疗人次｜门诊人次", "人次", "统计口径", "v1"],  # 全角竖线
        ["M002", "床位使用率", "床位占用率", "%", "实际占用床日÷可开放床日", "v1"],
        ["M003", "远程会诊例次", "远程会诊", "例次", "", "v1"],  # 口径缺失
        ["M004", "超长指标名称" + "X" * 300, "", "人次", "口径", "v1"],  # 超长字段
        ["M005", "生僻字指标𠮷龘㵘", "", "人次", "口径", "v1"],  # 四字节生僻字
        ["M006", "缺列指标", "", "", "口径"],  # 缺 template_version 列
    ]
    with path.open("w", encoding="utf-8-sig", newline="") as f:
        csv.writer(f).writerows(rows)
    return path


def gen_bulk_copies(out: Path, copies: int) -> int:
    """把样例件复制到 inbox/<period>/<member_code>/ 下，造规模压测输入。"""
    inbox = out / "inbox" / PERIOD
    if not SAMPLE.exists():
        raise SystemExit(f"缺样例件：{SAMPLE}，先运行 tools/make_sample_pdf.py")
    made = 0
    for i in range(1, copies + 1):
        member = f"STRESS_{i:03d}"
        dest_dir = inbox / member
        dest_dir.mkdir(parents=True, exist_ok=True)
        dest = dest_dir / f"{member}_{PERIOD.replace('-', '_')}.pdf"
        shutil.copyfile(SAMPLE, dest)
        made += 1
    return made


def gen_gbk_note(out: Path) -> Path:
    """造一个 GBK 编码的文件名说明清单（文件名只作线索，权威源是报送清单）。"""
    path = out / "报送清单_GBK.txt"
    content = "成员单位\t编码\t期间\n示例医院\tMEMBER_A\t2026-01\n"
    path.write_bytes(content.encode("gbk"))
    return path


def main() -> None:
    parser = argparse.ArgumentParser(description="生成规模与脏数据压力集")
    parser.add_argument("--out", default="tests/stress")
    parser.add_argument("--copies", type=int, default=12)
    args = parser.parse_args()
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)

    cat = gen_dirty_catalog(out)
    made = gen_bulk_copies(out, args.copies)
    gbk = gen_gbk_note(out)

    # 每份样例件竖切约出 3 行指标，copies 份的规模
    est_records = made * 3
    print(f"压力集已生成：{out}")
    print(f"  报送件        = {made} 份（inbox/{PERIOD}/STRESS_*）")
    print(f"  估算指标记录  = {est_records} 条（门槛 ≥300）")
    print(f"  脏目录        = {cat}")
    print(f"  GBK 清单      = {gbk}")
    if est_records < 300:
        print(f"  WARN 记录数不足 300，建议 --copies ≥ 100")


if __name__ == "__main__":
    main()
