//! 集成测试：用真实文件系统走完「收容 → 身份 → 生命周期 → 回收站 → 恢复」闭环。
//!
//! 对应 docs/TESTING.md 的契约式不变量：
//! I1 收编不丢内容且保留已声明字段；I2 索引幂等；I3 到期只标记；
//! I4 删除必经回收站且可恢复；I5 预演不动文件。

use std::fs;
use std::path::PathBuf;

use quillbox_core::model::Event;
use quillbox_core::project::Project;
use quillbox_core::textio::{self, Encoding};
use quillbox_core::{adopt, guard, lifecycle, meta_io, scan, trash, Kind, Status};

fn tmpdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("qb-e2e-{name}-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn i1_init_creates_layout_and_agents_block() {
    let root = tmpdir("init");
    fs::write(root.join("README.md"), "# demo\n").unwrap();

    let p = Project::init(&root).unwrap();
    assert!(p.layout.docs().is_dir());
    assert!(p.layout.scripts().is_dir());
    assert!(p.layout.archive().is_dir());
    assert!(p.layout.trash().is_dir());
    assert!(p.layout.cache().is_dir());

    let agents = fs::read_to_string(root.join("AGENTS.md")).unwrap();
    assert!(agents.contains("<!-- quillbox:begin -->"));
    assert!(agents.contains("<!-- quillbox:end -->"));
    // 用户原有内容不被覆盖
    assert_eq!(fs::read_to_string(root.join("README.md")).unwrap(), "# demo\n");
    // 重复初始化被拒绝
    assert!(Project::init(&root).is_err());
}

#[test]
fn i2_scan_finds_only_root_strays_then_adopt_preserves_declared() {
    let root = tmpdir("adopt");
    fs::write(root.join("README.md"), "# demo\n").unwrap();
    fs::create_dir_all(root.join("子目录")).unwrap();
    fs::write(root.join("子目录").join("忽略.md"), "# 不该被扫到\n").unwrap();
    fs::write(root.join("缓存命中率排查报告.md"), "# 排查\n\n正文内容。\n").unwrap();
    fs::write(
        root.join("已声明.md"),
        "---\nqb_kind: doc\nqb_status: active\nqb_task: 保留状态测试\n---\n\n# 已声明\n",
    )
    .unwrap();
    fs::write(root.join("warmup.sh"), "#!/usr/bin/env bash\necho hi\n").unwrap();

    let p = Project::init(&root).unwrap();
    let strays = scan::scan_strays(&p).unwrap();
    let names: Vec<String> = strays.iter().map(|s| s.rel_path.clone()).collect();
    assert!(names.contains(&"缓存命中率排查报告.md".to_string()));
    assert!(names.contains(&"已声明.md".to_string()));
    assert!(names.contains(&"warmup.sh".to_string()));
    assert_eq!(names.len(), 3, "只扫项目根，排除 protected 与子目录: {names:?}");

    let report = adopt::adopt(&p, &names, false).unwrap();
    assert_eq!(report.moved.len(), 3);
    assert!(report.skipped.is_empty());

    let idx = p.index().unwrap();
    let rpt = idx
        .by_path(".quillbox/docs/缓存命中率排查报告.md")
        .unwrap()
        .expect("报告应被收编到 docs/");
    assert_eq!(rpt.meta.kind, Kind::Report, "文件名含「报告」应推断为 report");
    assert_eq!(rpt.meta.ttl_days, Some(14));
    assert_eq!(rpt.meta.origin, "缓存命中率排查报告.md");

    let declared = idx.by_path(".quillbox/docs/已声明.md").unwrap().unwrap();
    assert_eq!(declared.meta.status, Status::Active, "已声明状态不能被重置");
    assert_eq!(declared.meta.task, "保留状态测试");

    let script = idx.by_path(".quillbox/scripts/warmup.sh").unwrap().unwrap();
    assert_eq!(script.meta.kind, Kind::Script);

    // 原位置不再存在，内容完整（正文 + 身份块都在）
    assert!(!root.join("已声明.md").exists());
    let on_disk = fs::read_to_string(root.join(".quillbox/docs/已声明.md")).unwrap();
    assert!(on_disk.contains("# 已声明"));
    assert!(on_disk.contains("qb_id: qb-"));

    // 事件里留有 adopted 记录
    let ev: Vec<Event> = idx.events(Some(&rpt.meta.id), 10).unwrap();
    assert!(ev.iter().any(|e| e.action == "adopted"));
}

