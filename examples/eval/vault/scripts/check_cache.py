#!/usr/bin/env python3
"""检查 nebula-cache 分片缓存指标（命中率与 P99 延迟）是否达标。

用途：读取导出的缓存指标 JSON 文件，核对各分片命中率不低于阈值、P99 延迟不高于上限。
默认最低命中率阈值为 0.85（即 85%），默认最大 P99 延迟阈值为 25 ms。
输入 JSON 支持单个分片对象 {"hit_rate": 0.9, "p99_ms": 12} 或 {"shards": [...]} 列表。

用法示例：
    python scripts/check_cache.py --metrics-file shard_metrics.json
    python scripts/check_cache.py --metrics-file m.json --min-hit-rate 0.85 --max-p99-ms 25

退出码：0 表示全部达标；1 表示存在未达标项；2 表示输入文件缺失或 JSON 格式非法。
"""

import argparse
import json
import sys


def load_metrics(path):
    with open(path, "r", encoding="utf-8") as fh:
        data = json.load(fh)
    if isinstance(data, dict) and isinstance(data.get("shards"), list):
        return data["shards"]
    if isinstance(data, dict):
        return [data]
    raise ValueError("JSON 顶层必须是对象或包含 shards 数组的对象")


def main():
    parser = argparse.ArgumentParser(description="Check nebula-cache hit-rate and P99 thresholds.")
    parser.add_argument("--metrics-file", required=True, help="缓存指标 JSON 文件路径")
    parser.add_argument("--min-hit-rate", type=float, default=0.85, help="最低命中率阈值，默认 0.85")
    parser.add_argument("--max-p99-ms", type=float, default=25.0, help="最大 P99 延迟阈值(ms)，默认 25")
    args = parser.parse_args()

    try:
        shards = load_metrics(args.metrics_file)
    except (OSError, ValueError, json.JSONDecodeError) as exc:
        print(json.dumps({"ok": False, "error": str(exc)}, ensure_ascii=False), file=sys.stderr)
        return 2

    failures = []
    for idx, item in enumerate(shards):
        shard_id = item.get("shard", idx)
        hit_rate = float(item.get("hit_rate", 0.0))
        p99_ms = float(item.get("p99_ms", 0.0))
        if hit_rate < args.min_hit_rate:
            failures.append({"shard": shard_id, "reason": "low_hit_rate", "value": hit_rate})
        if p99_ms > args.max_p99_ms:
            failures.append({"shard": shard_id, "reason": "high_p99", "value": p99_ms})

    report = {
        "ok": not failures and len(shards) > 0,
        "checked_shards": len(shards),
        "min_hit_rate": args.min_hit_rate,
        "max_p99_ms": args.max_p99_ms,
        "failures": failures,
    }
    if not shards:
        report["error"] = "empty shard list"
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
