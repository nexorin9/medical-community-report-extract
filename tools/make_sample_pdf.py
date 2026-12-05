#!/usr/bin/env python3
"""生成脱敏的「成员单位报送 PDF」样例夹具（开发期工具，不参与运行期链路）。

样例形态对应真实成员单位月报：封面页 + 运营指标表（两行合并表头）+ 跨页续表
（无表头、仅数据行）+ 一页编码损坏页（文本层解码为替换字符）。

字体：从系统 CJK 字体子集化出只含本文件用到字符的 TTF，以 Type0 / Identity-H /
CIDFontType2 嵌入 PDF，并附 ToUnicode CMap —— 抽取内核据此还原中文文本层。
损坏页另用一支把字形映射到 U+FFFD 的 ToUnicode，模拟扫描件转 PDF 后的乱码层。

用法（macOS）：
    python3 tools/make_sample_pdf.py tests/samples/member_unit_a_2026_01.pdf
"""

from __future__ import annotations

import io
import os
import sys
import tempfile
from typing import Iterable

from fontTools import subset
from fontTools.ttLib import TTCollection, TTFont

# ---------------------------------------------------------------- 字体来源

# 优先取思源黑体/苹方一类大陆常见字体；退而取宋体。均为系统自带，不进仓库。
FONT_CANDIDATES: list[tuple[str, int | None, str]] = [
    ("/System/Library/Fonts/PingFang.ttc", None, "PingFangSC"),
    ("/System/Library/Fonts/STHeiti Light.ttc", 1, "HeitiSC"),
    ("/System/Library/Fonts/Supplemental/Songti.ttc", 6, "SongtiSC"),
    ("/System/Library/Fonts/Hiragino Sans GB.ttc", 0, "HiraginoSansGB"),
]

PAGE_W = 595.0
PAGE_H = 842.0
LEFT = 72.0
RIGHT = 523.0

# --------------------------------------------------------------- 样例正文

COVER_TITLE = "县域医共体成员单位运营数据月报表"

COVER_LINES = [
    "成员单位：示例成员单位 A（脱敏样例）",
    "报表期间：2026 年 1 月",
    "表号：SY-2026-01-A",
    "填报人：（脱敏）    联系电话：（脱敏）",
    "填表说明：本表由成员单位每月 5 日前报送牵头医院医共体办公室；",
    "数据以成员单位 HIS、LIS 与医保结算系统当期统计口径为准。",
]

TABLE1_TITLE = "表一 医疗服务量与床位运营指标（2026 年 1 月）"

# 表格列边界（四列）：指标名称 / 计量单位 / 本期数 / 上期数
COL_X = [72.0, 232.0, 352.0, 452.0, 523.0]

# 两行表头：首行首格跨两列（colspan=2），其余各占一列
HEADER_ROW0 = ["医疗服务量指标", "", "本期数", "上期数"]
HEADER_ROW1 = ["指标名称", "计量单位", "2026 年 1 月", "2025 年 12 月"]

TABLE1_ROWS = [
    ["门诊诊疗人次", "人次", "12,480", "11,905"],
    ["住院出院人次", "人次", "1,032", "987"],
    ["其中：门诊手术台次", "台次", "210", "198"],
    ["床位使用率", "%", "78.4%", "76.1%"],
    ["出院者平均住院日", "日", "8.6", "8.9"],
    ["远程会诊例次", "例次", "—", "42"],
    ["家庭医生签约服务人次", "人次", "36,142,30", "33,880"],
    ["医保结算清单上传份数", "份", "   ", "268"],
    ["合计", "", "13,722", "13,090"],
]

TABLE1_FOOTNOTE = "注：床位使用率按实际占用床日 ÷ 可开放床日计算；“—”表示本期未报。"

TABLE2_TITLE = "表二 医疗服务效率与报告质量指标（2026 年 1 月，续）"

