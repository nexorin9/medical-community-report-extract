# 医共体报送报表抽取汇总

> 牵头医院医共体办公室的数据专员，把本月各成员单位报上来的运营报表 PDF 丢进一个目录，
> 跑一条命令，拿回一张能直接交上去的《医共体运营数据汇总表》——每个数字都写着取自哪个文件第几页；
> 拍照件与乱码页单独列出来，提醒先退回去重处理。

医共体的月度运营数据由各成员单位分别填报、各自导出 PDF，再由牵头医院汇总。
这套流程的痛点不在"填"，而在"抄"：专员逐份打开 PDF、翻到表一、逐行把数字敲进 Excel，
再靠肉眼分辨哪几份是拍照件、哪几页是乱码。抄错的数字没人发现，凑不齐的月份更说不清是谁没报。

本工具把"抄"这一步接管掉：**版面分类 → 位置感知抽取 → 表格检出 → 格级绑定 → 区域口径归并
→ 汇总与溯源 → 幂等写回**。输出的每一行都带着原文锚点（文件、页码、表、行、列、坐标、原文片段），
专员核对时不必重新翻原件；读不出的页不进汇总数字，单独进"需重处理"清单，写清退给谁、做什么。

---

## 适用场景 / 目标岗位

| 岗位 | 什么时候用 | 得到什么 |
|------|------------|----------|
| 医共体办公室数据专员 | 月度报送截止后的汇总填报窗口 | 一张《医共体运营数据汇总表》，每行带出处，可直接交上去 |
| 医共体办公室数据专员 | 收到一批成员单位报上来的 PDF | 一份"需重处理"清单：哪份是拍照件、哪页乱码，该退给谁重处理 |
| 区域平台数据管理员 | 收到成员单位上报数据后做完整性核对 | 每个指标值的原文锚点，逐条可点回原 PDF 核对 |
| 医务/运营管理人员 | 季度、年度考核加急汇总 | 同一套口径下的成员单位横向对比表 |

> 本工具只处理**机构级**运营指标（门诊人次、床位使用率、报告及时率一类），
> 不涉及任何患者可识别明细。

---

## 能力要点

- **一次跑完一整批**：成员单位把 PDF 放进投递目录，一条命令产出可提交的汇总包，
  不用逐份打开、人工敲数字（省掉"逐份翻表""手抄拼 Excel""肉眼辨坏件"三步重复劳动）。
- **每个数字都带出处**：汇总行与溯源行一一对应，写明取自哪个文件、第几页、第几张表、
  第几行第几列、坐标框在哪、原文长什么样，专员核对不用重新翻原件。
- **读不出的页不进数字**：拍照件、乱码页、损坏件自动分流到"需重处理"清单，
  该页指标值一律留空——**绝不填 0、绝不猜数**，"没报"和"报了 0"在产物里能分开看。
- **口径统一由目录兜底**：区域指标目录是抽取白名单兼归并目标集，
  "合计""其中"这类行自然被挡在外面；名字对不上的行留给人工确认，不替人拍板。
- **导出即可提交**：固定列序、UTF-8 带 BOM，Windows Excel 双击直开不乱码；
  缺失值写空串，下游按列序解析不受影响。
- **重复跑批不重复写**：按期间与成员单位生成幂等键，同一批重跑直接返回既有结果。

---

## 快速开始

### 依赖

- Rust ≥ 1.98（工具链版本由 `rust-toolchain.toml` 固定，`rustup` 会自动切）
- 无需 Python、无需数据库、无需联网：抽取内核以本地依赖别名 `pdf-core` 引入

### 安装

```bash
# 克隆后进入项目目录
cd medical-community-report-extract

# 装依赖并构建（首次会编译抽取内核，稍慢）
cargo build --release

# 可执行文件在 target/release/medcom-report
./target/release/medcom-report --help
```

### 配置

运行参数走命令行，凭据一律**只从环境变量读**：缺哪个就点名报出变量名与用途，
退出码 `2`，不静默用空值继续跑。分通道校验，不用的通道不强求其变量。
模板见 `.env.example`（只列变量名与说明，不含任何真实值）。

