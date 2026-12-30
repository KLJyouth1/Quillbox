//! 性能基准（默认 `#[ignore]`）：1,000 篇文档的 sync / 块级检索耗时。
//! 运行：cargo test -p quillbox-core --test perf_bench -- --ignored --nocapture

use std::fs;
use std::time::Instant;

use quillbox_core::Project;

#[test]
#[ignore]
fn bench_1000_docs() {
    let root = std::env::temp_dir().join(format!("qb-perf-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&root).unwrap();
    let p = Project::init(&root).unwrap();
    let docs = root.join(".quillbox/docs");
    let topics = [
        "缓存雪崩", "数据库迁移", "接口规范", "部署回滚", "性能压测", "日志排查", "权限设计",
        "消息队列", "灰度发布", "监控告警",
    ];
    for i in 0..1000usize {
        let t = topics[i % topics.len()];
        let body = format!(
            "# {t} 文档 {i}\n\n## 背景\n\n这是第 {i} 篇关于{t}的说明，包含若干细节与结论。\n\n## 结论\n\n- 要点一：{t} 的处理方案需要随机抖动与限流（第 {i} 篇）。\n- 要点二：相关配置见 config-{}.md。\n\n## 过程\n\n{}\n",
            i % 50,
            "步骤说明。".repeat(30)
        );
        fs::write(docs.join(format!("文档-{i:04}.md")), body).unwrap();
    }

    let t0 = Instant::now();
    let rep = p.sync().unwrap();
    let sync_ms = t0.elapsed().as_millis();
    let idx = p.index().unwrap();

    let queries = ["缓存雪崩", "数据库迁移 方案", "灰度发布 限流", "权限设计 结论", "监控告警"];
    let mut total_us = 0u128;
    let mut hits_total = 0usize;
    for q in &queries {
        for _ in 0..20 {
            let s = Instant::now();
            let hits = idx.search_chunks(q, 8).unwrap();
            total_us += s.elapsed().as_micros();
            hits_total += hits.len();
        }
    }
    let avg_ms = total_us as f64 / (queries.len() as f64 * 20.0 * 1000.0);
    println!(
        "[perf] docs=1000 indexed={} sync_ms={} avg_search_ms={:.2} hits={}",
        rep.indexed, sync_ms, avg_ms, hits_total
    );
    assert_eq!(rep.indexed, 1000);
    assert!(hits_total > 0);
    assert!(avg_ms < 200.0, "单次检索应远快于 200ms：{avg_ms}");
    let _ = fs::remove_dir_all(&root);
}