TABLE2_ROWS = [
    ["门急诊急诊人次", "人次", "3,214", "3,090"],
    ["出院患者满意度", "分", "96.2", "95.8"],
    ["检验报告按时率", "%", "98.0%", "97.4%"],
    ["影像报告按时率", "%", "95.5%", "96.1%"],
]

# 页边竖排注（旋转 90°，自下而上），真实报表常见
MARGIN_NOTE = "（单位：人次 / 分 / %）"

BROKEN_TITLE = "表三 财务与资产运营指标（扫描转换件）"
BROKEN_HEADER = ["指标名称", "计量单位", "本期数", "上期数"]
BROKEN_ROWS = [
    ["医疗收入合计", "万元", "1,208.6", "1,176.2"],
    ["药品采购金额", "万元", "312.4", "305.8"],
    ["大型设备原值", "万元", "4,860.0", "4,860.0"],
    ["固定资产净值率", "%", "68.2", "67.9"],
]

# --- 成员单位 B（脱敏样例）------------------------------------------------
# 与 A 同一套报表模板、不同数值；第 3、4 页同为扫描转换件（文本层解码损坏），
# 用来给「坏编码页」这一形态多留几例标注依据。

COVER_LINES_B = [
    "成员单位：示例成员单位 B（脱敏样例）",
    "报表期间：2026 年 1 月",
    "表号：SY-2026-01-B",
    "填报人：（脱敏）    联系电话：（脱敏）",
    "填表说明：本表由成员单位每月 5 日前报送牵头医院医共体办公室；",
    "数据以成员单位 HIS、LIS 与医保结算系统当期统计口径为准。",
]

TABLE_B1_TITLE = "表一 医疗服务量与床位运营指标（2026 年 1 月）"

TABLE_B1_ROWS = [
    ["门诊诊疗人次", "人次", "9,860", "9,744"],
    ["住院出院人次", "人次", "742", "731"],
    ["其中：门诊手术台次", "台次", "126", "131"],
    ["床位使用率", "%", "71.2%", "70.8%"],
    ["出院者平均住院日", "日", "9.2", "9.0"],
    ["远程会诊例次", "例次", "118", "102"],
    ["家庭医生签约服务人次", "人次", "28,905", "27,640"],
    ["医保结算清单上传份数", "份", "742", "731"],
    ["合计", "", "10,602", "10,475"],
]

TABLE_B1_FOOTNOTE = "注：床位使用率按实际占用床日 ÷ 可开放床日计算；“—”表示本期未报。"

BROKEN_TITLE_B = "表二 财务与资产运营指标（扫描转换件）"
BROKEN_ROWS_B = [
    ["医疗收入合计", "万元", "864.2", "851.7"],
    ["药品采购金额", "万元", "226.8", "219.4"],
    ["大型设备原值", "万元", "3,120.0", "3,120.0"],
    ["固定资产净值率", "%", "66.4", "65.8"],
]

BROKEN_TITLE_B2 = "表三 人员与设备运营指标（扫描转换件）"
BROKEN_ROWS_B2 = [
    ["在岗卫生技术人员数", "人", "318", "316"],
    ["床护比", "比", "1.42", "1.40"],
    ["每床设备台数", "台", "0.86", "0.85"],
    ["大型医用设备使用率", "%", "73.5", "72.9"],
]


def shifted_rows(rows: list[list[str]], shift: int) -> list[list[str]]:
    """在 B 模板上按成员偏移数值，保持千分位/百分号/空值形态不变。

    仅用于造 L2 格级标注所需的同类报送件变体（同模板、不同数值），
    不改变列结构与合并表头结构。
    """
    out: list[list[str]] = []
    for row in rows:
        cells = list(row)
        for ci in (2, 3):
            raw = cells[ci].strip()
            if not raw or raw == "—":
                continue
            if raw.endswith("%"):
                cells[ci] = f"{float(raw[:-1].replace(',', '')) + shift * 0.3:.1f}%"
            elif raw.replace(",", "").isdigit():
                cells[ci] = f"{int(raw.replace(',', '')) + shift * 137:,}"
            else:
                cells[ci] = f"{float(raw) + shift * 0.1:.1f}"
        out.append(cells)
    return out