| 环境变量 | 用途 | 缺失时 |
|----------|------|--------|
| `REGIONAL_PLATFORM_BASE_URL` | 区域平台根地址（读清单 / 写汇总 / 回读） | 用到平台通道时点名报错 |
| `REGIONAL_PLATFORM_TOKEN` | 区域平台 Bearer 凭据 | 用到平台通道时点名报错 |
| `REGIONAL_DB_DSN` | 只读库连接串 | 用到视图通道时点名报错 |
| `REGIONAL_DB_USER` | 只读库账号 | 用到视图通道时点名报错 |
| `REGIONAL_DB_PASSWORD` | 只读库口令 | 用到视图通道时点名报错 |
| `OPENAI_BASE_URL` | 模型网关地址（指标表头语义提议） | 用到模型通道时点名报错 |
| `OPENAI_API_KEY` | 模型网关密钥 | 用到模型通道时点名报错 |
| `OPENAI_MODEL` | 模型名 | 用到模型通道时点名报错 |
| `OPENAI_TIMEOUT_SECS` | 模型调用超时秒数 | 用到模型通道时点名报错 |

命令行参数（非凭据项）：

| 配置项 | 默认值 | 说明 |
|--------|--------|------|
| `--period` | 必填 | 报送期间，形如 `2026-01`；决定取表里哪一列当本期数 |
| `--catalog` | 必填 | 区域指标目录 CSV 路径（表头：`metric_id,name,aliases,unit,caliber`） |
| `--out` | 必填 | 导出包目录，产物写在此目录 |
| `--member-code` | 投递目录名 | 不给时取 PDF 所在目录名（`inbox/<period>/<member_code>/xxx.pdf`） |
| `--template-version` | `v1` | 报送模板版本，写进汇总行与溯源行 |

### 构建与验证

```bash
# 单元测试 + 端到端竖切测试
cargo test

# 只跑端到端竖切（真实二进制 + 真实形态样例件）
cargo test --test vertical_slice
```

### 主命令速查

```bash
# 跑一个投递目录，产出可提交的导出包
medcom-report extract-batch inbox/2026-01 \
  --period 2026-01 --catalog catalog/catalog.csv --out out/2026-01/

# 只跑单份件（核对某一家成员单位报得对不对）
medcom-report extract-batch inbox/2026-01/MEMBER_A/member_unit_a_2026_01.pdf \
  --period 2026-01 --catalog catalog/catalog.csv --out out/2026-01/

# 看某个子命令怎么用
medcom-report extract-batch --help
```

---

## 命令 / API / 配置说明

### 关键配置项

| 配置项 | 默认值 | 说明 |
|--------|--------|------|
| `--period` | 无 | 报送期间；与表头期间标签对不上的表不取数，记为"认不出值列" |
| `--catalog` | 无 | 指标目录；行名对不上目录的行不进汇总表 |
| `--out` | 无 | 导出包目录；不存在会自动创建 |
| `--member-code` | PDF 所在目录名 | 成员单位编码；文件名不作权威 |
| `--member-name` | 空 | 成员单位正式名称；来自平台报送清单时填入 |
| `--template-version` | `v1` | 模板版本；随汇总行与溯源行一起留痕 |

### CLI 子命令

| 命令 | 用途 | 关键参数 |
|------|------|----------|
| `extract-batch` | 抽取一批报送件，产出带出处的导出包 | `<INPUT>` `--period` `--catalog` `--out` `[--member-code]` `[--member-name]` `[--template-version v1]` |
| `detect-batch` | 只做分类与逐页路由，打印每页去向，不出表 | `<INPUT>` `--period` `--catalog` |
| `confirm` | 应用人工确认表，推进归并项状态 | `--out`（含 `merges.csv`）`[--by 数据专员]` |
| `writeback` | 幂等写回区域平台（未全确认 → 退出码 5） | `--period` `--out`；凭据从环境变量读 |
| `verify` | 回读区域平台并逐字段比对，差异写 `verify-diff.csv` | `--period` `--out`；凭据从环境变量读 |

