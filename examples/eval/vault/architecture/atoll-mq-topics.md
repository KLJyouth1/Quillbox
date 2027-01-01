---
qb_id: doc-mq-topics
qb_kind: doc
qb_status: active
qb_created: "2026-01-15T03:00:00Z"
qb_updated: "2026-05-11T03:00:00Z"
qb_tags: [mq, atoll-mq, topics]
---
# atoll-mq 消息主题与容量规范

更新时间：2026-05-11

## Topic 命名规范

`atoll-mq` 的业务 topic 名称统一采用四段式命名格式：`<域>.<实体>.<事件>.v<版本>`，四段之间用小数点分隔，全部使用小写英文字母与数字。

示例：

- 支付域订单退款事件第二版：`pay.order.refunded.v2`
- 订单域订单创建事件第一版：`order.order.created.v1`

平台内部重试 topic 在原 topic 名后追加后缀 `.retry`；死信 topic 在原 topic 名后追加后缀 `.dlq`。业务代码不得把 `.retry` 或 `.dlq` 当作普通业务事件主题直接生产业务报文。

## 消息体与保留策略

为防止单条大报文拖垮 broker 页缓存与网络缓冲区，单条消息体积上限规定为 `1 MB`（超出时客户端发送端直接拒绝并抛出序列化前校验异常）。

普通业务 topic 的消息默认保留期为 `72 小时`，到期后由 broker 后台清理线程删除；消费者消费位点落后超过保留期会导致消息不可恢复，因此监控对消费滞后时间超过 `24 小时`的消费组提前告警。

## 消费者组与位点冲突

消费者组（consumer group）命名规范为 `<服务名>-<业务用途>`，例如 `lagoon-billing-recon-consumer`。两个不同业务用途的消费逻辑禁止共用同一个消费者组名。

当同一分区被两个实例以旧世代编号（generation）同时提交消费位点时，`atoll-mq` 客户端会抛出错误码 `ERR_MQ_6102`（位点提交冲突），此时应检查消费者组内实例是否发生了未完成的优雅下线。

## 序列化约束

所有业务 topic 的 value 载荷统一使用 Protobuf 编码，具体语法版本与字段兼容规则遵循《序列化协议选型》决策文档。
