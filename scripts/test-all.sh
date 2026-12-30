#!/usr/bin/env bash
# 一键验证：核心单元测试 + 集成测试、CLI 构建与冒烟、前端类型检查与构建。
# 用法：bash scripts/test-all.sh
set -euo pipefail
cd "$(dirname "$0")/.."

winpath() { if command -v cygpath >/dev/null 2>&1; then cygpath -w "$1"; else printf '%s' "$1"; fi; }

cargo_cmd() {
  if [ -f "scripts/cargo-msvc.bat" ] && command -v cmd >/dev/null 2>&1; then
    local root_win
    root_win=$(winpath "$PWD")
    cmd //c "${root_win}\\scripts\\cargo-msvc.bat $*"
  else
    cargo "$@"
  fi
}

echo "== 1/3 核心库与 MCP：单元测试 + 集成测试 =="
cargo_cmd test -p quillbox-core
cargo_cmd test -p quillbox-mcp

echo "== 2/3 CLI：构建 + 冒烟（init → adopt → reindex → guard） =="
cargo_cmd build -p quillbox-cli
TARGET_DIR="${CARGO_TARGET_DIR:-target}"
QB="$TARGET_DIR/debug/qb.exe"
[ -f "$QB" ] || QB="$TARGET_DIR/debug/qb"
SMOKE=$(mktemp -d)
trap 'rm -rf "$SMOKE"' EXIT
printf '# 冒烟报告\n\n正文。\n' > "$SMOKE/冒烟报告.md"
SMOKE_WIN=$(winpath "$SMOKE")
"$QB" init --path "$SMOKE_WIN" >/dev/null
"$QB" adopt --all --path "$SMOKE_WIN" >/dev/null
"$QB" reindex --path "$SMOKE_WIN" --json | tr -d '\n '
echo
"$QB" guard --path "$SMOKE_WIN" --json >/dev/null
echo "CLI 冒烟通过"

echo "== 3/3 前端：类型检查 + 构建 =="
( cd ui && npm run build >/dev/null && echo "ui build ok" && npm test >/dev/null && echo "ui tests ok" )

echo "全部通过"
