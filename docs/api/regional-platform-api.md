# 区域平台对接规范

> 本文件是本产品与区域平台之间的**正式对接规范**，与 `spec.md` §2.3 / §2.4 逐字一致。
> 覆盖读（报送清单 + 附件）与写（汇总报表幂等写回 + 回读校验）两处岗位时刻本身
> 就是接口交互的地方。凭据只从环境变量读，不落日志、不进仓库。
>
> **测试替身 ≠ 最终对接方式**：`tests/fake_platform/` 是本地协议替身，只在测试数据层
> 校验请求体 / 头 / 幂等键 / 错误码映射；真实环境只换 `base_url` 与 token，代码不变。

## 1. 读 · 报送清单

```
GET {REGIONAL_PLATFORM_BASE_URL}/api/v1/member-submissions?period=YYYY-MM
Authorization: Bearer $REGIONAL_PLATFORM_TOKEN
```

响应（UTF-8 JSON）：

```json
{
  "period": "2026-01",
  "submissions": [
    {
      "member_code": "UNIT-A",
      "member_name": "<某成员单位>",
      "template_version": "v2026.1",
      "submitted_at": "2026-02-03T09:12:00+08:00",
      "attachments": [
        { "file_name": "<样例报送件>.pdf", "sha256": "<64 位十六进制>", "download_url": "<https://…>" }
      ]
    }
  ],
  "next_cursor": null
}
```

- **分页**：`next_cursor` 非空时以 `?period=…&cursor=<next_cursor>` 继续翻页，直到为空。
- **附件下载**：按 `download_url` 下载后计算 sha256，与清单里的 `sha256` 不符 → 判坏件并进
  `needs_reprocess.csv`，**不静默使用**。
- **部分成员未报送**：只报已报送成员，缺员单列（不猜缺员数据）。

### 读取失败路径与错误码

| 场景 | 处置 | 是否重试 |
|---|---|---|
| 401 / 403 | 立即失败，提示检查 `$REGIONAL_PLATFORM_TOKEN` | 否 |
| 404 当期无记录 | 空批正常退出（不是失败） | 否 |
| 429 / 5xx / 读超时 | 指数退避 ≤ 2 次，超次标 `read_failed` | 是（≤2） |
| 附件 sha256 不符 | 坏件进 `needs_reprocess.csv` | 否 |

## 2. 写 · 汇总报表

```
POST {REGIONAL_PLATFORM_BASE_URL}/api/v1/regional-summary-reports
Authorization: Bearer $REGIONAL_PLATFORM_TOKEN
Idempotency-Key: sha256(period|member_code|template_version)
Content-Type: application/json
```

请求体：

```json
{
  "period": "2026-01",
  "template_version": "v2026.1",
  "generated_at": "<ISO8601>",
  "metrics": [
    {
      "member_code": "UNIT-A",
      "metric_id": "outpatient_visits",
      "metric_name": "门急诊人次",
      "value": "128430",
      "unit": "人次",
      "source": {
        "file_name": "<样例报送件>.pdf",
        "sha256": "<64 位十六进制>",
        "page": 2,
        "table_index": 1,
        "row": 4,
        "col": 3,
        "page_pt_bbox": [72.0, 318.5, 108.0, 336.0],
        "snippet": "门急诊人次 128430"
      },
      "merge": {
        "metric_id": "outpatient_visits",
        "source": "model",
        "confidence": 0.91,
        "confirmed": true
      }
    }
  ]
}
```

字段约束：

- 数值一律**字符串承载**（避免浮点漂移），中文与生僻字 UTF-8。
- `source.*` 必填：`file_name` / `sha256` / `page` / `table_index` / `row` / `col` /
  `page_pt_bbox` / `snippet` 任一缺失 → 本地拒绝发送（没有来源的汇总行不进区域平台）。
- `merge.confirmed` 必须为 `true`：写回前校验全部归并项已确认，未全确认 → 拒绝写回（退出码 5），
  **不发出任何出站请求**。
- 幂等键形状：64 位小写十六进制；同批重跑同键，平台侧不产生第二份汇总。

### 写入失败路径与错误码

| 状态码 | 处置 | 是否重试 |
|---|---|---|
| 200 / 201 | 写回成功 | — |
| 409 | 视为已写回（同幂等键，幂等成功） | 否 |
| 422 | **不整批失败**，回落逐条错误报告（`WriteOutcome::PartialRejected`） | 否 |
| 429 / 5xx / 网关超时 | 指数退避重投（幂等键保证安全） | 是（≤2） |
| 401 / 403 | 立即失败，提示检查凭据 | 否 |

## 3. 回读校验

```
GET {REGIONAL_PLATFORM_BASE_URL}/api/v1/regional-summary-reports?period=YYYY-MM
Authorization: Bearer $REGIONAL_PLATFORM_TOKEN
```

逐字段比对本地汇总与平台回读：`member_code` / `metric_id` / `value` / `unit` /
`source_file` / `source_page` / `period` / `template_version`。不一致逐条写入
`out/<period>/verify-diff.csv`（列序 `key,field,local,remote`），一条一行可点回本地。
回读不到该期汇总 → 明确报「尚未写回」，**不当作通过**。

## 4. 凭据来源（只从环境变量读）

| 变量 | 用途 | 缺失时 |
|---|---|---|
| `REGIONAL_PLATFORM_BASE_URL` | 平台根地址 | 用到读/写通道时报错点名 |
| `REGIONAL_PLATFORM_TOKEN` | Bearer 凭据 | 用到读/写通道时报错点名 |
| `REGIONAL_DB_DSN` / `REGIONAL_DB_USER` / `REGIONAL_DB_PASSWORD` | 只读视图凭据 | 用到视图通道时报错点名 |
| `OPENAI_BASE_URL` / `OPENAI_API_KEY` / `OPENAI_MODEL` / `OPENAI_TIMEOUT_SECS` | 模型网关 | 用到模型通道时报错点名 |

分通道校验：不用的通道不强求其变量。凭据不落日志、不进 `manifest.json`、
不进 `model_calls.jsonl`（后者只记 base_url 的 host 与请求/响应指纹）。