#[test]
fn i3_sync_is_idempotent() {
    let root = tmpdir("sync");
    fs::write(root.join("方案.md"), "# 方案\n\n正文。\n").unwrap();
    let p = Project::init(&root).unwrap();
    let strays: Vec<String> = scan::scan_strays(&p).unwrap().into_iter().map(|s| s.rel_path).collect();
    adopt::adopt(&p, &strays, false).unwrap();

    let r1 = p.sync().unwrap();
    assert_eq!((r1.injected, r1.refreshed), (0, 0), "收编后首次同步不应再改任何文件");
    let r2 = p.sync().unwrap();
    assert_eq!((r2.injected, r2.refreshed, r2.removed), (0, 0, 0));

    // 外部改正文：哈希变化 → refreshed 一次，之后恢复幂等
    let doc = root.join(".quillbox/docs/方案.md");
    let mut text = fs::read_to_string(&doc).unwrap();
    text.push_str("补一段。\n");
    fs::write(&doc, text).unwrap();
    let r3 = p.sync().unwrap();
    assert_eq!(r3.refreshed, 1);
    let r4 = p.sync().unwrap();
    assert_eq!(r4.refreshed, 0);
}

#[test]
fn i4_expired_report_flows_through_tick_gc_trash_and_restore() {
    let root = tmpdir("lifecycle");
    Project::init(&root).unwrap();
    // 把"标记 stale 后需等待的天数"设为 0，便于测试立即清理
    fs::write(root.join(".quillbox/config.toml"), "[policy]\nstale_gc_days = 0\n").unwrap();
    let p = Project::open(&root).unwrap();

    let doc = root.join(".quillbox/docs/性能压测报告.md");
    fs::write(&doc, "# 性能压测报告\n\n## 结论\n\n慢。\n").unwrap();
    p.sync().unwrap();

    // 把更新时间拨回 40 天前（TTL 14 天 → 已超期）
    let idx = p.index().unwrap();
    let entry = idx.by_path(".quillbox/docs/性能压测报告.md").unwrap().unwrap();
    assert_eq!(entry.meta.kind, Kind::Report);
    let old = "2026-01-01T00:00:00Z";
    let mut meta = entry.meta.clone();
    meta.updated = old.to_string();
    meta_io::update_meta(&doc, &meta).unwrap();
    p.sync().unwrap();

    let idx = p.index().unwrap();
    let entry = idx.by_path(".quillbox/docs/性能压测报告.md").unwrap().unwrap();
    assert!(entry.is_expired(), "days_left = {:?}", entry.days_left);

    // tick 只标记不删除
    let tick = lifecycle::tick(&p, &idx).unwrap();
    assert_eq!(tick.marked, vec![".quillbox/docs/性能压测报告.md".to_string()]);
    assert!(doc.exists(), "tick 不能删除文件");
    let idx = p.index().unwrap();
    let entry = idx.by_path(".quillbox/docs/性能压测报告.md").unwrap().unwrap();
    assert_eq!(entry.meta.status, Status::Stale);

    // 预演不动任何文件
    let dry = lifecycle::gc(&p, &idx, true, false).unwrap();
    assert_eq!(dry.trashed.len(), 1);
    assert!(dry.dry_run);
    assert!(doc.exists(), "gc 预演不应移动文件");

    // 真正执行 → 回收站
    let real = lifecycle::gc(&p, &idx, false, false).unwrap();
    assert_eq!(real.trashed.len(), 1);
    assert!(!doc.exists(), "gc 后应从受管目录移除");
    let items = trash::list(&p).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].meta.status, Status::Trashed);

    // 恢复 → 回到受管目录 → 重置为草稿并重新计时 → 可再次索引且不会立刻再过期
    trash::restore(&p, &items[0].id, false).unwrap();
    assert!(doc.exists(), "恢复后文件应回到受管目录");
    p.sync().unwrap();
    let idx = p.index().unwrap();
    let restored = idx.by_path(".quillbox/docs/性能压测报告.md").unwrap().expect("恢复后应可再次索引");
    assert_eq!(restored.meta.status, Status::Draft, "恢复后应重置为草稿");
    assert!(!restored.is_expired(), "恢复后应重新计时，不应立刻过期");
}

