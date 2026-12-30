//! 复杂长线集成测试（T1–T4, T7）：多年生命周期、多项目互操作、多智能体交接/审批、企业治理/损坏自愈、新引擎并发与持久化。

use std::fs;
use std::path::PathBuf;

use quillbox_core::model::Status;
use quillbox_core::{
    bundle, global, handoff, lifecycle, lint, privacy, proposals, trash, Project,
};

fn temp_project(name: &str) -> (PathBuf, Project) {
    let root = std::env::temp_dir().join(format!("qb-long-{name}-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&root).unwrap();
    let p = Project::init(&root).unwrap();
    (root, p)
}

#[test]
fn t1_long_horizon_lifecycle_supersede_as_of_and_trash_restore() {
    let (root, p0) = temp_project("t1");
    // 将 stale→gc 等待天数调为 0，便于同一测试内验证「到期标记→提案→清理→恢复」全链路
    let cfg_path = root.join(".quillbox/config.toml");
    let cfg = fs::read_to_string(&cfg_path).unwrap().replace("stale_gc_days = 7", "stale_gc_days = 0");
    fs::write(&cfg_path, cfg).unwrap();
    let p = Project::open(&root).unwrap();
    drop(p0);
    fs::write(
        root.join(".quillbox/cards/缓存治理.md"),
        "---\nqb_kind: card\nqb_status: active\nqb_created: 2024-01-10T00:00:00Z\nqb_updated: 2024-01-10T00:00:00Z\nqb_task: 缓存治理\n---\n\n# 缓存治理\n\n## 结论\n\n- TTL 加 5% 抖动（证据：方案.md）\n",
    )
    .unwrap();
    fs::write(
        root.join(".quillbox/cards/缓存治理v2.md"),
        "---\nqb_kind: card\nqb_status: active\nqb_created: 2025-02-01T00:00:00Z\nqb_updated: 2025-02-01T00:00:00Z\nqb_task: 缓存治理\nqb_supersedes: 缓存治理.md\n---\n\n# 缓存治理\n\n## 结论\n\n- TTL 加 20% 抖动并预热（证据：方案.md）\n",
    )
    .unwrap();
    fs::write(
        root.join(".quillbox/docs/方案.md"),
        "# 方案\n\n缓存方案正文：TTL 随机抖动与预热，避免雪崩。\n",
    )
    .unwrap();
    fs::write(
        root.join(".quillbox/docs/旧排查报告.md"),
        "---\nqb_kind: report\nqb_ttl_days: 3\nqb_created: 2024-01-01T00:00:00Z\nqb_updated: 2024-01-01T00:00:00Z\n---\n\n# 旧排查报告\n\n一份很久以前的临时排查报告，记录 TTL 抖动试验过程与结论。\n",
    )
    .unwrap();
    p.sync().unwrap();
    let idx = p.index().unwrap();

    // 1) 默认检索排除被替代旧卡
    let hits = idx.search_chunks("抖动", 10).unwrap();
    assert!(hits.iter().any(|h| h.rel_path.contains("缓存治理v2.md")), "{hits:?}");
    assert!(
        hits.iter().all(|h| h.rel_path != ".quillbox/cards/缓存治理.md"),
        "旧卡不应默认召回: {hits:?}"
    );

    // 2) 双时态：2024 年只见旧卡、不见 2025 新卡
    let old = idx.search_chunks_as_of("抖动", 10, "2024-06-01T23:59:59Z").unwrap();
    assert!(old.iter().any(|h| h.rel_path == ".quillbox/cards/缓存治理.md"), "{old:?}");
    assert!(old.iter().all(|h| !h.rel_path.contains("v2")), "{old:?}");

    // 3) 到期只标记不删除
    let tick = lifecycle::tick(&p, &idx).unwrap();
    assert!(tick.marked.iter().any(|m| m.contains("旧排查报告")), "{:?}", tick.marked);
    let idx = p.index().unwrap();
    let stale = idx.by_path(".quillbox/docs/旧排查报告.md").unwrap().unwrap();
    assert_eq!(stale.meta.status, Status::Stale);
    assert!(root.join(".quillbox/docs/旧排查报告.md").exists());

    // 4) 清理预演不动文件；登记提案→人批准后才进回收站
    let dry = lifecycle::gc(&p, &idx, true, false).unwrap();
    assert!(dry.dry_run);
    assert!(dry.trashed.iter().any(|r| r.contains("旧排查报告")), "{:?}", dry.trashed);
    assert!(root.join(".quillbox/docs/旧排查报告.md").exists());
    let (pr, prev) = proposals::create(&p, &idx, "gc", "", "到期报告清理").unwrap();
    assert!(prev.contains("将清理 1 个"), "{prev}");
    let done = proposals::approve(&p, &idx, &pr.id, "human").unwrap();
    assert_eq!(done.status, "approved");
    assert!(!root.join(".quillbox/docs/旧排查报告.md").exists());

    // 5) 回收站可恢复
    let items = trash::list(&p).unwrap();
    let it = items
        .iter()
        .find(|t| t.rel_path.contains("旧排查报告"))
        .expect("回收站应有旧报告");
    let back = trash::restore(&p, &it.id, false).unwrap();
    assert!(p.abs(&back).exists(), "恢复后应存在：{back}");
}

#[test]
fn t2_multi_project_promote_and_bundle_roundtrip() {
    let (r1, p1) = temp_project("t2a");
    let (_r2, p2) = temp_project("t2b");
    fs::write(
        r1.join(".quillbox/docs/共享规范.md"),
        "# 共享规范\n\n跨项目共享规范关键词：日志必须带请求编号并保留三十天。\n",
    )
    .unwrap();
    fs::write(
        r1.join(".quillbox/cards/共享结论.md"),
        "---\nqb_kind: card\nqb_status: active\nqb_task: 共享治理\n---\n\n# 共享结论\n\n## 结论\n\n- 日志保留三十天（证据：共享规范.md）\n",
    )
    .unwrap();
    p1.sync().unwrap();
    let idx1 = p1.index().unwrap();

    // 跨项目 promote：保留内容、分配新 id、目标项目可检索
    let item = global::promote(&p1, &idx1, ".quillbox/docs/共享规范.md", &p2, false).unwrap();
    assert!(item.created, "首次 promote 应新建");
    let idx2 = p2.index().unwrap();
    let src = idx1.by_path(".quillbox/docs/共享规范.md").unwrap().unwrap();
    let dst = idx2.by_path(".quillbox/docs/共享规范.md").unwrap().unwrap();
    assert_ne!(src.meta.id, dst.meta.id, "跨项目必须分配新 id");
    assert!(idx2
        .search_chunks("共享规范关键词", 5)
        .unwrap()
        .iter()
        .any(|h| h.rel_path.contains("共享规范")));

    // 知识包导出 → 导入第三个项目
    let bundle_path = r1.join("share.qbpkg");
    let rep = bundle::export(&p2, &idx2, &bundle::ExportOptions::default(), &bundle_path).unwrap();
    assert!(rep.files >= 1);
    let (_r3, p3) = temp_project("t2c");
    let imp = bundle::import(&p3, &bundle_path, false, false).unwrap();
    assert!(!imp.imported.is_empty(), "{:?}", imp);
    let idx3 = p3.index().unwrap();
    assert!(idx3
        .search_chunks("共享规范关键词", 5)
        .unwrap()
        .iter()
        .any(|h| h.rel_path.contains("共享规范")));
}

#[test]
fn t3_sessions_handoff_gates_and_audit_trail() {
    let (root, p) = temp_project("t3");
    fs::write(
        root.join(".quillbox/docs/交接说明.md"),
        "# 交接说明\n\n当前目标：完成缓存治理方案评审；下一步补压测数据，周三前给结论。\n",
    )
    .unwrap();
    fs::write(
        root.join(".quillbox/cards/结论卡.md"),
        "---\nqb_kind: card\nqb_status: active\nqb_task: 缓存治理\n---\n\n# 结论卡\n\n## 结论\n\n- TTL 抖动有效（证据：交接说明.md）\n",
    )
    .unwrap();
    fs::write(
        root.join("新增草稿.md"),
        "# 新增草稿\n\n这是本轮会话在根目录留下的游离文档，需要收编。\n",
    )
    .unwrap();
    p.sync().unwrap();
    let idx = p.index().unwrap();

    // 交接包：现状/未决风险/下一步 + 游离产物与知识卡
    let pack = handoff::build(&p, &idx, 7).unwrap();
    assert!(pack.text.contains("## 未决风险"));
    assert!(pack.text.contains("游离产物"));
    assert!(pack.text.contains("结论卡") || pack.text.contains("被引用最多"));
    assert!(!pack.ok, "根目录有游离产物时门禁不应通过");

    // 提案→拒绝：不产生副作用；已拒绝不能再批准
    let (pr, prev) = proposals::create(&p, &idx, "adopt_all", "", "收编根目录草稿").unwrap();
    assert!(prev.contains("1 个游离产物"), "{prev}");
    assert!(root.join("新增草稿.md").exists(), "创建提案不应移动文件");
    let rej = proposals::reject(&idx, &pr.id, "human", "先不收编").unwrap();
    assert_eq!(rej.status, "rejected");
    assert!(root.join("新增草稿.md").exists());
    assert!(proposals::approve(&p, &idx, &pr.id, "human").is_err());

    // 提案→批准：cache_clean
    let (pr2, _) = proposals::create(&p, &idx, "cache_clean", "", "清理缓存").unwrap();
    let ok = proposals::approve(&p, &idx, &pr2.id, "human").unwrap();
    assert_eq!(ok.status, "approved");

    // 审计事件包含 proposed / rejected / approved
    let ev = idx.events(None, 50).unwrap();
    let actions: Vec<&str> = ev.iter().map(|e| e.action.as_str()).collect();
    for a in ["proposed", "rejected", "approved"] {
        assert!(actions.contains(&a), "缺少审计动作 {a}: {actions:?}");
    }
    // lint 可运行且检出 orphan/游离相关之外的已知问题不崩溃
    let rep = lint::lint(&p, &idx).unwrap();
    assert!(rep.checked >= 2);
}

#[test]
fn t4_redacted_share_and_index_self_heal() {
    let (root, p) = temp_project("t4");
    fs::write(
        root.join(".quillbox/docs/接口说明.md"),
        "# 接口说明\n\n调试凭据：API_KEY=sk-proj-abcdefghijklmnop1234\n联系人 alice@example.com 手机 13812345678。\n",
    )
    .unwrap();
    fs::write(
        root.join(".quillbox/docs/设计说明.md"),
        "# 设计说明\n\n缓存设计采用两级缓存与随机抖动，保证高可用与一致性。\n",
    )
    .unwrap();
    p.sync().unwrap();
    let idx = p.index().unwrap();

    // 密钥/PII 检测与脱敏
    let raw = fs::read_to_string(root.join(".quillbox/docs/接口说明.md")).unwrap();
    assert!(!privacy::scan_secrets(&raw).is_empty());
    assert!(!privacy::scan_pii(&raw).is_empty());
    let red = privacy::redact(&raw).unwrap();
    assert!(!red.contains("sk-proj-"));
    assert!(!red.contains("alice@example.com"));
    assert!(!red.contains("13812345678"));

    // 共享到另一项目时 --redact：目标副本不含凭据与 PII
    let (_r2, p2) = temp_project("t4dst");
    let item = global::promote(&p, &idx, ".quillbox/docs/接口说明.md", &p2, true).unwrap();
    let shared = fs::read_to_string(p2.abs(&item.to)).unwrap();
    assert!(!shared.contains("sk-proj-"), "共享副本不应含密钥");
    assert!(!shared.contains("13812345678"), "共享副本不应含手机号");

    // 索引目录丢失/损坏 → Project::index() 自动从磁盘重建，检索与 chunk_hash 稳定
    let h1 = idx.search_chunks("随机抖动", 5).unwrap().remove(0);
    drop(idx);
    let idx_dir = p.layout.db();
    fs::remove_dir_all(&idx_dir).unwrap();
    let idx = p.index().unwrap();
    assert!(idx.manifest_status().unwrap().ok, "自动重建后应写入清单");
    let h2 = idx.search_chunks("随机抖动", 5).unwrap().remove(0);
    assert!(h2.rel_path.contains("设计说明"));
    assert_eq!(h1.chunk_hash, h2.chunk_hash, "内容寻址块 ID 跨重建稳定");
}

#[test]
fn t7_engine_concurrent_readers_and_restart_persistence() {
    let (root, p) = temp_project("t7");
    fs::write(
        root.join(".quillbox/docs/并发检索.md"),
        "# 并发检索\n\n本地 Tantivy 引擎支持多线程并发读取，BM25 相关性排序与延迟提交。\n",
    )
    .unwrap();
    p.sync().unwrap();

    // 8 线程并发检索（共享进程内 Engine，mmap 无锁读）
    let mut handles = Vec::new();
    for _ in 0..8 {
        let root2 = root.clone();
        handles.push(std::thread::spawn(move || {
            let p2 = Project::open(&root2).unwrap();
            let idx = p2.index().unwrap();
            for _ in 0..10 {
                let hits = idx.search_chunks("并发检索", 5).unwrap();
                assert!(hits.iter().any(|h| h.rel_path.contains("并发检索")));
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }

    // 持久化：写入已提交 → 丢弃内存实例（弱引用注册表随之失效）→ 重新打开仍可检索
    {
        let idx = p.index().unwrap();
        assert!(idx
            .search_chunks("BM25", 5)
            .unwrap()
            .iter()
            .any(|h| h.rel_path.contains("并发检索")));
    }
    let p_reopen = Project::open(&root).unwrap();
    let idx_reopen = p_reopen.index().unwrap();
    assert!(
        idx_reopen
            .search_chunks("并发检索", 5)
            .unwrap()
            .iter()
            .any(|h| h.rel_path.contains("并发检索")),
        "重新打开索引后数据应可检索"
    );
    assert!(idx_reopen.manifest_status().unwrap().ok);
}
