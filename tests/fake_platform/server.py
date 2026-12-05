#!/usr/bin/env python3
"""本地协议替身（仅供测试）：区域平台报送清单读取 / 汇总写回 / 回读。

不是最终对接方式。真实环境只换 base_url 与 token，协议语义与这里一致：
  - GET  /api/v1/member-submissions?period=YYYY-MM[&cursor=...]
  - GET  /api/v1/attachments/<file_name>
  - POST /api/v1/regional-summary-reports  （Idempotency-Key + Bearer）
  - GET  /api/v1/regional-summary-reports?period=YYYY-MM

运行：python3 tests/fake_platform/server.py --port 8765 --mode ok
模式：ok | conflict（409） | reject401（401） | unreachable（直接断连）
"""

import argparse
import hashlib
import json
import re
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, unquote, urlparse

# 样例件来自 tests/samples/2026-01/，sha256 现场算，便于附件验收测试。
SAMPLES = Path(__file__).resolve().parent.parent / "samples" / "2026-01"
ITEMS = [
    ("MEMBER_A", "甲院", "member_unit_a_2026_01.pdf", "v1", "0"),
    ("MEMBER_B", "乙院", "member_unit_b_2026_01.pdf", "v1", "0"),
]


def build_item(member_code, member_name, file_name, version, submitted_at, base=""):
    path = SAMPLES / member_code / file_name
    digest = hashlib.sha256(path.read_bytes()).hexdigest() if path.exists() else ""
    return {
        "member_code": member_code,
        "member_name": member_name,
        "period": "2026-01",
        "template_version": version,
        "file_name": file_name,
        "sha256": digest,
        "source_kind": "platform_api",
        "submitted_at": submitted_at,
        "local_path": str(path),
        "attachment_url": base + "/api/v1/attachments/" + file_name,
    }


class Handler(BaseHTTPRequestHandler):
    mode = "ok"
    written = {}

    def log_message(self, fmt, *args):
        print("[fake-platform] " + (fmt % args), file=sys.stderr)

    def _json(self, status, payload):
        body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _bearer_ok(self):
        return self.headers.get("Authorization", "").startswith("Bearer ")

    def do_GET(self):
        parsed = urlparse(self.path)
        path = parsed.path
        query = parse_qs(parsed.query)

        if path == "/api/v1/health":
            return self._json(200, {"status": "ok", "mode": self.mode})

        if path == "/api/v1/member-submissions":
            period = query.get("period", [""])[0]
            cursor = query.get("cursor", [""])[0]
            if not period or period != "2026-01":
                return self._json(404, {"items": [], "next_cursor": ""})
            index = 1 if cursor == "2" else 0
            base = "http://" + self.headers.get("Host", "127.0.0.1:%d" % self.server.server_port)
            items = [build_item(*ITEMS[index], base=base)]
            next_cursor = "" if index else "2"  # 第一页带游标，验证分页遍历
            return self._json(200, {"items": items, "next_cursor": next_cursor})

        if path.startswith("/api/v1/attachments/"):
            name = unquote(path.rsplit("/", 1)[-1])
            found = list(SAMPLES.glob("*/" + name))
            if not found:
                return self._json(404, {"error": "附件不存在"})
            data = found[0].read_bytes()
            self.send_response(200)
            self.send_header("Content-Type", "application/pdf")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return

        if path == "/api/v1/regional-summary-reports":
            period = query.get("period", [""])[0]
            if not self._bearer_ok():
                return self._json(401, {"error": "未授权"})
            bodies = self.written.get(period)
            if not bodies:
                return self._json(404, {"error": "尚未写回"})
            # 幂等键是成员级的：一期有多家成员，就有多份 body。回读时合并所有
            # 已写回成员的 rows，按 (member_code, metric_id) 去重，重投不产生重复行。
            merged = []
            seen = set()
            for body in bodies.values():
                for row in body.get("rows", []):
                    ident = (row.get("member_code", ""), row.get("metric_id", ""))
                    if ident in seen:
                        continue
                    seen.add(ident)
                    merged.append(row)
            return self._json(200, {"period": period, "rows": merged})

        self._json(404, {"error": "未知端点"})

    def do_POST(self):
        parsed = urlparse(self.path)
        if parsed.path != "/api/v1/regional-summary-reports":
            return self._json(404, {"error": "未知端点"})

        if self.mode == "unreachable":
            # 模拟连接被对端直接掐断：不发任何 HTTP 响应。
            try:
                self.connection.shutdown(1)
                self.connection.close()
            except OSError:
                pass
            return

        key = self.headers.get("Idempotency-Key", "")
        if not self._bearer_ok():
            return self._json(401, {"error": "未授权"})
        if not re.fullmatch(r"[0-9a-f]{64}", key):
            return self._json(400, {"error": "Idempotency-Key 必须是 64 位小写 hex"})

        length = int(self.headers.get("Content-Length", "0"))
        try:
            body = json.loads(self.rfile.read(length).decode("utf-8"))
        except (ValueError, UnicodeDecodeError):
            return self._json(400, {"error": "body 不是合法 JSON"})

        errors = []
        for i, row in enumerate(body.get("rows", [])):
            if not row.get("source_file") or not row.get("source_page"):
                errors.append({"index": i, "message": "缺 source_file/source_page"})
        if errors:
            return self._json(422, {"errors": errors})

        if self.mode == "conflict":
            return self._json(409, {"status": "already_written"})
        if self.mode == "reject401":
            return self._json(401, {"error": "未授权"})

        period = body.get("period", "")
        # written[period] 是 {幂等键: body}：同一成员重投覆盖同一份，
        # 不同成员各存一份，回读时合并。两端都由 Idempotency-Key 决定去重。
        self.written.setdefault(period, {})[key] = body
        return self._json(200, {"accepted": len(body.get("rows", []))})


def main():
    parser = argparse.ArgumentParser(description="区域平台协议替身（仅供测试）")
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument("--mode", choices=["ok", "conflict", "reject401", "unreachable"], default="ok")
    args = parser.parse_args()
    Handler.mode = args.mode
    Handler.written = {}
    server = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    print("[fake-platform] listening on 127.0.0.1:%d mode=%s" % (args.port, args.mode), file=sys.stderr)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


if __name__ == "__main__":
    main()