#[test]
fn i5_referenced_stale_file_is_skipped_by_gc() {
    let root = tmpdir("refs");
    Project::init(&root).unwrap();
    fs::write(root.join(".quillbox/config.toml"), "[policy]\nstale_gc_days = 0\n").unwrap();
    let p = Project::open(&root).unwrap();

    let doc = root.join(".quillbox/docs/旧报告.md");
    fs::write(&doc, "# 旧报告\n\n内容。\n").unwrap();
    fs::write(root.join("AGENTS.md"), {
        let mut s = fs::read_to_string(root.join("AGENTS.md")).unwrap_or_default();
        s.push_str("\n参考 .quillbox/docs/旧报告.md\n");
        s
    })
    .unwrap();

    p.sync().unwrap();
    let idx = p.index().unwrap();
    let mut meta = idx.by_path(".quillbox/docs/旧报告.md").unwrap().unwrap().meta.clone();
    assert!(meta.ttl_days.is_some(), "旧报告按文件名应推断为 report");
    meta.updated = "2026-01-01T00:00:00Z".into();
    meta_io::update_meta(&doc, &meta).unwrap();
    p.sync().unwrap();

    let idx = p.index().unwrap();
    let entry = idx.by_path(".quillbox/docs/旧报告.md").unwrap().unwrap();
    assert!(entry.refs > 0, "AGENTS.md 提到该文件，refs 应大于 0");
    lifecycle::tick(&p, &idx).unwrap();

    let idx = p.index().unwrap();
    let gc = lifecycle::gc(&p, &idx, false, false).unwrap();
    assert!(gc.trashed.is_empty(), "被引用的文件默认不清理");
    assert_eq!(gc.skipped.len(), 1);
    assert!(gc.skipped[0].reason.contains("引用"));
    assert!(doc.exists());
}

#[test]
fn i6_guard_reports_sane_numbers_and_search_finds_cjk() {
    let root = tmpdir("guard");
    fs::write(root.join("缓存排查报告.md"), "# 缓存雪崩排查\n\n结论：TTL 同时过期。\n").unwrap();
    let p = Project::init(&root).unwrap();
    let strays: Vec<String> = scan::scan_strays(&p).unwrap().into_iter().map(|s| s.rel_path).collect();
    adopt::adopt(&p, &strays, false).unwrap();

    let idx = p.index().unwrap();
    let hits = idx.search("缓存雪崩", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rel_path, ".quillbox/docs/缓存排查报告.md");

    let g = guard::report(&p, &idx).unwrap();
    assert!(g.disk_total > 0);
    assert!(g.managed_bytes > 0);
    assert!(matches!(g.level.as_str(), "ok" | "warn" | "critical"));
    assert!(!g.dirs.is_empty());
}

#[test]
fn i7_gb18030_document_is_indexed_and_kept_in_original_encoding() {
    let root = tmpdir("gbk");
    let p = Project::init(&root).unwrap();
    let doc = root.join(".quillbox/docs/旧文档.md");
    let text = "# 旧文档\n\n中文正文。\n";
    fs::write(&doc, textio::encode(text, Encoding::Gb18030)).unwrap();

    p.sync().unwrap();
    let idx = p.index().unwrap();
    let entry = idx.by_path(".quillbox/docs/旧文档.md").unwrap().expect("GBK 文档应能被索引");
    assert_eq!(entry.title, "旧文档");
    assert_eq!(textio::encoding_of(&doc), Encoding::Gb18030, "补齐身份后仍应是 GB18030");

    let again = p.sync().unwrap();
    assert_eq!((again.injected, again.refreshed), (0, 0), "补完身份后应幂等");
    let (decoded, enc) = textio::decode(&fs::read(&doc).unwrap());
    assert_eq!(enc, Encoding::Gb18030);
    assert!(decoded.contains("中文正文"));
    assert!(decoded.contains("qb_id: qb-"));
}

