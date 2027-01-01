---
qb_id: card-cache-ttl-v1
qb_kind: card
qb_status: active
qb_created: "2025-11-10T09:00:00Z"
qb_updated: "2025-11-10T09:00:00Z"
qb_tags: [card, cache, ttl, history]
---
# 商品详情缓存 TTL 决策 v1（历史版本）

本卡编号：`card-cache-ttl-v1`。

生效日期：2025-11-10。

## 历史决策内容

针对键前缀为 `sku-detail-` 的热点商品详情缓存，本卡规定基础过期时间为 `30 秒`，固定值过期，不叠加任何随机抖动（即抖动幅度为零秒）。

## 治理说明

决策角色：缓存治理小组。

本卡是缓存有效期决策的第一版历史文件。后续生效的新版知识卡通过显式替代关系接管现行解释权；当新版卡完成索引同步后，本卡状态会被系统更新为 `superseded`，正文保留作为审计与历史追溯证据。
