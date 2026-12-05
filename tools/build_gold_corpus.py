#!/usr/bin/env python3
"""构建 L1 页路由金标准的**页面语料**（开发期工具，不参与运行期链路）。

做法：从**真实公开官方文件**（仓库 `domain/corpus/` 下的医保、卫健正式文件 PDF）
中按人工挑选的页码抽出「节选本」，落到
`tests/gold/l1_route/corpus/<name>.pdf`，并写出 `corpus/manifest.json`
记录：源文件路径、源文件 sha256、节选页 → 源页的映射、逐页文本一致性校验结果。

为什么抽节选而不是整份拷贝：
  * 节选本让金标准目录自包含（随项目发布，不依赖仓库其余目录）；
  * 每份节选本保留**原页的版面、字体、表格线与图像**，页内事实未被改动；
  * 校验脚本逐页比对节选本与源文件的抽取文本，**逐字相等**才算通过，
    杜绝「抽页时把内容改掉」。

用法（项目根目录）：
    python3 tools/build_gold_corpus.py

注：源文件在仓库 `domain/corpus/` 下（相对项目根为 `../../domain/corpus/`），
本工具**不能**在脱离该目录的环境重跑；节选本已随仓库提交，重跑非必需。
"""

from __future__ import annotations

import hashlib
import json
import sys
from pathlib import Path

try:
    import fitz  # PyMuPDF
except ImportError:  # pragma: no cover
    sys.exit("需要 PyMuPDF：python3 -m pip install pymupdf")

try:
    from pypdf import PdfReader, PdfWriter
except ImportError:  # pragma: no cover
    sys.exit("需要 pypdf：python3 -m pip install pypdf")

PROJECT_ROOT = Path(__file__).resolve().parent.parent
# 项目根 → round 目录 → projects → 仓库根（仓库根下才有 domain/）
DOMAIN_ROOT = PROJECT_ROOT.parents[2] / "domain" / "corpus"
OUT_DIR = PROJECT_ROOT / "tests" / "gold" / "l1_route" / "corpus"

# 节选计划：(节选本文件名, 源文件相对 domain/corpus 的路径, 源页码列表)
PLAN = [
    (
        "dip_spec_excerpt.pdf",
        "grouper/dip_tech_spec_10_国家医疗保障按病种分值付费DIP技术规范10版.pdf",
        [1, 2, 3, 4, 5, 6, 7, 50, 86, 88],
    ),
    (
        "settlement_spec_excerpt.pdf",
        "settlement/settlement_list_34_医疗保障基金结算清单及填写规范修订版.pdf",
        [1, 2, 3, 4, 5, 6, 7, 8, 11, 19, 37, 38, 45, 60, 80, 100, 130, 160, 200, 230],
    ),
    (
        "antibiotic_guide_excerpt.pdf",
        "prescribing/antibiotic_guide_2015_full_抗菌药物临床应用指导原则2015年版全文.pdf",
        [1, 2, 3, 4, 5, 13, 15, 17, 18, 19, 54, 55, 61, 70, 78, 83],
    ),
    (
        "social_insurance_law_excerpt.pdf",
        "regulation/social_insurance_law_中华人民共和国社会保险法2018修正.pdf",
        [1, 2, 7, 12, 18, 23, 24],
    ),
    (
        "mrq_control_excerpt.pdf",
        "records/mrq_control_2021_病案管理质量控制指标2021年版.pdf",
        [1, 3, 5, 8, 11],
    ),
]


def sha256_of(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def page_text(doc: "fitz.Document", index: int) -> str:
    return doc[index].get_text("text")


def main() -> None:
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    manifest: list[dict] = []
    total_pages = 0
    mismatches = 0

    for out_name, rel_src, src_pages in PLAN:
        src_path = DOMAIN_ROOT / rel_src
        if not src_path.exists():
            sys.exit(f"源文件缺失：{src_path}")

        reader = PdfReader(str(src_path))
        writer = PdfWriter()
        for page_no in src_pages:
            writer.add_page(reader.pages[page_no - 1])
        out_path = OUT_DIR / out_name
        with out_path.open("wb") as fh:
            writer.write(fh)

        # 逐页文本一致性校验：节选本第 i 页 == 源文件第 src_pages[i] 页
        src_doc = fitz.open(str(src_path))
        out_doc = fitz.open(str(out_path))
        if out_doc.page_count != len(src_pages):
            sys.exit(f"{out_name}: 页数不符（{out_doc.page_count} != {len(src_pages)}）")
        for i, src_page in enumerate(src_pages):
            a = page_text(src_doc, src_page - 1).strip()
            b = page_text(out_doc, i).strip()
            if a != b:
                mismatches += 1
                print(f"[不一致] {out_name} 第 {i + 1} 页（源第 {src_page} 页）", file=sys.stderr)
        src_doc.close()
        out_doc.close()

        manifest.append(
            {
                "excerpt_file": f"tests/gold/l1_route/corpus/{out_name}",
                "source_doc": f"domain/corpus/{rel_src}",
                "source_sha256": sha256_of(src_path),
                "excerpt_sha256": sha256_of(out_path),
                "excerpt_pages": len(src_pages),
                "page_map": {str(i + 1): p for i, p in enumerate(src_pages)},
                "text_identical_to_source": mismatches == 0,
            }
        )
        total_pages += len(src_pages)
        print(f"{out_name}: {len(src_pages)} 页 <- {rel_src}")

    manifest_path = OUT_DIR / "manifest.json"
    manifest_path.write_text(
        json.dumps(
            {
                "generated_by": "tools/build_gold_corpus.py",
                "note": "节选本逐页文本与源文件逐字相等（校验见 text_identical_to_source）",
                "excerpts": manifest,
            },
            ensure_ascii=False,
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    print(f"\n合计 {total_pages} 页；文本不一致页数 = {mismatches}")
    if mismatches:
        sys.exit("节选本页文本与源文件不一致，终止")
    print(f"清单已写出：{manifest_path}")


if __name__ == "__main__":
    main()
