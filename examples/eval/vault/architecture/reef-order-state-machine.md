---
qb_id: doc-order-sm
qb_kind: doc
qb_status: active
qb_created: "2026-02-05T02:00:00Z"
qb_updated: "2026-04-25T02:00:00Z"
qb_tags: [order, reef-order, state-machine]
---
# reef-order 订单状态机与幂等规范

更新时间：2026-04-25

## 正常状态流转路径

`reef-order` 管理订单从创建到完结的完整状态机，状态字段名为 `status`，合法取值如下：

- 正向主链路：`CREATED`（已创建待支付）→ `PAID`（已支付）→ `FULFILLING`（履约中）→ `COMPLETED`（已完成）。
- 取消分支：处于 `CREATED` 的订单可跃迁到 `CANCELLED`（已取消）。
- 退款分支：`PAID` 或 `FULFILLING` 状态的订单发起退款时进入 `REFUNDING`（退款中），退款成功后进入 `REFUNDED`（已退款）。

其中退款主线简记为 `PAID` → `REFUNDING` → `REFUNDED`。

## 未支付自动取消时限（现行）

`reef-order` 的定时关单扫描器每分钟运行一次。现行规则下，处于 `CREATED` 状态的订单若超过 `30 分钟`仍未完成支付，将被系统自动取消，状态跃迁为 `CANCELLED` 并释放预占库存。

## 非法跃迁与错误码

任何不在上述允许边集合内的状态变更（典型例子是把已完结的 `COMPLETED` 订单直接改回 `CREATED`，或从 `CANCELLED` 改回 `PAID`）都会被状态机守卫拒绝，返回 HTTP `409` 与错误码 `ERR_ORD_2204`。调用方收到 `ERR_ORD_2204` 时不应原地重试，而应先重新读取订单当前状态。

## 下单幂等控制

客户端调用创建订单接口时可在请求头携带 `Idempotency-Key`。服务端以 `(buyer_id, Idempotency-Key)` 为唯一维度做幂等去重，幂等记录保留时长为 `24 小时`；在有效期内使用相同幂等键重复提交且请求体一致时，直接返回首次创建的订单结果而不新建订单。

## 变更记录

- 2026-04-25：未支付自动取消时限由旧版的 `15 分钟`调整为上方现行小节规定的时长。
- 2026-02-05：状态机初版发布。