# --------------------------------------------------------------- PDF 写出


class Pdf:
    """最小可用的 PDF 写出器（对象表 + xref + trailer）。"""

    def __init__(self) -> None:
        self._objects: list[bytes] = []

    def add(self, body: bytes) -> int:
        self._objects.append(body)
        return len(self._objects)

    def reserve(self) -> int:
        self._objects.append(b"")
        return len(self._objects)

    def put(self, num: int, body: bytes) -> None:
        self._objects[num - 1] = body

    def stream(self, data: bytes, extra: str = "") -> bytes:
        head = f"<< /Length {len(data)}{extra} >>\nstream\n".encode("latin-1")
        return head + data + b"\nendstream"

    def build(self, root: int, info: int | None = None) -> bytes:
        out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
        offsets: list[int] = []
        for idx, body in enumerate(self._objects, start=1):
            offsets.append(len(out))
            out += f"{idx} 0 obj\n".encode("latin-1") + body + b"\nendobj\n"
        xref_pos = len(out)
        size = len(self._objects) + 1
        out += f"xref\n0 {size}\n".encode("latin-1")
        out += b"0000000000 65535 f \n"
        for off in offsets:
            out += f"{off:010d} 00000 n \n".encode("latin-1")
        trailer = f"<< /Size {size} /Root {root} 0 R"
        if info is not None:
            trailer += f" /Info {info} 0 R"
        trailer += " >>"
        out += f"trailer\n{trailer}\nstartxref\n{xref_pos}\n%%EOF\n".encode("latin-1")
        return bytes(out)


def pdf_escape(text: str) -> str:
    return text.replace("\\", r"\\").replace("(", r"\(").replace(")", r"\)")


class Font:
    """子集化后的 CJK 字体，连同字形宽度与 GID 映射。"""

    def __init__(self, ttf_bytes: bytes, gid_of: dict[str, int], widths: dict[int, int], upem: int):
        self.ttf_bytes = ttf_bytes
        self.gid_of = gid_of
        self.widths = widths
        self.upem = upem

    def encode(self, text: str) -> bytes:
        out = bytearray()
        for ch in text:
            gid = self.gid_of.get(ch)
            if gid is None:
                gid = self.gid_of.get("?")
            out += gid.to_bytes(2, "big")
        return bytes(out)

    def scaled_width(self, gid: int) -> int:
        return self.widths.get(gid, 1000)

    def text_width(self, text: str, size: float) -> float:
        """一段文字在给定字号下的排版宽度（pt）。"""
        total = 0
        for ch in text:
            gid = self.gid_of.get(ch)
            total += self.scaled_width(gid) if gid is not None else self.scaled_width(self.gid_of.get("?", 0))
        return total * size / 1000.0


