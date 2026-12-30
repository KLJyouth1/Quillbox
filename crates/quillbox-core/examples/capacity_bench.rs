//! 本地检索引擎并发容量基准（场景 3）。
//!
//! 用法：
//!   capacity_bench --db <quillbox.db> --threads 80 --per-thread 20 --queries-file queries.txt
//!                  [--writers 4 --writer-ops 200]
//! 输出单行 JSON：QPS、延迟分位、错误数；可选混合写（record_recall）测 WAL 写竞争。

use std::collections::HashMap;
use std::fs;
use std::sync::{Arc, Barrier};
use std::time::Instant;

use quillbox_core::index::Index;

fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = (((sorted.len() - 1) as f64) * p / 100.0).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn path_bytes(p: &std::path::Path) -> u64 {
    let md = match fs::metadata(p) {
        Ok(m) => m,
        Err(_) => return 0,
    };
    if md.is_file() {
        return md.len();
    }
    let mut total = 0u64;
    if let Ok(rd) = fs::read_dir(p) {
        for e in rd.flatten() {
            total += path_bytes(&e.path());
        }
    }
    total
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut map: HashMap<String, String> = HashMap::new();
    let mut i = 1;
    while i + 1 < args.len() {
        map.insert(args[i].trim_start_matches("--").to_string(), args[i + 1].clone());
        i += 2;
    }
    let db = map.get("db").cloned().expect("--db required");
    let threads: usize = map.get("threads").and_then(|s| s.parse().ok()).unwrap_or(80);
    let per_thread: usize = map.get("per-thread").and_then(|s| s.parse().ok()).unwrap_or(20);
    let writers: usize = map.get("writers").and_then(|s| s.parse().ok()).unwrap_or(0);
    let writer_ops: usize = map.get("writer-ops").and_then(|s| s.parse().ok()).unwrap_or(100);
    let queries: Vec<String> = map
        .get("queries-file")
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|s| s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
        .unwrap_or_else(|| vec!["考试".into(), "教师".into(), "学生".into(), "课程".into()]);
    let queries = Arc::new(queries);
    let db = Arc::new(db);

    // 先在主线程取一些文件 ID 供写线程使用
    let file_ids: Arc<Vec<String>> = Arc::new(
        Index::open(std::path::Path::new(db.as_str()))
            .and_then(|idx| idx.all())
            .map(|v| v.into_iter().map(|e| e.meta.id).collect())
            .unwrap_or_default(),
    );

    let barrier = Arc::new(Barrier::new(threads + writers + 1));
    let mut handles = Vec::new();
    let mut lats_all: Vec<(usize, usize, Vec<f64>, usize, usize)> = Vec::new();

    for t in 0..threads {
        let db = db.clone();
        let queries = queries.clone();
        let barrier = barrier.clone();
        handles.push(std::thread::spawn(move || {
            let mut lats: Vec<f64> = Vec::with_capacity(per_thread);
            let mut errors = 0usize;
            let mut nonempty = 0usize;
            let idx = match Index::open(std::path::Path::new(db.as_str())) {
                Ok(idx) => {
                    barrier.wait();
                    idx
                }
                Err(_) => {
                    barrier.wait();
                    return (t, per_thread, vec![0.0; per_thread], per_thread, 0);
                }
            };
            for k in 0..per_thread {
                let q = &queries[(t * per_thread + k) % queries.len()];
                let t0 = Instant::now();
                match idx.search_chunks(q, 8) {
                    Ok(hits) => {
                        if !hits.is_empty() {
                            nonempty += 1;
                        }
                    }
                    Err(_) => errors += 1,
                }
                lats.push(t0.elapsed().as_secs_f64() * 1000.0);
            }
            (t, per_thread, lats, errors, nonempty)
        }));
    }
    let mut writer_handles = Vec::new();
    for w in 0..writers {
        let db = db.clone();
        let file_ids = file_ids.clone();
        let barrier = barrier.clone();
        writer_handles.push(std::thread::spawn(move || {
            let mut ok = 0usize;
            let mut errs = 0usize;
            let idx = match Index::open(std::path::Path::new(db.as_str())) {
                Ok(idx) => {
                    barrier.wait();
                    idx
                }
                Err(_) => {
                    barrier.wait();
                    return (w, 0usize, writer_ops, 0.0);
                }
            };
            let t0 = Instant::now();
            for k in 0..writer_ops {
                if file_ids.is_empty() {
                    break;
                }
                let a = &file_ids[(w * 37 + k * 7) % file_ids.len()];
                let b = &file_ids[(w * 13 + k * 3 + 1) % file_ids.len()];
                match idx.record_recall(&[a.clone(), b.clone()]) {
                    Ok(_) => ok += 1,
                    Err(_) => errs += 1,
                }
            }
            (w, ok, errs, t0.elapsed().as_secs_f64() * 1000.0)
        }));
    }

    barrier.wait();
    let t_start = Instant::now();
    let mut total_lat: Vec<f64> = Vec::with_capacity(threads * per_thread);
    let mut errors = 0usize;
    let mut nonempty = 0usize;
    for h in handles {
        let (_, _, lats, errs, ne) = h.join().unwrap();
        total_lat.extend(lats);
        errors += errs;
        nonempty += ne;
    }
    let elapsed_ms = t_start.elapsed().as_secs_f64() * 1000.0;
    let mut w_ok = 0usize;
    let mut w_err = 0usize;
    let mut w_ms = 0.0f64;
    for h in writer_handles {
        let (_, ok, e, ms) = h.join().unwrap();
        w_ok += ok;
        w_err += e;
        w_ms = w_ms.max(ms);
    }
    drop(lats_all.drain(..));
    total_lat.sort_by(|a, b| a.total_cmp(b));
    let n = total_lat.len();
    let total_queries = n;
    let out = serde_json::json!({
        "db": db.as_str(),
        "db_bytes": path_bytes(std::path::Path::new(db.as_str())),
        "threads": threads,
        "per_thread": per_thread,
        "total_queries": total_queries,
        "elapsed_ms": (elapsed_ms * 10.0).round() / 10.0,
        "qps": ((total_queries as f64) / (elapsed_ms / 1000.0)).round(),
        "p50_ms": (pct(&total_lat, 50.0) * 100.0).round() / 100.0,
        "p95_ms": (pct(&total_lat, 95.0) * 100.0).round() / 100.0,
        "p99_ms": (pct(&total_lat, 99.0) * 100.0).round() / 100.0,
        "max_ms": (total_lat.last().copied().unwrap_or(0.0) * 100.0).round() / 100.0,
        "errors": errors,
        "hits_nonempty": nonempty,
        "writers": writers,
        "writer_ops_total": w_ok + w_err,
        "writer_ok": w_ok,
        "writer_errors": w_err,
        "writer_elapsed_ms": (w_ms * 10.0).round() / 10.0,
        "writer_qps": if w_ms > 0.0 { ((w_ok as f64) / (w_ms / 1000.0)).round() } else { 0.0 },
    });
    println!("{}", out);
}