退出码让自动化调用方能区分失败原因：

| 退出码 | 含义 | 典型触发 |
|--------|------|----------|
| `0` | 成功 | 跑批完成，导出包已落盘 |
| `2` | 参数错 | 目录不存在、指标目录读不了 |
| `3` | 数据不足 | 投递目录里没有 PDF；或跑完既无指标行也无待重处理项 |
| `4` | 外部不可达 | `writeback` / `verify` 连不上区域平台，或缺通道凭据 |
| `5` | 待人工确认 | `merges.csv` 还有未填 `decision` 的归并项就写回 |

### 错误与降级

| 场景 | 表现 | 处理方式 |
|------|------|----------|
| 投递目录里没有 PDF | 退出码 `3`，报错点名目录路径 | 不猜数据，先让专员确认投递目录 |
| 某页文本层解码损坏（乱码页） | 该页指标值留空，进"需重处理"清单 | 清单写明退给成员单位重新导出 PDF |
| 整份是扫描件（无文本层） | 整份件按页进"需重处理"清单 | 清单写明需导出可复制文字的 PDF 后重报 |
| 文件打不开 / 结构异常 | 该件按 `parse_error` 进清单，其余件照常处理 | 单件失败不中断同批其余件 |
| 表里认不出本期列 | 该表不出指标行，计数里体现 | 记为"认不出值列"，不猜哪一列是本期 |
| 成员单位报的值是破折号 | 值留空（空串），溯源保留原文片段 | 绝不填 0；"没报"与"报了 0"可区分 |
| 指标名对不上目录 | 该行不进汇总表，计入"未进指标目录的行" | 交人工判断，不替人归并 |

### 对接现有系统

四条通道都已落地：三路读（文件投递 / 只读视图 / 正式接口）统一成同一个
`SubmissionRecord`，一路写（正式接口幂等写回）。成员编码的权威源是视图 / 接口侧
报送清单，文件名只作线索。字段规范、幂等键与错误码映射见
`docs/api/regional-platform-api.md`，与 `spec.md` §2.3 / §2.4 逐字一致。

| 取数形态 | 现场 | 凭据 | 状态 |
|----------|------|------|------|
| 文件投递目录 | 成员单位把 PDF 丢进共享目录 | 无 | 已落地（离线可跑） |
| 只读 SQL 视图 | 专员用院内只读账号查报送库视图 | `REGIONAL_DB_*` | 已落地 |
| 正式接口读 | 区域平台报送清单与附件地址 | `REGIONAL_PLATFORM_*` | 已落地（含分页游标） |
| 正式接口写 | 汇总表幂等写回区域平台 | `REGIONAL_PLATFORM_*` | 已落地（按成员单位各自幂等） |

> `tests/fake_platform/` 是本地**协议替身**，只校验请求体 / 头 / 幂等键 / 错误码映射；
> **替身不是最终对接方式**，真实环境只换 `base_url` 与凭据，代码不变。

---

## 典型场景

### 场景 1：数据专员周一上午汇总上个月的报件

1. 把成员单位报上来的 PDF 放进 `inbox/2026-01/<成员编码>/`；
2. 跑一条 `extract-batch`；
3. 拿到 `out/2026-01/summary.csv`，直接交报表与月度运营例会。

```bash
# 1) 收件（成员单位自己放的，目录名即成员编码）
ls inbox/2026-01/

# 2) 跑批
medcom-report extract-batch inbox/2026-01 \
  --period 2026-01 --catalog catalog/catalog.csv --out out/2026-01/

# 3) 交表前核一遍：每行都有出处
column -s, -t out/2026-01/summary.csv | head -5
```

### 场景 2：批次里混着拍照件与乱码件

1. 跑批照常跑完；
2. 看"需重处理"清单，哪几份、哪几页、什么原因一目了然；
3. 按 `action` 列退回去重处理，重报后重跑同一条命令。