def load_font(chars: Iterable[str]) -> Font:
    chars = set(chars)
    last_err: Exception | None = None
    for path, face_index, _tag in FONT_CANDIDATES:
        if not os.path.exists(path):
            continue
        try:
            if path.endswith(".ttc"):
                collection = TTCollection(path, lazy=False)
                face = face_index if face_index is not None else 0
                if face >= len(collection.fonts):
                    face = 0
                font = collection.fonts[face]
            else:
                font = TTFont(path, lazy=False)
            cmap = font.getBestCmap()
            usable = {c for c in chars if ord(c) in cmap}
            if len(usable) < len(chars):
                missing = "".join(sorted(chars - usable))
                raise ValueError(f"字体缺字：{missing}")

            options = subset.Options()
            options.glyph_names = True
            options.notdef_outline = True
            options.drop_tables += ["DSIG"]
            options.layout_features = []
            options.hinting = False
            options.desubroutinize = True
            subsetter = subset.Subsetter(options=options)
            subsetter.populate(text="".join(sorted(usable)))
            subsetter.subset(font)

            # 子集化后字形重新编号， cmap 给出新 GID
            subset_cmap = font.getBestCmap()
            gid_of = {}
            for ch in usable:
                name = subset_cmap[ord(ch)]
                gid_of[ch] = font.getGlyphID(name)

            upem = font["head"].unitsPerEm
            hmtx = font["hmtx"].metrics
            widths: dict[int, int] = {}
            for ch, gid in gid_of.items():
                name = font.getGlyphName(gid)
                adv = hmtx[name][0] if name in hmtx else upem // 2
                widths[gid] = round(adv * 1000 / upem)

            buf = io.BytesIO()
            font.save(buf)
            return Font(buf.getvalue(), gid_of, widths, upem)
        except Exception as exc:  # noqa: BLE001 - 换下一个候选字体
            last_err = exc
    raise RuntimeError(f"找不到可用中文字体：{last_err}")


def to_unicode_cmap(gid_of: dict[str, int], garbled: bool) -> bytes:
    pairs = []
    for ch, gid in sorted(gid_of.items(), key=lambda kv: kv[1]):
        target = "FFFD" if garbled else ch.encode("utf-16-be").hex().upper()
        pairs.append(f"<{gid:04X}> <{target}>")
    lines = [
        "/CIDInit /ProcSet findresource begin",
        "12 dict begin",
        "begincmap",
        "/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def",
        "/CMapName /Adobe-Identity-UCS def",
        "/CMapType 2 def",
        "1 begincodespacerange",
        "<0000> <FFFF>",
        "endcodespacerange",
    ]
    for start in range(0, len(pairs), 100):
        chunk = pairs[start : start + 100]
        lines.append(f"{len(chunk)} beginbfchar")
        lines.extend(chunk)
        lines.append("endbfchar")
    lines += [
        "endcmap",
        "CMapName currentdict /CMap defineresource pop",
        "end",
        "end",
    ]
    return ("\n".join(lines) + "\n").encode("latin-1")


def width_array(font: Font) -> str:
    gids = sorted(font.widths)
    parts = []
    for gid in gids:
        parts.append(f"{gid} [{font.widths[gid]}]")
    return " ".join(parts)


class Page:
    """一页的内容流。"""

    def __init__(self) -> None:
        self.ops: list[str] = []

    def text(self, font_tag: str, size: float, x: float, y: float, s: str, data: bytes) -> None:
        hexed = data.hex().upper()
        self.ops.append(
            f"BT /{font_tag} {size} Tf 1 0 0 1 {x:.2f} {y:.2f} Tm <{hexed}> Tj ET"
        )

    def rotated_text(self, font_tag: str, size: float, x: float, y: float, data: bytes) -> None:
        hexed = data.hex().upper()
        self.ops.append(
            f"BT /{font_tag} {size} Tf 0 1 -1 0 {x:.2f} {y:.2f} Tm <{hexed}> Tj ET"
        )

    def line(self, x1: float, y1: float, x2: float, y2: float, width: float = 0.6) -> None:
        self.ops.append(
            f"{width:.2f} w 0.45 G {x1:.2f} {y1:.2f} m {x2:.2f} {y2:.2f} l S"
        )

    def content(self) -> bytes:
        return ("\n".join(self.ops) + "\n").encode("latin-1")


