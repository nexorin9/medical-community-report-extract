#!/usr/bin/env python3
"""独立页面勘察工具（标注用，**不参与运行期链路**）。

用途：为 `tests/gold/l1_route/` 的人工标注提供**页面事实**，供标注人只看原页
就能写下期望路由。工具只做「把这一页长什么样说清楚」这件事：

    python3 tools/inspect_page.py <pdf> [page ...]
    python3 tools/inspect_page.py --json <pdf> [page ...]

输出字段（每页一条）：

    page            页码（1 起）
    chars           可抽取文本字符数
    cjk / digit     中文字符数 / 数字字符数
    repl            U+FFFD 替换字符数（文本层解码损坏的直接证据）
    dotleader       点线字符数（目录页特征）
    lines           文本行数
    col_starts      出现 ≥3 次的左边界 x 聚类数（列结构迹象）
    tableish_rows   同时含数字与中文的行数（数据行迹象）
    images          页内图像数
    drawings        页内矢量绘图对象数
    vertical        竖排（dir≠(1,0)）文本块数
    preview         正文前 60 字

**纪律**：本工具**不读**本产品的判定内核输出，也不写任何期望路由；
期望路由由标注人看上面的页面事实 + 原页自行写下。
"""

from __future__ import annotations

import json
import sys

try:
    import fitz  # PyMuPDF
except ImportError:  # pragma: no cover - 标注期环境问题
    sys.exit("需要 PyMuPDF：python3 -m pip install pymupdf")

# 文本层解码损坏时 PDF 阅读器给出的替换字符（U+FFFD）。
REPLACEMENT_CHAR = chr(0xFFFD)


def inspect_page(doc: "fitz.Document", index: int) -> dict:
    page = doc[index]
    text = page.get_text("text")
    stripped = text.strip()

    repl = stripped.count(REPLACEMENT_CHAR)
    dotleader = stripped.count("…") + stripped.count("···")
    cjk = sum(1 for ch in stripped if "一" <= ch <= "鿿")
    digit = sum(1 for ch in stripped if ch.isdigit())

    raw = page.get_text("dict")
    lines: list[str] = []
    col_x: dict[int, int] = {}
    vertical = 0
    for block in raw.get("blocks", []):
        if block.get("type") != 0:
            continue
        for line in block.get("lines", []):
            spans = line.get("spans", [])
            if not spans:
                continue
            line_text = "".join(s.get("text", "") for s in spans).strip()
            if not line_text:
                continue
            lines.append(line_text)
            x0 = round(line["bbox"][0])
            col_x[x0] = col_x.get(x0, 0) + 1
            direction = spans[0].get("dir", (1, 0))
            if abs(direction[0]) < 0.5 and abs(direction[1]) > 0.5:
                vertical += 1

    tableish = sum(1 for ln in lines if any(c.isdigit() for c in ln) and any("一" <= c <= "鿿" for c in ln))

    return {
        "page": index + 1,
        "chars": len(stripped),
        "cjk": cjk,
        "digit": digit,
        "repl": repl,
        "dotleader": dotleader,
        "lines": len(lines),
        "col_starts": sum(1 for v in col_x.values() if v >= 3),
        "tableish_rows": tableish,
        "images": len(page.get_images(full=True)),
        "drawings": len(page.get_drawings()),
        "vertical": vertical,
        "preview": stripped.replace("\n", " ")[:60],
    }


def main() -> None:
    args = [a for a in sys.argv[1:] if a != "--json"]
    as_json = "--json" in sys.argv
    if not args:
        sys.exit(__doc__ or "用法：inspect_page.py [--json] <pdf> [page ...]")
    path = args[0]
    doc = fitz.open(path)
    pages = [int(a) for a in args[1:]] or list(range(1, doc.page_count + 1))
    records = []
    for p in pages:
        if not 1 <= p <= doc.page_count:
            sys.exit(f"{path}: 页码越界 {p}（共 {doc.page_count} 页）")
        records.append(inspect_page(doc, p - 1))
    doc.close()

    if as_json:
        for r in records:
            print(json.dumps(r, ensure_ascii=False))
        return

    head = f"{'pg':>4} {'chars':>6} {'cjk':>5} {'dig':>5} {'repl':>4} {'dot':>4} {'ln':>4} {'col':>4} {'trow':>5} {'img':>4} {'drw':>5} {'vrt':>4}  preview"
    print(head)
    print("-" * len(head))
    for r in records:
        print(
            f"{r['page']:>4} {r['chars']:>6} {r['cjk']:>5} {r['digit']:>5} {r['repl']:>4} "
            f"{r['dotleader']:>4} {r['lines']:>4} {r['col_starts']:>4} {r['tableish_rows']:>5} "
            f"{r['images']:>4} {r['drawings']:>5} {r['vertical']:>4}  {r['preview']}"
        )


if __name__ == "__main__":
    main()
