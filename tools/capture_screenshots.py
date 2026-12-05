#!/usr/bin/env python3
"""采集真实运行截图（任务 45）。

从真实二进制的 stdout/stderr 采集终端回显，渲染成 PNG。
禁止设计稿：每张图的正文都是某次 cargo build 出的二进制真实跑出来的输出。
截图前必须确认 reports/gold-matrix-l{1,2,3}.md 全绿，否则拒绝采集。

用法：python3 tools/capture_screenshots.py
"""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
BIN = ROOT / "target/debug/medcom-report"
SHOTS = ROOT / "docs/screenshots"
FIX = Path("/tmp/medcom-shot-fixtures")
SCENES = FIX / "scenes"
CATALOG = ROOT / "catalog/catalog.csv"
PERIOD = "2026-01"

# 终端样式：深色底 + 等宽字，纯文本符号 OK/WARN/FAIL 用不同颜色，不用 emoji。
BG = (24, 26, 32)
FG = (208, 214, 224)
OK = (86, 204, 150)
WARN = (232, 183, 78)
FAIL = (230, 110, 110)
DIM = (128, 136, 150)
BAR = (44, 48, 58)


def find_font(size: int) -> ImageFont.FreeTypeFont:
    for p in (
        # 优先含中文字形的字体，否则 OK/WARN 行里的中文会渲染成方块。
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
        "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
    ):
        if Path(p).exists():
            return ImageFont.truetype(p, size)
    return ImageFont.load_default()


def run(tag: str, args: list[str], env_extra: dict[str, str] | None = None) -> tuple[str, int]:
    env = dict(os.environ)
    if env_extra:
        env.update(env_extra)
    cp = subprocess.run(
        [str(BIN), *args],
        cwd=ROOT,
        env=env,
        capture_output=True,
        text=True,
        timeout=120,
    )
    text = (cp.stdout or "") + (cp.stderr or "")
    print(f"  [{tag}] exit={cp.returncode} lines={len(text.splitlines())}")
    return text, cp.returncode


def header(title: str, command: str, exit_code: int) -> str:
    return (
        f"$ {command}\n"
        f"# exit={exit_code}\n"
        f"# {title}\n"
        + "-" * 78 + "\n"
    )


def render(name: str, title: str, command: str, exit_code: int, body: str) -> None:
    # 只脱敏采集用的临时路径，不改任何业务数字/原因/计数。
    body = body.replace(str(FIX), "<workspace>")
    full = header(title, command, exit_code) + body.rstrip() + "\n"
    lines = full.splitlines()
    font = find_font(15)
    pad_x, pad_y, line_h = 20, 18, 22
    char_w = font.getlength("M")
    width = int(min(110, max(72, max((len(l) for l in lines), default=72))) * char_w) + pad_x * 2
    height = pad_y * 2 + line_h * len(lines)
    img = Image.new("RGB", (width, height), BG)
    draw = ImageDraw.Draw(img)

    # 顶部窗口栏，纯装饰，不含业务信息
    draw.rectangle([0, 0, width, 26], fill=BAR)
    draw.text((pad_x, 5), "medcom-report  /  terminal transcript", font=find_font(12), fill=DIM)

    y = pad_y + 10
    for line in lines:
        color = FG
        stripped = line.strip()
        if stripped.startswith("$ ") or stripped.startswith("#"):
            color = DIM
        elif stripped.startswith("OK ") or stripped.startswith("==>"):
            color = OK
        elif stripped.startswith("WARN") or "SKIP" in stripped:
            color = WARN
        elif stripped.startswith("FAIL") or "error" in stripped.lower():
            color = FAIL
        draw.text((pad_x, y), line, font=font, fill=color)
        y += line_h

    SHOTS.mkdir(parents=True, exist_ok=True)
    out = SHOTS / name
    img.save(out)
    print(f"  -> {out.relative_to(ROOT)} ({img.width}x{img.height})")


def ensure_gold_green() -> None:
    for layer in ("1", "2", "3"):
        path = ROOT / f"reports/gold-matrix-l{layer}.md"
        if not path.exists():
            sys.exit(f"FAIL 缺金标准矩阵 {path}，拒绝截图")
        text = path.read_text(encoding="utf-8")
        if "不达标" in text:
            sys.exit(f"FAIL 金标准 L{layer} 有不达标项，拒绝截图")