def draw_table(
    page: Page,
    rows: list[list[str]],
    font: Font,
    font_tag: str,
    top: float,
    row_h: float = 26.0,
    size: float = 10.0,
    col0_only: bool = False,
) -> float:
    """按四列画表格，返回表格底部 y 坐标。

    单元格一律左对齐：按对齐启发式抽列时，列边界由条目的左缘聚类而来，
    数值右对齐会让同一列的左缘散开、把一列拆成两列。右对齐的表由任务 6
    的框线/矢量线检出那一路兜住。
    """
    n_cols = len(COL_X) - 1
    y = top
    for r, row in enumerate(rows):
        for c in range(n_cols):
            value = row[c] if c < len(row) else ""
            if not value:
                continue
            x = COL_X[c] + 4.0
            page.text(font_tag, size, x, y - row_h + 8.0, value, font.encode(value))
        y -= row_h
    # 网格线
    y = top
    for _ in rows:
        for c in range(len(COL_X) - 1):
            page.line(COL_X[c], y, COL_X[c + 1], y)
        y -= row_h
    for x in COL_X:
        page.line(x, top, x, y)
    return y


def make_fonts(pdf: Pdf, font: Font) -> tuple[int, int]:
    """建两支嵌入字体：F1 正常 ToUnicode；F2 把字形映射成替换字符（模拟乱码层）。

    返回 (good_font, broken_font) 两个对象号。
    """
    good_font = pdf.add(b"")
    broken_font = pdf.add(b"")
    good_desc_font = pdf.add(b"")
    broken_desc_font = pdf.add(b"")
    good_tounicode = pdf.add(b"")
    broken_tounicode = pdf.add(b"")
    font_file = pdf.add(b"")
    descriptor = pdf.add(b"")

    pdf.put(
        good_font,
        b"<< /Type /Font /Subtype /Type0 /BaseFont /STSongSC /Encoding /Identity-H "
        b"/DescendantFonts [" + str(good_desc_font).encode() + b" 0 R] /ToUnicode "
        + str(good_tounicode).encode() + b" 0 R >>",
    )
    pdf.put(
        broken_font,
        b"<< /Type /Font /Subtype /Type0 /BaseFont /STSongSC /Encoding /Identity-H "
        b"/DescendantFonts [" + str(broken_desc_font).encode() + b" 0 R] /ToUnicode "
        + str(broken_tounicode).encode() + b" 0 R >>",
    )
    desc_body = (
        b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /STSongSC /CIDSystemInfo "
        b"<< /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor "
        + str(descriptor).encode()
        + b" 0 R /DW 1000 /W ["
        + width_array(font).encode("latin-1")
        + b"] /CIDToGIDMap /Identity >>"
    )
    pdf.put(good_desc_font, desc_body)
    pdf.put(broken_desc_font, desc_body)
    pdf.put(
        descriptor,
        b"<< /Type /FontDescriptor /FontName /STSongSC /Flags 4 "
        b"/FontBBox [-200 -300 1200 1000] /ItalicAngle 0 /Ascent 880 /Descent -120 "
        b"/CapHeight 880 /StemV 80 /FontFile2 "
        + str(font_file).encode()
        + b" 0 R >>",
    )
    pdf.put(good_tounicode, pdf.stream(to_unicode_cmap(font.gid_of, garbled=False)))
    pdf.put(broken_tounicode, pdf.stream(to_unicode_cmap(font.gid_of, garbled=True)))
    pdf.put(
        font_file,
        pdf.stream(font.ttf_bytes, extra=f" /Length1 {len(font.ttf_bytes)}"),
    )
    return good_font, broken_font


def collect_chars(strings: list[str], rows: list[list[str]]) -> set[str]:
    """收集需要子集化的字符（含常用数字与标点）。"""
    all_chars: set[str] = set()
    for s in strings:
        all_chars.update(s)
    for row in rows:
        all_chars.update("".join(row))
    all_chars.update("0123456789 .%—:/、，（）")
    return all_chars


