---
qb_id: doc-order-create
qb_kind: doc
qb_status: active
qb_created: "2026-02-15T02:00:00Z"
qb_updated: "2026-05-12T02:00:00Z"
qb_tags: [api, order, create]
---
# 创建订单接口规范

更新时间：2026-05-12

接口由 `reef-order` 提供，外部流量经 `quill-gateway` 转发。

## 接口路径与入参

创建订单使用 HTTP 方法 `POST`，路径为 `/api/v1/orders`。请求体为 JSON，必填字段如下：

- `sku_id`：商品规格唯一标识字符串。
- `quantity`：购买件数，整数。
- `buyer_id`：买家账户唯一标识字符串。

客户端如需防止重复提交订单，可附带请求头 `Idempotency-Key`（具体幂等有效期与去重维度遵循订单状态机文档的幂等章节）。

## 数量约束与错误码

单次下单对单个 SKU 的数量上限规定为：单次购买上限 `99 件`。当入参 `quantity` 小于 `1` 或超出上述单件数上限时，接口返回 HTTP `400` 与错误码 `ERR_ORD_2101`。

若库存服务预占库存失败（库存不足），接口返回 HTTP `409` 与错误码 `ERR_STOCK_3102`，此时不会产生持久化的有效订单记录。

## 响应字段

创建成功返回 HTTP `201`，响应体包含：

- `order_no`：服务端生成的订单号，示例值为 `ORD-00088210`（字符位宽与前缀规则详见检索服务的订单号编码规范）。
- `status`：固定为初始状态 `CREATED`。
- `expire_at`：订单支付截止时间对应的 Unix 秒级时间戳，具体未支付关单分钟数由订单状态机配置决定。