```bash
# 看要退给谁、做什么
column -s, -t out/2026-01/needs_reprocess.csv

# 成员单位重报后重跑（幂等：不会产生第二份汇总）
medcom-report extract-batch inbox/2026-01 \
  --period 2026-01 --catalog catalog/catalog.csv --out out/2026-01/
```

### 场景 3：指标名对不上，要人工确认口径

1. 成员单位把「门急诊合计」报成了一行，跟目录里的「门诊诊疗人次」不是一回事；
2. 这类行不进汇总表，落到待确认清单；
3. 专员确认口径后，人工确认表是唯一的确认点，确认完才允许写回。

```bash
# 1) 找待确认的行：decision 列为空
column -s, -t out/2026-01/merges.csv

# 2) 在 Excel 里把 decision 填成 confirmed（或 rejected）并留 decided_by / decided_at
#    merges.csv 是唯一的确认点，手工编辑后保存回原路径

# 3) 应用确认状态（一般跑批已完成归并，这一步把 decision 同步回状态层）
medcom-report confirm --out out/2026-01 --by 数据专员

# 4) 全确认后才允许写回；仍有一行未填 → 退出码 5，不发任何出站请求
medcom-report writeback --period 2026-01 --out out/2026-01
medcom-report verify   --period 2026-01 --out out/2026-01
```

---

## 输出样例

导出包是四张 BOM CSV 加一份 `manifest.json`，下列均为脱敏样例。

### summary.csv（可提交的汇总表）

```csv
period,member_code,member_name,template_version,metric_id,metric_name,value,unit,source_file,source_page,source_table_index,source_row,source_col,merge_source,merge_confidence,confirmed
2026-01,MEMBER_A,,v1,M001,门诊诊疗人次,"12,480",人次,member_unit_a_2026_01.pdf,2,0,2,2,alias,1.00,rule_matched
2026-01,MEMBER_A,,v1,M002,床位使用率,78.4%,%,member_unit_a_2026_01.pdf,2,0,5,2,alias,1.00,rule_matched
2026-01,MEMBER_A,,v1,M003,远程会诊例次,,例次,member_unit_a_2026_01.pdf,2,0,7,2,alias,1.00,rule_matched
```

### provenance.csv（逐行溯源，人可点回原页）

```csv
record_id,period,member_code,template_version,metric_id,file_name,file_sha256,page,table_index,row,col,page_pt_bbox,snippet,extract_path,confidence
f7fb6b4bf8fb5e56cac1ab8da751cde0ecbc42e25ff29a052480a78ff4ed42ff,2026-01,MEMBER_A,v1,M001,member_unit_a_2026_01.pdf,22a1463ca869723bf6bad6a6177e960e0a981220afd3e030049e4ce75922e769,2,0,2,2,417.5;680.0;448.0;690.0,"12,480",cell_text,1.00
3158aeaa50c366b2e14728928e171dd16aaeb03ba21d763d785f8bd6223819f2,2026-01,MEMBER_A,v1,M003,member_unit_a_2026_01.pdf,22a1463ca869723bf6bad6a6177e960e0a981220afd3e030049e4ce75922e769,2,0,7,2,438.0;550.0;448.0;560.0,—,missing_value,0.00
```

`page_pt_bbox` 是四个数值的固定串 `x1;y1;x2;y2`，PDF 用户空间坐标（左下原点，单位 pt），
拿这个矩形回到原 PDF 上就能框住那个数。

### needs_reprocess.csv（退单清单）

```csv
period,member_code,file_name,sha256,page,reason,detail,action
2026-01,MEMBER_A,member_unit_a_2026_01.pdf,22a1463ca869723bf6bad6a6177e960e0a981220afd3e030049e4ce75922e769,4,bad_encoding,文本层解码损坏（suspected_garbled_text），该页指标值留空,交回成员单位重处理：这份有乱码页，需重新导出 PDF 后重报
```

### merges.csv（人工确认表）

导出的 `merges.csv` 只收**需要人拍板**的归并项；别名与归一化直接命中的行不进这张表。
`decision` 是唯一确认点：留空即待确认，填 `confirmed` / `rejected` 才允许写回。
下表为脱敏示例（本次样例跑批全部被 alias 命中，表内只有表头、无待确认行）。