def build_pages_a(font: Font) -> list[Page]:
    """成员单位 A 的四页：封面 / 指标表（两行合并表头）/ 跨页续表 + 页边竖排注 / 编码损坏页。"""
    page_objs: list[Page] = []

    # 第 1 页：封面
    p1 = Page()
    p1.text("F1", 18.0, LEFT, 760.0, COVER_TITLE, font.encode(COVER_TITLE))
    y = 706.0
    for line in COVER_LINES:
        p1.text("F1", 10.5, LEFT, y, line, font.encode(line))
        y -= 20.0
    p1.line(LEFT, 686.0, RIGHT, 686.0, 1.0)
    page_objs.append(p1)

    # 第 2 页：运营指标表（两行合并表头 + 脏行）
    p2 = Page()
    p2.text("F1", 13.0, LEFT, 790.0, TABLE1_TITLE, font.encode(TABLE1_TITLE))
    top = 750.0
    draw_table(p2, [HEADER_ROW0, HEADER_ROW1], font, "F1", top)
    draw_table(p2, TABLE1_ROWS, font, "F1", top - 2 * 26.0)
    bottom = top - (2 + len(TABLE1_ROWS)) * 26.0
    p2.text("F1", 9.0, LEFT, bottom - 22.0, TABLE1_FOOTNOTE, font.encode(TABLE1_FOOTNOTE))
    page_objs.append(p2)

    # 第 3 页：跨页续表（无表头）+ 页边竖排注
    p3 = Page()
    p3.text("F1", 13.0, LEFT, 790.0, TABLE2_TITLE, font.encode(TABLE2_TITLE))
    draw_table(p3, TABLE2_ROWS, font, "F1", 750.0)
    p3.rotated_text("F1", 9.0, 545.0, 470.0, font.encode(MARGIN_NOTE))
    page_objs.append(p3)

    # 第 4 页：编码损坏页（文本层解码为替换字符）
    p4 = Page()
    p4.text("F2", 13.0, LEFT, 790.0, BROKEN_TITLE, font.encode(BROKEN_TITLE))
    draw_table(p4, [BROKEN_HEADER], font, "F2", 750.0)
    draw_table(p4, BROKEN_ROWS, font, "F2", 750.0 - 26.0)
    page_objs.append(p4)
    return page_objs


def build_pages_b(font: Font, member: str = "b") -> list[Page]:
    """B 模板四页；member=c/d/e… 时同模板替换单位名、表号与数值。"""
    page_objs: list[Page] = []
    tag = member.upper()
    cover_lines = [
        ln.replace("示例成员单位 B", f"示例成员单位 {tag}").replace("SY-2026-01-B", f"SY-2026-01-{tag}")
        for ln in COVER_LINES_B
    ]
    rows_b1 = TABLE_B1_ROWS if member == "b" else shifted_rows(TABLE_B1_ROWS, ord(member) - ord("b"))

    # 第 1 页：封面
    p1 = Page()
    p1.text("F1", 18.0, LEFT, 760.0, COVER_TITLE, font.encode(COVER_TITLE))
    y = 706.0
    for line in cover_lines:
        p1.text("F1", 10.5, LEFT, y, line, font.encode(line))
        y -= 20.0
    p1.line(LEFT, 686.0, RIGHT, 686.0, 1.0)
    page_objs.append(p1)

    # 第 2 页：运营指标表（两行合并表头）
    p2 = Page()
    p2.text("F1", 13.0, LEFT, 790.0, TABLE_B1_TITLE, font.encode(TABLE_B1_TITLE))
    top = 750.0
    draw_table(p2, [HEADER_ROW0, HEADER_ROW1], font, "F1", top)
    draw_table(p2, rows_b1, font, "F1", top - 2 * 26.0)
    bottom = top - (2 + len(TABLE_B1_ROWS)) * 26.0
    p2.text("F1", 9.0, LEFT, bottom - 22.0, TABLE_B1_FOOTNOTE, font.encode(TABLE_B1_FOOTNOTE))
    page_objs.append(p2)

    # 第 3、4 页：编码损坏页（文本层解码为替换字符）
    for title, rows in ((BROKEN_TITLE_B, BROKEN_ROWS_B), (BROKEN_TITLE_B2, BROKEN_ROWS_B2)):
        p = Page()
        p.text("F2", 13.0, LEFT, 790.0, title, font.encode(title))
        draw_table(p, [BROKEN_HEADER], font, "F2", 750.0)
        draw_table(p, rows, font, "F2", 750.0 - 26.0)
        page_objs.append(p)
    return page_objs


