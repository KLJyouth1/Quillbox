#!/usr/bin/env python3
"""从网关与支付服务日志中提取支付错误并聚合统计。

功能：扫描日志文本中的支付错误码（形如 ERR_PAY_ 加 4 位数字，如 ERR_PAY_4091）以及标准
订单号（ORD- 加 8 位数字），按错误码聚合出现次数并统计受影响的去重订单号数量。
输出 JSON 包含 total_matches、受影响去重订单总数 affected_orders，以及按错误码计数
的字典字段 by_code（查询时可直接看 by_code 键名）。日志文件传入 "-" 表示从标准输入读取。

用法示例：
    python scripts/extract_pay_errors.py gateway.log
    python scripts/extract_pay_errors.py gateway.log --top 3
"""

import argparse
from collections import Counter
import json
import re
import sys

ERR_PATTERN = re.compile(r"ERR_PAY_\d{4}")
ORDER_PATTERN = re.compile(r"ORD-\d{8}")


def scan_lines(lines):
    by_code = Counter()
    orders = set()
    total = 0
    for line in lines:
        codes = ERR_PATTERN.findall(line)
        if not codes:
            continue
        found_orders = ORDER_PATTERN.findall(line)
        for code in codes:
            by_code[code] += 1
            total += 1
        orders.update(found_orders)
    return total, orders, by_code


def main():
    parser = argparse.ArgumentParser(description="Extract ERR_PAY_* codes and order counts from logs.")
    parser.add_argument("log_path", help="日志文件路径，或 - 表示标准输入")
    parser.add_argument("--top", type=int, default=10, help="by_code 中最多保留前多少种错误码，默认 10")
    args = parser.parse_args()

    try:
        if args.log_path == "-":
            total, orders, by_code = scan_lines(sys.stdin)
        else:
            with open(args.log_path, "r", encoding="utf-8", errors="replace") as fh:
                total, orders, by_code = scan_lines(fh)
    except OSError as exc:
        print(f"读取日志失败: {exc}", file=sys.stderr)
        return 2

    ranked = by_code.most_common(max(args.top, 0))
    result = {
        "total_matches": total,
        "affected_orders": len(orders),
        "by_code": dict(ranked),
    }
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