```csv
merge_id,period,member_code,template_version,raw_header,unit,sibling_headers,candidate_metric_id,confidence,evidence,merge_source,decision,decided_by,decided_at
3d9f…,2026-01,MEMBER_A,v1,门急诊合计,人次,["门诊诊疗人次"|"急诊人次"],M001,0.82,表头第2行 第3列,model,,,
```

### manifest.json 与终端运行摘要

`manifest.json` 落输入指纹、幂等键与各阶段计数；终端首屏给结论行与三个计数，
再给产物逐文件行数。以下是 `scripts/reproduce.sh` 的真实回显（脱敏掉绝对路径）：

```text
OK   抽取完成：2 份件 · 10 行指标 · 4 页需重处理 · 0 份件失败
WARN 需重处理：4 页（bad_encoding、vertical_note）
     页路由：可直接抽 2 页 · 需重处理 3 页 · 坏编码 3 页
     未进指标目录的行：12 行（合计行、「其中」行与未建目录指标）
     导出包：out/2026-01/
       summary.csv 10 行 · provenance.csv 10 行 · needs_reprocess.csv 4 行 · manifest.json 2 份件
     幂等键：5b8c0059ec7f4f98a676c7b6ebbbf7dff3669a6e2641ce07b0d3b17495bdef61
```

写回与回读的真实回显：

```text
OK   写回成功 10 行（2 家成员各自携带幂等键）
OK   回读逐字段一致（10 行），差异 0 条
```

---

## 概念 / 实测对照

### 视觉目标

本项目是批处理 CLI，没有网页界面，视觉目标是**一块终端画面**：
先给结论行（`OK` / `WARN` / `FAIL` 三个纯文本符号），再给三个计数，最后给产物行数；
不刷进度条，进定时任务不污染日志。完整视觉目标卡见
[`docs/concepts/visual-target.md`](docs/concepts/visual-target.md)（含起始态 / 首个可用瞬间 / 成形态三态）。

### 实测证据

以下每张都是真实二进制（`target/debug/medcom-report`）跑出来的终端回显，
由 `tools/capture_screenshots.py` 采集；采集前已确认 L1 / L2 / L3 三份金标准矩阵全绿。
采集脚本只做临时路径脱敏，不改任何业务数字、原因与计数。

![全部成功：单份干净数据页零需重处理](docs/screenshots/01-all-ok.png)

![含扫描件：无文本层页退回复核，值留空](docs/screenshots/02-scanned.png)

![含坏编码页：该页留空并进需重处理清单](docs/screenshots/03-bad-encoding.png)

![投递目录没有文件：退出码3并点名目录](docs/screenshots/04-empty-inbox.png)

![接口不可达：退出码4并提示检查通道](docs/screenshots/05-api-unreachable.png)

> **诚实标注**：上面写的是**视觉目标**（`docs/concepts/`），下面列的是**实测证据**
> （`docs/screenshots/`）。目标与实测在视觉上必然有差距：目标卡描述的是终态形态，
> 实测截图是当前版本真实跑出来的画面，字段与行数会随版本变化。两者**不声称完全一致**。

---

## 架构与数据流

```
  inbox/<period>/<member_code>/*.pdf
                │
                ▼
      ┌───────────────────────┐
      │ 1. 版面分类与逐页路由 │  ← 文本型 / 扫描型；哪几页读不出
      │    (pdf-core)        │
      └───────────┬───────────┘
                  │  读不出的页 ─────────────► needs_reprocess.csv（值留空）
                  ▼
      ┌───────────────────────┐
      │ 2. 表格检出            │  ← 框线 / 对齐两模，列边界与行边界
      └───────────┬───────────┘
                  ▼
      ┌───────────────────────┐
      │ 3. 格级绑定            │  ← 单元格 ↔ 文本条目，得坐标框 + 原文片段
      └───────────┬───────────┘
                  ▼
      ┌───────────────────────┐
      │ 4. 区域口径归并        │  ← 别名精确 → 归一化 → 模型提议 → 人工
      └───────────┬───────────┘
                  ▼
      ┌───────────────────────┐
      │ 5. 汇总 + 逐行溯源     │  ← 成员 × 指标矩阵；record_id 幂等键
      └───────────┬───────────┘
                  ▼
        summary.csv / provenance.csv / merges.csv
                  │
                  ▼
      ┌───────────────────────┐
      │ 6. 幂等写回 + 回读比对 │  ← Idempotency-Key + 逐字段相等
      └───────────────────────┘
```