#[test]
fn i8_links_form_reference_graph_and_clear_on_remove() {
    let root = tmpdir("links");
    let p = Project::init(&root).unwrap();
    fs::write(
        root.join(".quillbox/docs/方案.md"),
        "# 方案\n\n接口细节见 接口规范.md 。\n",
    )
    .unwrap();
    fs::write(
        root.join(".quillbox/docs/接口规范.md"),
        "# 接口规范\n\n被 方案.md 引用。\n",
    )
    .unwrap();
    fs::write(root.join(".quillbox/docs/孤立文档.md"), "# 孤立文档\n\n没人提到我。\n").unwrap();
    p.sync().unwrap();

    let idx = p.index().unwrap();
    let plan = idx.by_path(".quillbox/docs/方案.md").unwrap().unwrap();
    let spec = idx.by_path(".quillbox/docs/接口规范.md").unwrap().unwrap();
    let edges = idx.link_edges().unwrap();
    assert_eq!(edges.len(), 2, "方案 ↔ 接口规范 双向各提到对方: {:?}", edges.iter().map(|e| (&e.src, &e.dst)).collect::<Vec<_>>());
    assert!(edges.iter().any(|e| e.src == plan.meta.id && e.dst == spec.meta.id));
    assert!(edges.iter().any(|e| e.src == spec.meta.id && e.dst == plan.meta.id));
    assert!(!edges.iter().any(|e| e.src == plan.meta.id && e.dst == plan.meta.id), "不该有自环");

    // 删掉一篇 → 相关边随 sync 消失
    fs::remove_file(root.join(".quillbox/docs/接口规范.md")).unwrap();
    p.sync().unwrap();
    let idx = p.index().unwrap();
    assert!(idx.link_edges().unwrap().is_empty());
}

#[test]
fn i12_sync_keeps_id_when_identity_block_is_lost() {
    let root = tmpdir("lost-id");
    let p = Project::init(&root).unwrap();
    let f = root.join(".quillbox/scripts/hi.sh");
    fs::write(&f, "# 小脚本\necho hi\n").unwrap();
    p.sync().unwrap();
    let idx = p.index().unwrap();
    let before = idx.by_path(".quillbox/scripts/hi.sh").unwrap().unwrap();
    assert!(fs::read_to_string(&f).unwrap().contains("qb-meta:"));

    // 外部程序直接覆写整个文件：身份行丢失
    fs::write(&f, "# 小脚本（外部重写）\necho hello\n").unwrap();
    let rep = p.sync().unwrap();
    assert_eq!(rep.indexed, 1, "sync 不应因身份丢失而失败");

    let idx = p.index().unwrap();
    let after = idx.by_path(".quillbox/scripts/hi.sh").unwrap().unwrap();
    assert_eq!(after.meta.id, before.meta.id, "丢失身份块后应沿用原 id");
    assert!(fs::read_to_string(&f).unwrap().contains(&before.meta.id), "身份应被重新写回");
}

#[test]
fn i29_custom_kind_registry_flows_through_sync_and_search() {
    let root = tmpdir("custom-kind");
    let p = Project::init(&root).unwrap();
    // 注册自定义 kind：adr → base doc，TTL 30 天
    let mut cfg = p.config.clone();
    cfg.kinds.push(quillbox_core::config::KindDef {
        id: "adr".into(),
        label: "架构决策".into(),
        base: "doc".into(),
        ttl_days: Some(30),
    });
    cfg.save(&p.layout.config()).unwrap();
    let p = Project::open(&root).unwrap();

    fs::write(
        root.join(".quillbox/docs/0001-选型决策.md"),
        "---\nqb_kind: adr\nqb_status: active\n---\n\n# 选型决策\n\n决定采用 SQLite 作为索引存储。\n",
    )
    .unwrap();
    p.sync().unwrap();

    let idx = p.index().unwrap();
    let e = idx.by_path(".quillbox/docs/0001-选型决策.md").unwrap().unwrap();
    assert_eq!(e.meta.kind, Kind::Doc, "base 映射到内置 doc 行为");
    assert_eq!(e.meta.kind_name, "adr");
    assert_eq!(e.meta.kind_key(), "adr");
    assert_eq!(e.meta.ttl_days, Some(30), "注册表 TTL 覆盖 base 默认");
    assert_eq!(e.meta.status, Status::Active);

    // 索引列存原始 kind：可按自定义 kind 过滤
    let listed = idx
        .list(&quillbox_core::index::Filter {
            kind: Some("adr".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].meta.kind_name, "adr");

    // 检索命中且 hit.kind 为 adr
    let hits = idx.search_chunks("SQLite 索引存储", 5).unwrap();
    assert!(hits.iter().any(|h| h.kind == "adr"), "{hits:?}");

    // 再次 sync 幂等（已声明 kind，不刷新、不重置）
    let r = p.sync().unwrap();
    assert_eq!((r.injected, r.refreshed), (0, 0));

    // 文件里的 qb_kind 仍是 adr（未被改写成 doc）
    let text = fs::read_to_string(root.join(".quillbox/docs/0001-选型决策.md")).unwrap();
    assert!(text.contains("qb_kind: adr"), "{text}");
    assert!(text.contains("qb_ttl_days: 30"), "{text}");
}
