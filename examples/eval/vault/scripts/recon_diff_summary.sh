#!/usr/bin/env bash
# 对账差异 CSV 汇总脚本：统计不一致行数、差额合计（分）与涉及去重订单数。
# 输入 CSV 列格式（首行为表头）：batch_id,order_no,expected_cents,actual_cents
#   batch_id       对账批次号
#   order_no       订单号（如 ORD-00088210）
#   expected_cents 内部预期金额（单位：分，整数）
#   actual_cents   渠道实际金额（单位：分，整数）
# 判定规则：expected_cents 与 actual_cents 数值不相等即记为一行差异。
# 输出示例：mismatch_rows=12 diff_sum_cents=-4500 unique_orders=11
# 退出码：正常输出统计结果返回 0；未提供文件参数返回 2；文件不可读返回 2。

set -euo pipefail

if [ "$#" -lt 1 ]; then
    echo "Usage: $0 <recon_diff.csv>" >&2
    exit 2
fi

csv_file="$1"
if [ ! -r "$csv_file" ]; then
    echo "CSV file not readable: $csv_file" >&2
    exit 2
fi

awk -F',' '
NR == 1 && $1 == "batch_id" { next }
{
    expected = $3 + 0
    actual = $4 + 0
    if (expected != actual) {
        mismatch_rows += 1
        diff_sum_cents += (expected - actual)
        if (!seen[$2]++) {
            unique_orders += 1
        }
    }
}
END {
    printf "mismatch_rows=%d diff_sum_cents=%d unique_orders=%d\n", mismatch_rows, diff_sum_cents, unique_orders
}
' "$csv_file"
