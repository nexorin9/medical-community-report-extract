# 视觉目标卡（CLI 形态）

> 本项目是**批处理 CLI**：岗位时刻是「跑一条命令拿一个包」，现场交的是 PDF 文件，
> 产物是 CSV / JSON，由 Excel 与区域平台直接消费。**没有浏览器面板、没有常驻服务、
> 没有账号体系** —— 因此本项目的视觉目标是一块终端画面，不是一张网页稿。
>
> 参照物：**医院纸质交班本的结构**（一张张台账页，行列分明、每行有出处）+
> **本产品自己的那一下**（每个数字后面都挂着一个「取自哪个文件第几页」的锚点）。

## 三个状态

### 起始态（还没跑）

```
$ medcom-report extract-batch --help
用法：medcom-report extract-batch <INPUT> --period <PERIOD> --catalog <CATALOG> --out <OUT>

参数：
  <INPUT>            报送件来源：单个 PDF，或一个目录
      --period <P>   报送期间，形如 2026-01
      --catalog <C>  区域指标目录 CSV
      --out <O>      导出包目录
```

画面要素：命令行提示符、参数名与用法一行一条、无装饰色、无进度条。

### 首个可用瞬间（跑完第一份件）

```
$ medcom-report extract-batch inbox/2026-01 --period 2026-01 \
      --catalog catalog/catalog.csv --out out/2026-01/

OK   抽取完成：12 份件 · 148 行指标 · 3 页需重处理 · 0 份件失败
WARN 需重处理：3 页（bad_encoding、scanned）
     未进指标目录的行：22 行（合计行、「其中」行与未建目录指标）
     导出包：out/2026-01/
       summary.csv 148 行 · provenance.csv 148 行 · needs_reprocess.csv 3 行
```

画面要素：先给结论行（`OK` / `WARN` / `FAIL` 三档纯文本符号），再给三个计数，
最后给产物行数。**不刷进度条**（批处理要能进定时任务，进度条会污染日志）。

### 成形态（交上去之前最后一次核对）

```
$ column -s, -t out/2026-01/summary.csv | head -4
period  member_code  metric_id  metric_name      value   unit  source_file              source_page  merge_source  confirmed
2026-01  MEMBER_A    M001       门诊诊疗人次      12,480  人次  member_unit_a_2026_01.pdf  2           alias         rule_matched
2026-01  MEMBER_A    M002       床位使用率        78.4%   %     member_unit_a_2026_01.pdf  2           alias         rule_matched

$ column -s, -t out/2026-01/needs_reprocess.csv
period  member_code  file_name                page  reason         detail                        action
2026-01  MEMBER_A    member_unit_a_2026_01.pdf  4   bad_encoding   文本层解码损坏（…），该页指标值留空  交回成员单位重处理：这份有乱码页…
```

画面要素：CSV 直接进 Excel 就能看；「需重处理」清单自带「退给谁、做什么」。

## 视觉语言

| 项 | 取值 | 理由 |
|---|---|---|
| 主色（结论） | 终端默认前景色，不着色 | 批处理要能进定时任务与 CI，ANSI 颜色会污染日志 |
| 状态符号 | `OK` / `WARN` / `FAIL` 三个纯文本前缀 | 禁止 emoji 当图标；纯文本在等宽终端里对齐不受影响 |
| 数字列 | CSV 内数值一律右对齐（Excel 打开即为右对齐），文本用 `tabular` 等宽 | 千分位数字左对齐时位数对不齐 |
| 缺失值 | 空串，不写 `0`、不写 `NULL` | 「没报」与「报了 0」必须能区分 |
| 密度 | 每条结论一行，不折行 | 终端默认 80 列宽，行内不塞第二层信息 |
| 留白 | 摘要与摘要之间空一行 | 三个计数各自成段，扫一眼就知道成败 |

## 必须可达的约束

- 只画终端文本画面：字符、缩进、`|` 与 `;` 分隔，**不画任何需要图形渲染的元素**
  （进度条、颜色块、动画、表格框线字符在部分终端下会错位）。
- 不画鼠标交互：CLI 无 `alert`、无右键菜单、无拖拽。
- 断言只依赖能在终端里核对的东西：退出码、产物文件、文件行数、CSV 列。
- 本卡片不产出图片；`docs/screenshots/` 里放的是真实运行截图（终端回显与导出片段），
  不是设计稿。