### 关键不变量

- **溯源完整率 100%**：每条汇总行都能按 `record_id` 找回唯一一条溯源行；
  缺任一溯源项的行一律不进汇总表。
- **失败不静默改数据**：读不出的页留空并进清单，单件失败不中断同批其余件，
  降级原因只用固定枚举（`scanned` / `bad_encoding` / `parse_error` /
  `external_unreachable` / `model_unreachable`）。
- **缺失值不填 0**：破折号、空格、缺列一律留空串，"没报"与"报了 0"在产物里可区分。
- **幂等键**：`sha256(period | member_code | template_version)`；同批复跑直接返回既有结果，
  不产生第二份汇总。
- **人工确认是闸门**：`merges.csv` 的 `decision` 是唯一确认点；未经确认的归并项不得进
  可提交口径，更不得写回；`writeback` 见未确认项直接退出码 5，不发任何出站请求。
- **模型输出不推进业务状态**：模型只出归并提议（`merge_source=model`），落进 `merges.csv`
  等人确认；未经人工确认不得进汇总表、不得写回。模型不可达时降级为 `rule_only`，整包照出。
- **三层状态机**：文件级 `pending → routed → extracted → ok | needs_reprocess`；汇总级
  `pending → extracted → merged → needs_review → confirmed → written_back`；归并项级
  `pending → rule_matched | model_proposed | unmatched → confirmed | rejected`。非法跃迁被拒。

---

## 安全与合规边界

- 只处理**机构级**运营指标，不采集、不落库任何患者可识别明细；内部结构里也没有患者维度。
- 模型只做指标表头名的**语义归并提议**，不判定对错、不推进任何业务状态；
  模型输出未经人工确认不得进入可提交汇总，更不得写回区域平台。
- 凭据（区域平台 token、只读库账号、模型服务密钥）一律只从环境变量读，
  不硬编码、不进仓库、不落日志；调用元数据留痕但不落业务原文。
- 报送真实性责任仍在成员单位与牵头医院，本工具只保证"每个数从哪来"可查，
  不代替任何人签字确认。

---

## 验收与自检

| 验收项 | 命令 | 期望结果 |
|--------|------|----------|
| 全量测试 | `cargo test` | 全部通过（lib 单元 + L1/L2/L3 + 竖切 + 压力集） |
| 端到端竖切 | `cargo test --test vertical_slice` | 2 passed；汇总表 ≥1 行、坐标与片段非空、坏编码页在退单清单 |
| 三层金标准 | `python3 tests/gold/check_gold.py --layer l1`（再换 `l2`、`l3`） | 三条全 PASS；矩阵见 `reports/gold-matrix-*`（L1 1.0000/1.0000、L2 0.9560/0.9329/0.0671、L3 0.8710/0.0357） |
| 一键复现 | `bash scripts/reproduce.sh` | 退出码 0；写回 10 行（2 家各自幂等键）、回读逐字段一致差异 0 |
| 压力集 | `cargo test --test stress` | 1 passed；110 份 · 550 行 · ≤30s；数字见 `reports/stress-benchmark.md` |
| 目录里没有件 | `medcom-report extract-batch <空目录> --period 2026-01 --catalog catalog/catalog.csv --out out/` | 退出码 `3`，报错点名目录路径 |
| 缺凭据 | `env -u REGIONAL_PLATFORM_TOKEN medcom-report writeback --period 2026-01 --out out/2026-01` | 退出码 `2`，报错点名变量名与用途 |
| 未确认写回 | 留一行 `merges.csv` 的 `decision` 为空后 `medcom-report writeback --period 2026-01 --out out/2026-01` | 退出码 `5`，不发任何出站请求 |
| 接口不可达 | `REGIONAL_PLATFORM_BASE_URL=http://127.0.0.1:1 medcom-report writeback --period 2026-01 --out out/2026-01` | 退出码 `4`，提示检查通道 |
| 汇总表列序 | `head -1 out/2026-01/summary.csv` | `period,member_code,member_name,template_version,metric_id,metric_name,value,unit,source_file,source_page,source_table_index,source_row,source_col,merge_source,merge_confidence,confirmed` |
| 编码带 BOM | `head -c 3 out/2026-01/summary.csv \| xxd` | `efbb bf` |
| 缺失值不填 0 | `grep 'M003' out/2026-01/summary.csv` | `value` 列为空串，不是 `0` |
| 溯源行数对齐 | `wc -l out/2026-01/provenance.csv out/2026-01/summary.csv` | 溯源行数 = 汇总行数 + 1（表头） |

