#!/usr/bin/env bash
# 公开 PDF 语料获取（任务 42）：按固定清单下载到 tests/fixtures/corpus/，
# 落盘 URL + sha256 清单。语料只作版面层回归与鲁棒性，不进 tests/gold/。
#
# 断网降级：已有缓存时用缓存并在输出里标明「使用缓存」；
# 既无缓存又无网络时显式报错退出非 0，不静默跳过回归。
#
# 用法：bash scripts/fetch_corpus.sh [--target 200]
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CACHE_DIR="$ROOT/tests/fixtures/corpus"
MANIFEST="$CACHE_DIR/manifest.tsv"
TARGET=200

while [ $# -gt 0 ]; do
  case "$1" in
    --target) TARGET="$2"; shift 2 ;;
    *) echo "未知参数：$1" >&2; exit 2 ;;
  esac
done

mkdir -p "$CACHE_DIR"

# 清单格式：url<TAB>文件名。均为公开、可再分发的 PDF（W3C / Mozilla pdf.js /
# py-pdf 的测试与示例件），只作版面层回归。真实院内报送件不在公开源里，
# 维护者可把院内脱敏件按同样格式追加到这里。
# 规模目标 ≥200 是验收目标；公开稳定源有限时如实报缺口，不伪造数量。
SOURCES=(
  "https://www.w3.org/WAI/ER/tests/xhtml/testfiles/resources/pdf/dummy.pdf|w3c-dummy.pdf"
  "https://cdn.jsdelivr.net/gh/mozilla/pdf.js@master/test/pdfs/basicapi.pdf|pdfjs-basicapi.pdf"
  "https://cdn.jsdelivr.net/gh/py-pdf/pypdf@main/resources/crazyones.pdf|pypdf-crazyones.pdf"
)

cached_count() {
  [ -d "$CACHE_DIR" ] && find "$CACHE_DIR" -type f -name '*.pdf' | wc -l | tr -d ' '
}

download_one() {
  local url="$1" name="$2" dest="$CACHE_DIR/$name"
  if [ -f "$dest" ]; then
    echo "使用缓存：$name"
    return 0
  fi
  if command -v curl >/dev/null 2>&1; then
    if curl -fsSL --connect-timeout 8 --max-time 40 "$url" -o "$dest" 2>/dev/null; then
      echo "下载：$name"
      return 0
    fi
  fi
  rm -f "$dest"
  return 1
}

: > "$MANIFEST"
printf 'sha256\turl\tfile\n' >> "$MANIFEST"

downloaded=0
cached=0
listed=0
for src in "${SOURCES[@]}"; do
  url="${src%%|*}"
  name="${src##*|}"
  before=0
  [ -f "$CACHE_DIR/$name" ] && before=1
  if download_one "$url" "$name"; then
    if [ "$before" -eq 1 ]; then
      cached=$((cached + 1))
    else
      downloaded=$((downloaded + 1))
    fi
    sha=$(shasum -a 256 "$CACHE_DIR/$name" 2>/dev/null | awk '{print $1}')
    printf '%s\t%s\t%s\n' "$sha" "$url" "$name" >> "$MANIFEST"
    listed=$((listed + 1))
  else
    echo "WARN 下载失败，跳过：$name（$url）"
  fi
done

# 断网降级：有缓存就用缓存（即便这次没下载成功）
count=$(cached_count)
if [ "$count" -eq 0 ]; then
  echo "FAIL 既无缓存又无法下载公开语料；不静默跳过回归。请检查网络或预置 tests/fixtures/corpus/。" >&2
  exit 1
fi

# 清单与缓存一致性：每个列出文件都要有 sha256 且文件在盘。
while IFS=$'\t' read -r sha url name; do
  [ "$sha" = "sha256" ] && continue
  [ -f "$CACHE_DIR/$name" ] || { echo "FAIL 清单里的文件缺失：$name" >&2; exit 1; }
  [ ${#sha} -eq 64 ] || { echo "FAIL 清单里的 sha256 不合法：$name" >&2; exit 1; }
done < "$MANIFEST"

if [ "$count" -lt "$TARGET" ]; then
  echo "WARN 目标 ≥${TARGET} 份公开 PDF，实际 ${count} 份，缺口 $((TARGET - count)) 份。"
  echo "     清单登记 ${listed} 份（本次新下载 ${downloaded} 份 · 使用缓存 ${cached} 份）。"
  echo "     缺口原因：公开稳定可再分发 PDF 源有限；院内脱敏件需维护者按 SOURCES 格式追加。"
else
  echo "OK   公开语料 ${count} 份（目标 ≥${TARGET}），清单：${MANIFEST}"
fi
exit 0