def build_pdf(path: str, member: str = "a") -> None:
    if member == "a":
        all_chars = collect_chars(
            [
                COVER_TITLE,
                *COVER_LINES,
                TABLE1_TITLE,
                TABLE2_TITLE,
                MARGIN_NOTE,
                TABLE1_FOOTNOTE,
                BROKEN_TITLE,
            ],
            [HEADER_ROW0, HEADER_ROW1, *TABLE1_ROWS, *TABLE2_ROWS, BROKEN_HEADER, *BROKEN_ROWS],
        )
    else:
        tag = member.upper()
        extra_cover = [f"示例成员单位 {tag}（脱敏样例）", f"表号：SY-2026-01-{tag}"]
        rows_b1 = TABLE_B1_ROWS if member == "b" else shifted_rows(TABLE_B1_ROWS, ord(member) - ord("b"))
        all_chars = collect_chars(
            [
                COVER_TITLE,
                *COVER_LINES_B,
                *extra_cover,
                TABLE_B1_TITLE,
                TABLE_B1_FOOTNOTE,
                BROKEN_TITLE_B,
                BROKEN_TITLE_B2,
            ],
            [HEADER_ROW0, HEADER_ROW1, *rows_b1, BROKEN_HEADER, *BROKEN_ROWS_B, *BROKEN_ROWS_B2],
        )
    font = load_font(all_chars)

    pdf = Pdf()
    catalog_num = pdf.reserve()
    pages_num = pdf.reserve()

    # --- 字体对象 -------------------------------------------------------
    good_font, broken_font = make_fonts(pdf, font)

    # --- 页内容 ---------------------------------------------------------
    page_objs: list[Page] = build_pages_a(font) if member == "a" else build_pages_b(font, member)

    # --- 组装 -----------------------------------------------------------
    kids = []
    for page in page_objs:
        content_num = pdf.add(pdf.stream(page.content()))
        page_num = pdf.add(
            b"<< /Type /Page /Parent "
            + str(pages_num).encode()
            + b" 0 R /MediaBox [0 0 "
            + f"{PAGE_W:.0f} {PAGE_H:.0f}".encode()
            + b"] /Resources << /Font << /F1 "
            + str(good_font).encode()
            + b" 0 R /F2 "
            + str(broken_font).encode()
            + b" 0 R >> >> /Contents "
            + str(content_num).encode()
            + b" 0 R >>"
        )
        kids.append(page_num)

    pdf.put(
        pages_num,
        b"<< /Type /Pages /Kids ["
        + b" ".join(f"{k} 0 R".encode() for k in kids)
        + b"] /Count "
        + str(len(kids)).encode()
        + b" >>",
    )
    pdf.put(catalog_num, b"<< /Type /Catalog /Pages " + str(pages_num).encode() + b" 0 R >>")
    info_title = "县域医共体成员单位运营数据月报表（脱敏样例）"
    info_num = pdf.add(
        b"<< /Title <"
        + ("﻿" + info_title).encode("utf-16-be").hex().upper().encode("latin-1")
        + b"> /Producer (medcom-report fixture generator) >>"
    )

    data = pdf.build(catalog_num, info_num)
    os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
    with open(path, "wb") as fh:
        fh.write(data)
    print(f"written {path} ({len(data)} bytes, {len(page_objs)} pages, {len(font.gid_of)} glyphs)")


if __name__ == "__main__":
    target = sys.argv[1] if len(sys.argv) > 1 else "tests/samples/member_unit_a_2026_01.pdf"
    member = sys.argv[2] if len(sys.argv) > 2 else "a"
    build_pdf(target, member)
