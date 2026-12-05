#!/usr/bin/env python3
"""金标准体检脚本（开发期工具，**不参与运行期链路**）。

对 `tests/gold/` 下各层的标注做规模与构成统计，输出**可复核的数字**；
任一层不达门槛即退出码非 0。

用法（项目根目录）：
    python3 tests/gold/check_gold.py            # 全部层
    python3 tests/gold/check_gold.py --layer l1 # 只查某层

当前层：
    l1  页路由层  `(file, page) -> 期望路由{直接抽 | 需重处理 | 坏编码}`
                 门槛：样本数 ≥ 50、负样本占比 ≥ 0.50
    l2  行列绑定层（任务 4 建）门槛：样本数 ≥ 50、负样本占比 ≥ 0.50
    l3  指标归并层（任务 14 建）门槛：样本数 ≥ 50、负样本占比 ≥ 0.50

口径说明：
    * 负样本 = 期望路由**不是**「直接抽」的样例（含「需重处理」与「坏编码」）；
    * 「坏编码」是负样本里的独立一类（该页读不出，值留空、不填 0）。
"""

from __future__ import annotations

import json
import sys
from collections import Counter
from pathlib import Path

GOLD_DIR = Path(__file__).resolve().parent
PROJECT_ROOT = GOLD_DIR.parent.parent

POSITIVE_VERDICT = "直接抽"

LAYERS = {
    "l1": {
        "dir": "l1_route",
        "cases": "cases.jsonl",
        "min_cases": 50,
        "min_negative_ratio": 0.50,
        "verdict_field": "expected_verdict",
    },
    "l2": {
        "dir": "l2_cells",
        "cases": "cases.jsonl",
        "min_cases": 50,
        "min_negative_ratio": 0.50,
        "verdict_field": "expected_cells",
    },
    "l3": {
        "dir": "l3_merge",
        "cases": "cases.jsonl",
        "min_cases": 50,
        "min_negative_ratio": 0.50,
        "verdict_field": "expected_metric_id",
    },
}


def load_cases(layer: dict) -> list[dict]:
    path = GOLD_DIR / layer["dir"] / layer["cases"]
    if not path.exists():
        return []
    cases = []
    for lineno, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = line.strip()
        if not line:
            continue
        try:
            cases.append(json.loads(line))
        except json.JSONDecodeError as exc:
            sys.exit(f"{path}:{lineno} JSON 解析失败：{exc}")
    return cases


def check_layer(name: str, layer: dict) -> bool:
    cases = load_cases(layer)
    print(f"=== {name.upper()} · {layer['dir']} ===")
    if not cases:
        print(f"  样本数 = 0（本层尚未建立标注）")
        return False

    # 必填字段
    required = {"case_id", "input", "expected_basis", "is_negative"}
    missing = []
    for case in cases:
        absent = required - set(case)
        if absent:
            missing.append((case.get("case_id", "?"), sorted(absent)))
    if missing:
        print(f"  缺字段的样例 {len(missing)} 条：{missing[:3]}")

    # case_id 唯一
    ids = Counter(c["case_id"] for c in cases)
    dup = [k for k, v in ids.items() if v > 1]

    # 文件存在性 + 页码范围
    bad_refs = []
    for case in cases:
        rel = case["input"]["file"]
        page = int(case["input"]["page"])
        f = PROJECT_ROOT / rel
        if not f.exists():
            bad_refs.append((case["case_id"], f"文件不存在：{rel}"))
            continue
        if not rel.lower().endswith(".pdf"):
            bad_refs.append((case["case_id"], f"非 PDF：{rel}"))
            continue
        try:
            import fitz  # PyMuPDF

            doc = fitz.open(str(f))
            n = doc.page_count
            doc.close()
        except Exception as exc:  # noqa: BLE001
            bad_refs.append((case["case_id"], f"打不开：{rel}（{exc}）"))
            continue
        if not 1 <= page <= n:
            bad_refs.append((case["case_id"], f"页码越界：{rel} 第 {page} 页（共 {n} 页）"))

    negatives = [c for c in cases if c.get("is_negative") is True]
    ratio = len(negatives) / len(cases)

    verdict_field = layer["verdict_field"]
    verdicts = Counter(str(c.get(verdict_field, "<缺>")) for c in cases)
    archetypes = Counter(str(c.get("archetype", "<无>")) for c in cases)

    print(f"  样本数 = {len(cases)}（门槛 ≥ {layer['min_cases']}）")
    print(f"  负样本数 = {len(negatives)}，负样本占比 = {ratio:.4f}（门槛 ≥ {layer['min_negative_ratio']:.2f}）")
    print(f"  判定分布 = {dict(verdicts)}")
    print(f"  形态分布 = {dict(sorted(archetypes.items()))}")
    print(f"  引用文件数 = {len({c['input']['file'] for c in cases})}")
    print(f"  case_id 唯一 = {'是' if not dup else f'否（重复 {dup[:3]}）'}")
    print(f"  引用全部可解析 = {'是' if not bad_refs else f'否（{bad_refs[:3]}）'}")

    ok = True
    if len(cases) < layer["min_cases"]:
        print(f"  [FAIL] 样本数不足")
        ok = False
    if ratio < layer["min_negative_ratio"]:
        print(f"  [FAIL] 负样本占比不足")
        ok = False
    if dup:
        print(f"  [FAIL] case_id 重复")
        ok = False
    if bad_refs:
        print(f"  [FAIL] 存在打不开或越界的引用")
        ok = False
    if missing:
        print(f"  [FAIL] 存在缺字段样例")
        ok = False
    print(f"  结论 = {'PASS' if ok else 'FAIL'}")
    print()
    return ok


def main() -> None:
    args = sys.argv[1:]
    layers = ["l1", "l2", "l3"]
    if "--layer" in args:
        layers = [args[args.index("--layer") + 1]]
    results = [check_layer(name, LAYERS[name]) for name in layers]
    if all(results):
        print("全部已建立层通过")
        return
    print("存在未达标层")
    sys.exit(1)


if __name__ == "__main__":
    main()