---

## 项目结构

```
medical-community-report-extract/
├── Cargo.toml                 # 依赖清单：抽取内核走本地别名 pdf-core
├── Cargo.lock                 # 锁定的依赖版本
├── rust-toolchain.toml        # 固定 Rust 1.98 工具链
├── README.md                  # 本文件：产品说明
├── qrcode.jpg                 # 关注公众号二维码
├── catalog/
│   └── catalog.csv            # 区域指标目录种子（metric_id/名称/别名/单位/口径）
├── docs/
│   ├── concepts/
│   │   └── visual-target.md   # 结构化视觉目标卡（CLI 三态）
│   ├── screenshots/           # 五种真实运行态截图（PNG，由采集脚本生成）
│   │   ├── 01-all-ok.png      # 全部成功：干净数据页零需重处理
│   │   ├── 02-scanned.png     # 含扫描件：无文本层页退回复核
│   │   ├── 03-bad-encoding.png# 含坏编码页：留空并进退单清单
│   │   ├── 04-empty-inbox.png # 投递目录空：退出码 3
│   │   └── 05-api-unreachable.png # 接口不可达：退出码 4
│   └── api/
│       └── regional-platform-api.md # 正式对接规范（读/写/幂等键/错误码/凭据）
├── src/
│   ├── main.rs                # 二进制入口：解析 CLI、调库入口、映射退出码
│   ├── lib.rs                 # 库入口：对外暴露全部层模块
│   ├── cli.rs                 # 五子命令与跑批流水线；退出码矩阵 0/2/3/4/5
│   ├── model.rs               # MetricRow / ProvenanceRecord 等行结构与固定枚举
│   ├── config.rs              # 环境变量配置面：分通道校验、缺变量点名、不泄密
│   ├── audit.rs               # audit.csv 追加写与 model_calls.jsonl（只记元数据）
│   ├── state.rs               # 三层状态机、幂等键与重放闸门
│   ├── catalog/
│   │   ├── mod.rs             # 目录门面：load / load_with_report
│   │   ├── loader.rs          # CSV schema 校验（口径/单位缺失计数）
│   │   └── index.rs           # 别名索引：别名 → 指标 ID
│   ├── extract/
│   │   ├── mod.rs             # 抽取层模块声明
│   │   ├── classify.rs        # 文档分类 + 逐页路由（数据页/需重处理/坏编码）
│   │   ├── positions.rs       # 源 TextItem → 本产品带坐标的条目
│   │   ├── quality.rs         # 坏编码页判定：读不出就不进数字
│   │   ├── tables.rs          # 表格检出：矩形线框 + 对齐启发式
│   │   ├── header.rs          # 多行表头识别与列语义还原
│   │   ├── rowspan.rs         # 合并单元格 rowspan / colspan 还原
│   │   ├── crosspage.rs       # 跨页续表合并，保留两处页码
│   │   ├── vertical.rs        # 旋转列头与竖排旁注剔除
│   │   ├── cellbind.rs        # 格 ↔ 文本归属：page_pt_bbox + snippet
│   │   ├── columns.rs         # 数据列识别与本期列定位
│   │   ├── rows.rs            # 表格行 → 带原文锚点的指标行
│   │   └── aggregate.rs       # 合计/小计/备注/「其中」行剔除
│   ├── merge/
│   │   ├── mod.rs             # 归并门面：三级判定入口
│   │   ├── normalize.rs       # 全半角/空白/括号单位后缀归一化
│   │   ├── modifiers.rs       # 修饰词剥离（合计/累计/其中…）
│   │   └── model.rs           # 模型提议解析与结构化校验
│   ├── gateway/
│   │   ├── mod.rs             # ModelGateway trait 与 NoopGateway 降级
│   │   ├── schema.rs          # 模型输入输出 JSON Schema
│   │   ├── retry.rs           # 超时/重试/错误语义
│   │   └── openai.rs          # OpenAI-compatible 请求与响应
│   ├── ingest/
│   │   ├── mod.rs             # SubmissionSource trait 与统一内部结构
│   │   ├── dir_drop.rs        # 读形态 A：投递目录（GBK 名/歧义不猜）
│   │   ├── db_view.rs         # 读形态 B：只读 SQL 视图
│   │   ├── platform_read.rs   # 读形态 C：正式接口 + 分页游标
│   │   └── conformance.rs     # 三路读同一批样例逐字段相等
│   ├── platform/
│   │   ├── mod.rs             # 出站层模块声明
│   │   ├── writeback.rs       # 写回：成员级幂等键、错误码映射、按成员分组
│   │   └── verify.rs          # 回读逐字段比对、差异写 verify-diff.csv
│   └── summarize/
│       ├── mod.rs             # 汇总层模块声明
│       ├── engine.rs          # 成员 × 指标矩阵、同成员多版本取最新
│       ├── provenance.rs      # 溯源完整率、record_id、降级动作
│       ├── merges.rs          # 人工确认表生成与 decision 应用
│       ├── manifest.rs        # manifest.json：输入指纹/幂等键/阶段计数 + 摘要渲染
│       └── export.rs          # 四张 CSV 写出：固定列序、UTF-8 BOM
├── tests/
│   ├── vertical_slice.rs      # 端到端竖切（真实二进制 + 真实形态样例件）
│   ├── l1_route.rs            # L1 页路由混淆矩阵
│   ├── l2_cells.rs            # L2 格级绑定混淆矩阵 + 基线对拍
│   ├── l3_merge.rs            # L3 归并混淆矩阵与转人工率
│   ├── stress.rs              # 规模与鲁棒性压测（不参与准确率判定）
│   ├── fake_platform/         # 本地协议替身（不是最终对接方式）
│   ├── gold/                  # L1/L2/L3 人工标注金标准（不收机器生成件）
│   └── samples/               # 脱敏样例件（合并表头/跨页续表/脏行/坏编码页）
├── reports/
│   ├── gold-matrix-l1.md      # L1 实测矩阵（precision/recall/拒判率）
│   ├── gold-matrix-l2.md      # L2 实测矩阵
│   ├── gold-matrix-l3.md      # L3 实测矩阵
│   ├── gold-matrix-l3-mistakes.csv # L3 错例明细
│   ├── baseline-compare.md    # L2 与基线做法对拍
│   └── stress-benchmark.md    # 规模压测四个数（份数/记录数/耗时/内存）
├── scripts/
│   ├── reproduce.sh           # 一键复现：跑批→校验→写回→回读
│   └── fetch_corpus.sh        # 公开 PDF 语料获取（缓存降级 + sha256 清单）
└── tools/
    ├── make_sample_pdf.py     # 样例件生成器（开发期工具）
    ├── build_l2_gold.py       # L2 金标准构造器（按模板真值写定）
    ├── gen_stress.py          # 压力集生成器
    ├── capture_screenshots.py # 真实运行态截图采集
    └── inspect_page.py        # 页版面检查（开发期工具）
```

---

## License

MIT

---

## 关注我们

欢迎扫码关注公众号，获取项目更新与交流加群：

![关注我们](qrcode.jpg)