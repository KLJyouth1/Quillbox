//! 检索质量回归夹具：固定语料 + 固定查询，守住 top-1 / superseded 排除 / 虚词过滤 / absent 语义。
//! 检索权重（RRF / 四因子）调整若破坏这些断言，这里会先红。

use std::fs;
use std::path::PathBuf;

use quillbox_core::Project;

fn setup() -> (PathBuf, Project) {
    let root = std::env::temp_dir().join(format!("qb-recall-quality-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&root).unwrap();
    let p = Project::init(&root).unwrap();

    fs::write(
        root.join(".quillbox/docs/缓存命中率排查报告.md"),
        "# 缓存命中率排查报告\n\n## 排查过程\n\n大量 key 的 TTL 集中在同一秒过期，引发缓存雪崩。\n\n## 结论\n\n建议给 TTL 加随机抖动。\n",
    )
    .unwrap();
    fs::write(
        root.join(".quillbox/docs/性能压测报告.md"),
        "# 性能压测报告\n\n## 结果\n\nP99 延迟 318 ms，吞吐 1240 请求每秒。\n",
    )
    .unwrap();
    fs::write(
        root.join(".quillbox/cards/缓存治理结论.md"),
        "---\nqb_kind: card\nqb_status: active\nqb_task: 缓存治理\n---\n\n# 缓存治理结论\n\n## 结论\n\n- TTL 加 ±20% 随机抖动（证据：缓存命中率排查报告.md）\n",
    )
    .unwrap();
    // 噪声边：周报只是「引用了排查报告」，与查询无字面重合；用于验证 PPR 扩散不喧宾夺主
    fs::write(
        root.join(".quillbox/docs/周报.md"),
        "# 周报\n\n本周阅读了缓存命中率排查报告.md 与 性能压测报告.md 的结论。\n",
    )
    .unwrap();
    fs::write(
        root.join(".quillbox/cards/缓存治理结论-v2.md"),
        "---\nqb_kind: card\nqb_status: active\nqb_task: 缓存治理\nqb_supersedes: 缓存治理结论.md\n---\n\n# 缓存治理结论\n\n## 结论\n\n- TTL 加 ±25% 随机抖动并加预热（证据：缓存命中率排查报告.md）\n",
    )
    .unwrap();
    p.sync().unwrap();
    (root, p)
}

#[test]
fn recall_quality_baseline() {
    let (_root, p) = setup();
    let idx = p.index().unwrap();

    // 1) 直接命中：top-1 是排查报告
    let hits = idx.search_chunks("缓存雪崩", 5).unwrap();
    assert!(!hits.is_empty());
    assert_eq!(hits[0].rel_path, ".quillbox/docs/缓存命中率排查报告.md");

    // 2) superseded 默认排除：旧卡不出现；新卡出现
    let hits = idx.search_chunks("随机抖动", 10).unwrap();
    assert!(
        hits.iter().all(|h| h.rel_path != ".quillbox/cards/缓存治理结论.md"),
        "旧卡不应被默认召回: {hits:?}"
    );
    assert!(hits
        .iter()
        .any(|h| h.rel_path == ".quillbox/cards/缓存治理结论-v2.md"));
    // 显式 include_superseded 时旧卡可见
    let all = idx.search_chunks_including("随机抖动", 10, true).unwrap();
    assert!(all.iter().any(|h| h.rel_path == ".quillbox/cards/缓存治理结论.md"));

    // 3) 虚词不改变结果
    let a = idx.search_chunks("缓存雪崩", 5).unwrap();
    let b = idx.search_chunks("的 缓存雪崩 吗", 5).unwrap();
    assert_eq!(
        a.first().map(|h| h.rel_path.clone()),
        b.first().map(|h| h.rel_path.clone())
    );

    // 4) absent：无关查询不硬凑
    assert!(idx.search_chunks("量子纠缠与火箭回收", 5).unwrap().is_empty());

    // 5) 元信息路 / 标题路：按任务词能召回卡片
    let hits = idx.search_chunks("缓存治理", 5).unwrap();
    assert!(hits
        .iter()
        .any(|h| h.rel_path == ".quillbox/cards/缓存治理结论-v2.md"));

    // 6) PPR 扩散与噪声边：直接命中仍是 top-1，无关文档不被带出，旧卡（superseded）不经扩散路回流
    let hits = idx.search_chunks("缓存雪崩", 5).unwrap();
    assert_eq!(hits[0].rel_path, ".quillbox/docs/缓存命中率排查报告.md");
    assert!(hits.iter().all(|h| h.rel_path != ".quillbox/docs/性能压测报告.md"));
    assert!(hits.iter().all(|h| h.rel_path != ".quillbox/cards/缓存治理结论.md"));

    // 7) 置信度（尺度鲁棒：top1−top2 优势间隔 0.7 + 质量集中度 0.3）：明确赢家 → 非低置信度
    let (hits, conf) = idx.search_chunks_assessed("缓存雪崩", 5).unwrap();
    assert!(!hits.is_empty());
    assert!(!conf.low, "明确 top-1 不应判为低置信度: {conf:?}");
    assert!(conf.confidence > 0.2, "{conf:?}");
    assert!(conf.margin > 0.3, "{conf:?}");
    assert!(conf.candidates >= 2, "{conf:?}");

    // 8) 模糊宽泛查询：多篇得分接近（top1 无优势） → 低置信度（提示人工复核）
    let (amb_hits, amb) = idx.search_chunks_assessed("缓存", 8).unwrap();
    assert!(!amb_hits.is_empty());
    assert!(amb.candidates >= 2, "{amb:?}");
    assert!(amb.low, "分散命中应判低置信度: {amb:?}");
}
