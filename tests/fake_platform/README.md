# 区域平台协议替身（仅测试用）

`server.py` 是本地 HTTP 替身，模拟区域平台的报送清单读取、汇总写回与回读，
供端到端测试使用。**它不是最终对接方式**：真实环境只换 `base_url` 与 `token`，
协议路径、请求头与字段语义保持一致。

## 启动

```bash
python3 tests/fake_platform/server.py --port 8765 --mode ok
```

参数：

| 参数 | 取值 | 说明 |
|------|------|------|
| `--port` | 整数（默认 8765） | 监听 `127.0.0.1` 的端口 |
| `--mode` | `ok` / `conflict` / `reject401` / `unreachable` | 写回应答模式 |

## 端点

| 方法 | 路径 | 行为 |
|------|------|------|
| GET | `/api/v1/member-submissions?period=2026-01[&cursor=2]` | 返回 `tests/samples/2026-01/` 下的样例件清单，sha256 现场计算；第一页带 `next_cursor=2` 用于验证分页 |
| GET | `/api/v1/attachments/<file_name>` | 返回样例 PDF 字节，供附件 sha256 验收 |
| POST | `/api/v1/regional-summary-reports` | 校验 `Authorization: Bearer …` 与 `Idempotency-Key`（64 位小写 hex），校验每行 `source_file`/`source_page` |
| GET | `/api/v1/regional-summary-reports?period=2026-01` | 回读已写回的行；未写回返回 404 `尚未写回` |

## 模式

| 模式 | POST 应答 |
|------|-----------|
| `ok` | 200 `{"accepted": n}`，并把 body 记入内存供回读 |
| `conflict` | 409（幂等命中，视为已写回） |
| `reject401` | 401（立即失败，不重试） |
| `unreachable` | 直接断开连接（验证退避与「外部服务不可达」） |

替身不打印 token、不落盘任何凭据；写回内容只留在进程内存里，进程退出即清空。