def main() -> None:
    if not BIN.exists():
        sys.exit(f"FAIL 缺二进制 {BIN}，先 cargo build")
    print("检查金标准全绿：")
    ensure_gold_green()
    print("  OK L1/L2/L3 均无「不达标」项")

    SHOTS.mkdir(parents=True, exist_ok=True)
    work = FIX / "out"

    # 1) 全部成功：单份干净数据页
    clean_inbox = SCENES / "inbox" / PERIOD / "MEMBER_C"
    out = work / "all_ok"
    text, code = run("全部成功", [
        "extract-batch", str(clean_inbox), "--period", PERIOD,
        "--catalog", str(CATALOG), "--out", str(out),
    ])
    render("01-all-ok.png", "全部成功：单份干净数据页，零需重处理",
           f"./medcom-report extract-batch inbox/{PERIOD}/MEMBER_C ... --out out/{PERIOD}", code, text)

    # 2) 含扫描件：无文本层 PDF
    scan_inbox = SCENES / "inbox" / PERIOD / "MEMBER_D"
    out = work / "scanned"
    text, code = run("含扫描件", [
        "extract-batch", str(scan_inbox), "--period", PERIOD,
        "--catalog", str(CATALOG), "--out", str(out),
    ])
    render("02-scanned.png", "含扫描件：无文本层页退回复核，值留空",
           f"./medcom-report extract-batch inbox/{PERIOD}/MEMBER_D ... --out out/{PERIOD}", code, text)

    # 3) 含坏编码页：真实样例 A（自带 1 页坏编码 + 1 页竖排注）
    sample_a = ROOT / "tests/samples/2026-01/MEMBER_A"
    out = work / "bad_encoding"
    text, code = run("含坏编码页", [
        "extract-batch", str(sample_a), "--period", PERIOD,
        "--catalog", str(CATALOG), "--out", str(out),
    ])
    render("03-bad-encoding.png", "含坏编码页：该页留空、进需重处理清单",
           f"./medcom-report extract-batch tests/samples/{PERIOD}/MEMBER_A ... --out out/{PERIOD}", code, text)

    # 4) 投递目录没有文件
    empty = FIX / "empty-inbox" / PERIOD
    empty.mkdir(parents=True, exist_ok=True)
    for stale in empty.glob("*.pdf"):
        stale.unlink()
    out = work / "empty"
    text, code = run("空目录", [
        "extract-batch", str(empty), "--period", PERIOD,
        "--catalog", str(CATALOG), "--out", str(out),
    ])
    render("04-empty-inbox.png", "投递目录没有文件：退出码 3，点名目录",
           f"./medcom-report extract-batch inbox/{PERIOD}/ (empty) ... --out out/{PERIOD}", code, text)

    # 5) 接口不可达：writeback 打一个没人监听的端口
    unreachable_out = work / "unreachable"
    unreachable_out.mkdir(parents=True, exist_ok=True)
    # 造一份最小 summary.csv，绕过 merges 门禁（无 merges.csv 即视为全确认）
    (unreachable_out / "summary.csv").write_bytes(
        "period,member_code,member_name,template_version,metric_id,metric_name,value,unit,"
        "source_file,source_page,source_table_index,source_row,source_col,merge_source,merge_confidence,confirmed\n"
        "2026-01,MEMBER_A,,v1,M001,门诊诊疗人次,12480,人次,a.pdf,2,0,2,2,alias,1.00,rule_matched\n".encode("utf-8-sig")
    )
    text, code = run("接口不可达", [
        "writeback", "--period", PERIOD, "--out", str(unreachable_out),
    ], env_extra={
        "REGIONAL_PLATFORM_BASE_URL": "http://127.0.0.1:19321",
        "REGIONAL_PLATFORM_TOKEN": "fake-token-for-screenshot",
    })
    render("05-api-unreachable.png", "接口不可达：退出码 4，提示检查通道",
           f"./medcom-report writeback --period {PERIOD} --out out/{PERIOD}  # base_url 不可达", code, text)

    print(f"完成：{len(list(SHOTS.glob('*.png')))} 张 PNG 落在 {SHOTS.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
