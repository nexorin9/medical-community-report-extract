#!/usr/bin/env bash
# 一键复现（任务 44）：安装检查 → 配置检查 → 跑批 → 校验导出包 →
# 写回（打本地协议替身）→ 回读比对，一条命令走完。每步打印在做哪一步与
# 期望产物路径，失败即退出非 0。
#
# 用法：bash scripts/reproduce.sh [--skip-writeback]
#   --skip-writeback  不启协议替身，只跑离线部分（无网络也能出整包）
set -u

export PATH="$HOME/.cargo/bin:$PATH"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BIN="$ROOT/target/debug/medcom-report"
PERIOD="2026-01"
OUT="$ROOT/out/$PERIOD"
SAMPLE="$ROOT/tests/samples/2026-01"
CATALOG="$ROOT/catalog/catalog.csv"
SKIP_WB=0

while [ $# -gt 0 ]; do
  case "$1" in
    --skip-writeback) SKIP_WB=1; shift ;;
    *) echo "未知参数：$1" >&2; exit 2 ;;
  esac
done

step() { echo ""; echo "==> $*"; }

step "1/6 安装检查：cargo 工具链"
cargo --version || { echo "FAIL 缺 cargo" >&2; exit 1; }

step "2/6 构建：cargo build"
cargo build || { echo "FAIL 构建失败" >&2; exit 1; }
[ -x "$BIN" ] || { echo "FAIL 找不到二进制 $BIN" >&2; exit 1; }

step "3/6 配置检查：指标目录与样例件"
[ -f "$CATALOG" ] || { echo "FAIL 缺指标目录 $CATALOG" >&2; exit 1; }
[ -d "$SAMPLE" ] || { echo "FAIL 缺样例目录 $SAMPLE" >&2; exit 1; }

step "4/6 跑批：extract-batch → $OUT"
rm -rf "$OUT"
"$BIN" extract-batch "$SAMPLE" --period "$PERIOD" --catalog "$CATALOG" --out "$OUT" \
  || { echo "FAIL 跑批失败" >&2; exit 1; }

step "5/6 校验导出包：summary.csv / provenance.csv / needs_reprocess.csv / manifest.json"
for f in summary.csv provenance.csv needs_reprocess.csv manifest.json; do
  [ -f "$OUT/$f" ] || { echo "FAIL 缺产物 $OUT/$f" >&2; exit 1; }
  echo "   OK $f ($(wc -l < "$OUT/$f") 行)"
done
python3 - "$OUT" <<'PY'
import csv, json, sys
from pathlib import Path
out = Path(sys.argv[1])
def rows(name):
    with (out/name).open(encoding='utf-8-sig') as f:
        return list(csv.DictReader(f))
s = rows('summary.csv'); p = rows('provenance.csv')
if len(s) != len(p):
    sys.exit(f"FAIL 溯源不完整：summary {len(s)} 行，provenance {len(p)} 行")
ids = {r['record_id'] for r in p}
if len(ids) != len(p):
    sys.exit("FAIL record_id 不唯一")
m = json.loads((out/'manifest.json').read_text(encoding='utf-8'))
print(f"   OK 溯源完整率 100%（{len(s)} 行），manifest 幂等键 {m.get('idempotency_key','')[:16]}…")
PY
[ $? -eq 0 ] || exit 1

if [ "$SKIP_WB" -eq 1 ]; then
  step "6/6 跳过写回（--skip-writeback）；离线整包已产出"
  echo "OK   复现完成（离线部分）"
  exit 0
fi

step "6/6 写回与回读（本地协议替身；替身不是最终对接方式）"
# 端口可覆盖，避开本机可能被占用的端口；默认 18899。
FAKE_PORT="${FAKE_PLATFORM_PORT:-18899}"
if curl -fsS "http://127.0.0.1:${FAKE_PORT}/api/v1/health" >/dev/null 2>&1; then
  echo "FAIL 端口 ${FAKE_PORT} 已被占用（疑似别的替身或服务），拒绝复用；请设 FAKE_PLATFORM_PORT 换端口" >&2
  exit 1
fi
python3 tests/fake_platform/server.py --port "$FAKE_PORT" --mode ok >/tmp/medcom-fake-platform.log 2>&1 &
FAKE_PID=$!
cleanup() { kill "$FAKE_PID" 2>/dev/null || true; }
trap cleanup EXIT
# 等替身就绪：先确认进程没退出，再探测健康端点，最长约 5 秒（0.25s × 20 次）
READY=0
for i in $(seq 1 20); do
  kill -0 "$FAKE_PID" 2>/dev/null || { echo "FAIL 协议替身进程已退出，见 /tmp/medcom-fake-platform.log" >&2; exit 1; }
  if curl -fsS "http://127.0.0.1:${FAKE_PORT}/api/v1/health" >/dev/null 2>&1; then READY=1; break; fi
  sleep 0.25
done
[ "$READY" -eq 1 ] || { echo "FAIL 协议替身未就绪，见 /tmp/medcom-fake-platform.log" >&2; exit 1; }

export REGIONAL_PLATFORM_BASE_URL="http://127.0.0.1:${FAKE_PORT}"
export REGIONAL_PLATFORM_TOKEN="fake-token-for-local-test"
"$BIN" writeback --period "$PERIOD" --out "$OUT" \
  || { echo "FAIL 写回失败" >&2; exit 1; }
"$BIN" verify --period "$PERIOD" --out "$OUT" \
  || { echo "FAIL 回读校验失败" >&2; exit 1; }

echo "OK   复现完成（含写回与回读）"
