//! 体检（lint）：断链、重复内容、过期未处理、孤立页、缺失 TTL、长期未动的草稿。
//!
//! 只读，不修改任何文件。问题按严重程度排序：`error` > `warn` > `info`。
//! 断链检查会跳过代码块、行内代码与 URL 里的文件名，避免误报。

use std::collections::HashSet;

use serde::Serialize;

use crate::error::Result;
use crate::index::{age_days, is_cjk, Index};
use crate::meta_io;
use crate::model::{Kind, Status};
use crate::project::Project;

/// 近重复判定的 token 集合 Jaccard 阈值（低于此视为不同文档）
const NEAR_DUP_JACCARD: f64 = 0.65;
/// 太短的正文不参与近重复判定，避免误报
const NEAR_DUP_MIN_TOKENS: usize = 12;
/// 极性冲突：否定标记（中英，多词英文按小写匹配）
const NEGATION_MARKERS: &[&str] = &[
    "不要", "不能", "不可以", "不可", "不得", "禁止", "避免", "绝不", "切勿", "严禁", "不再",
    "不用", "无需", "勿", "never", "do not", "don't", "avoid", "no longer", "must not",
    "should not", "not recommended",
];
/// 计算 topic 重叠时剔除的极性/情态词（单字与高频二元组）
const POLARITY_TOKENS: &[&str] = &[
    "不", "要", "不要", "必", "须", "必须", "别", "勿", "非", "没", "无", "禁", "禁止", "止",
    "避", "免", "避免", "绝不", "切勿", "严禁", "不可", "不能", "不得", "不再", "不用", "无需",
    "应", "应该", "可", "可以", "需", "需要",
];
/// 极性冲突的 topic 重叠阈值（借 Marguerite memory/polarity.rs TOPIC_OVERLAP_MIN=0.6）
const POLARITY_TOPIC_OVERLAP: f64 = 0.6;
/// 对称平衡系数：共享 topic 词 / max(|A|,|B|) ≥ 该值才判冲突（防止短文档被长文档包含而误报）
const POLARITY_TOPIC_BALANCE: f64 = 0.3;
/// 去噪：正文 trim 后短于该字符数视为过短（借 Marguerite kb/denoiser.rs）
const NOISE_MIN_CHARS: usize = 20;
/// 去噪：英文高频停用词表（仅用于“信息量过低”判定）
const NOISE_STOP_WORDS: &[&str] = &[
    "the", "a", "an", "and", "or", "of", "to", "in", "on", "for", "is", "are", "was", "were",
    "be", "with", "by", "at", "from", "as", "it", "this", "that", "i", "you", "we", "they",
    "he", "she", "but", "not", "have", "has", "had", "do", "does", "did", "will", "would",
    "can", "could",
];

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LintIssue {
    /// 规则名：broken-link | duplicate | expired | orphan | missing-ttl | stale-draft
    pub rule: String,
    /// error | warn | info
    pub severity: String,
    pub rel_path: String,
    /// 1-based 行号（仅断链有）
    pub line: Option<u32>,
    pub message: String,
    pub hint: String,
    /// on_fail = fix 时给出的修复建议（其余情况省略）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct LintReport {
    pub checked: usize,
    pub issues: Vec<LintIssue>,
}

pub fn lint(p: &Project, idx: &Index) -> Result<LintReport> {
    // 路径排除（导入的只读语料等）在入口先过滤，避免对语料做近重复 O(n²) 等重计算
    let early_excludes: Vec<String> = p
        .config
        .lint
        .exclude_paths
        .iter()
        .map(|s| s.trim().replace('\\', "/"))
        .filter(|s| !s.is_empty())
        .collect();
    let all_entries = idx.all()?;
    // 链接合法性以「全量受管文件」为准：被 exclude_paths 排除的只读语料虽然不体检，
    // 但仍是被引用目标（卡片/文档提到 corpus 里的文件名不应误报断链）。
    let all_names: Vec<String> = all_entries
        .iter()
        .map(|e| base_name(&e.rel_path).to_string())
        .collect();
    let entries: Vec<crate::model::Entry> = all_entries
        .into_iter()
        .filter(|e| {
            let rel = e.rel_path.replace('\\', "/");
            !early_excludes.iter().any(|x| rel.contains(x.as_str()))
        })
        .collect();
    let mut issues: Vec<LintIssue> = Vec::new();

    let mut names: HashSet<String> = HashSet::new();
    for n in &all_names {
        names.insert(n.clone());
    }

    // 预读正文：断链 / 密钥 / 近重复共用（读不了的跳过）
    let bodies: Vec<Option<String>> = entries
        .iter()
        .map(|e| meta_io::load(&p.abs(&e.rel_path)).ok().map(|l| l.body))
        .collect();

    // 1) 断链：正文提到 xxx.md，但既不是受管文件名，也不存在于磁盘
    for (ei, e) in entries.iter().enumerate() {
        if e.meta.status == Status::Archived {
            continue;
        }
        let Some(body) = bodies[ei].as_deref() else {
            continue;
        };
        let mut in_fence = false;
        for (i, line) in body.lines().enumerate() {
            let t = line.trim_start();
            if t.starts_with("```") || t.starts_with("~~~") {
                in_fence = !in_fence;
                continue;
            }
            if in_fence {
                continue;
            }
            for token in md_refs(&strip_inline_code(line)) {
                if names.contains(&token) || exists_on_disk(p, &e.rel_path, &token) {
                    continue;
                }
                issues.push(LintIssue {
                    rule: "broken-link".into(),
                    severity: "warn".into(),
                    rel_path: e.rel_path.clone(),
                    line: Some((i + 1) as u32),
                    message: format!("提到了不存在的文档：{token}"),
                    hint: "改成实际存在的文件名，或删掉这处引用".into(),
                    fix: None,
                });
            }
        }
    }

    // 1b) 密钥 / 凭据泄漏扫描（只告警，不改写；借 Marguerite kb/privacy.rs 的探测面）
    for (ei, e) in entries.iter().enumerate() {
        if e.meta.status == Status::Archived {
            continue;
        }
        let Some(body) = bodies[ei].as_deref() else {
            continue;
        };
        for hit in crate::privacy::scan_secrets(body) {
            issues.push(LintIssue {
                rule: "secret-leak".into(),
                severity: "warn".into(),
                rel_path: e.rel_path.clone(),
                line: Some(hit.line as u32),
                message: format!("疑似凭据/密钥（{}）", hit.kind),
                hint: "删掉或替换为占位符；若已提交请轮换该凭据，并检查全局库与知识包导出".into(),
                fix: None,
            });
        }
    }

    // 1c) 个人信息（邮箱 / IPv4 / 手机号）：只告警
    for (ei, e) in entries.iter().enumerate() {
        if e.meta.status == Status::Archived {
            continue;
        }
        let Some(body) = bodies[ei].as_deref() else {
            continue;
        };
        for hit in crate::privacy::scan_pii(body) {
            issues.push(LintIssue {
                rule: "pii-leak".into(),
                severity: "warn".into(),
                rel_path: e.rel_path.clone(),
                line: Some(hit.line as u32),
                message: format!("疑似个人信息（{}）", hit.kind),
                hint: "确认是否必要；对外共享前用 qb promote --redact 脱敏或手工替换为占位符".into(),
                fix: None,
            });
        }
    }

    // 1d) 去噪：过短 / 标点噪声 / 英文停用词占比过高（借 Marguerite kb/denoiser.rs 阈值）
    for (ei, e) in entries.iter().enumerate() {
        if e.meta.status == Status::Archived {
            continue;
        }
        let Some(body) = bodies[ei].as_deref() else {
            continue;
        };
        let trimmed = body.trim();
        let chars_n = trimmed.chars().count();
        if chars_n > 0 && chars_n < NOISE_MIN_CHARS {
            issues.push(LintIssue {
                rule: "low-information".into(),
                severity: "info".into(),
                rel_path: e.rel_path.clone(),
                line: None,
                message: format!("内容过短（{chars_n} 字符 < {NOISE_MIN_CHARS}）"),
                hint: "补充有效说明，或归档 / 移入回收站".into(),
                fix: None,
            });
            continue;
        }
        if chars_n >= NOISE_MIN_CHARS {
            let (mut alnum, mut punct) = (0usize, 0usize);
            for ch in trimmed.chars() {
                if ch.is_whitespace() {
                    continue;
                }
                if ch.is_alphanumeric() || crate::index::is_cjk(ch) {
                    alnum += 1;
                } else {
                    punct += 1;
                }
            }
            let total = alnum + punct;
            if total >= NOISE_MIN_CHARS && (alnum == 0 || punct as f64 / total as f64 > 0.5) {
                issues.push(LintIssue {
                    rule: "low-information".into(),
                    severity: "info".into(),
                    rel_path: e.rel_path.clone(),
                    line: None,
                    message: format!("标点占比过高（{punct}/{total}），疑似噪声"),
                    hint: "补充有效正文，或归档 / 移入回收站".into(),
                    fix: None,
                });
                continue;
            }
            let words: Vec<String> = trimmed
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(|w| w.to_ascii_lowercase())
                .filter(|w| !w.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-' || c == '_'))
                .collect();
            if words.len() >= 20 {
                let stop = words
                    .iter()
                    .filter(|w| NOISE_STOP_WORDS.contains(&w.as_str()))
                    .count();
                if stop as f64 / words.len() as f64 > 0.85 {
                    issues.push(LintIssue {
                        rule: "low-information".into(),
                        severity: "info".into(),
                        rel_path: e.rel_path.clone(),
                        line: None,
                        message: "信息量过低（高频停用词占比 > 85%）".into(),
                        hint: "补充实质内容，或归档 / 移入回收站".into(),
                        fix: None,
                    });
                }
            }
        }
    }

    // 2) 重复内容
    for g in idx.duplicates()? {
        if g.paths.len() < 2 {
            continue;
        }
        issues.push(LintIssue {
            rule: "duplicate".into(),
            severity: "warn".into(),
            rel_path: g.paths[0].clone(),
            line: None,
            message: format!(
                "{} 个文件正文完全相同：{}（重复占用 {} 字节）",
                g.paths.len(),
                g.paths.join("、"),
                g.bytes
            ),
            hint: "保留一份，其余归档或移入回收站".into(),
            fix: None,
        });
    }

    // 2a) 索引漂移：索引记录与磁盘 size 不一致 / 文件已消失（借 Marguerite kb/integrity.rs audit_sources）
    for e in &entries {
        let path = p.abs(&e.rel_path);
        match std::fs::metadata(&path) {
            Ok(m) if m.len() != e.size => issues.push(LintIssue {
                rule: "stale-index".into(),
                severity: "warn".into(),
                rel_path: e.rel_path.clone(),
                line: None,
                message: format!("索引与磁盘不一致（索引 {} B / 磁盘 {} B）", e.size, m.len()),
                hint: "运行 qb reindex 同步索引".into(),
                fix: None,
            }),
            Err(_) => issues.push(LintIssue {
                rule: "stale-index".into(),
                severity: "warn".into(),
                rel_path: e.rel_path.clone(),
                line: None,
                message: "索引里有记录但磁盘上文件已不存在".into(),
                hint: "运行 qb reindex 清理失效条目".into(),
                fix: None,
            }),
            _ => {}
        }
    }

    // 2b) 近重复 & 极性冲突（共用 token 集合；借 Marguerite kb/denoiser.rs、kb/integrity.rs 与 memory/polarity.rs）
    {
        let sets: Vec<(usize, HashSet<String>)> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.meta.status != Status::Archived)
            .filter_map(|(i, _)| {
                let body = bodies[i].as_deref()?;
                let set: HashSet<String> = crate::index::index_tokens(body)
                    .split_whitespace()
                    .map(|s| s.to_string())
                    .collect();
                if set.len() >= NEAR_DUP_MIN_TOKENS {
                    Some((i, set))
                } else {
                    None
                }
            })
            .collect();
        let negated: Vec<bool> = entries
            .iter()
            .enumerate()
            .map(|(i, _)| bodies[i].as_deref().map(is_negated_body).unwrap_or(false))
            .collect();
        // 预计算 topic 词集（去掉极性/情态词）并缓存大小：把 O(n²) 中的重复分配与过滤移出内层循环
        let topic_sets: Vec<Vec<&String>> = sets
            .iter()
            .map(|(_, s)| s.iter().filter(|t| !POLARITY_TOKENS.contains(&t.as_str())).collect())
            .collect();
        for a in 0..sets.len() {
            for b in (a + 1)..sets.len() {
                let (ia, sa) = &sets[a];
                let (ib, sb) = &sets[b];
                let ea = &entries[*ia];
                let eb = &entries[*ib];
                if ea.meta.hash == eb.meta.hash {
                    continue; // 完全重复由 duplicate 规则负责
                }
                // 极性冲突：一方含否定标记另一方没有，且去掉极性词后的 topic 重叠 ≥ 0.6
                if negated[*ia] != negated[*ib] {
                    let ta = &topic_sets[a];
                    let tb = &topic_sets[b];
                    if !ta.is_empty() && !tb.is_empty() {
                        let min_len = ta.len().min(tb.len());
                        let need = (POLARITY_TOPIC_OVERLAP * min_len as f64).ceil() as usize;
                        let (sm, lg) = if ta.len() <= tb.len() { (ta, tb) } else { (tb, ta) };
                        let lg_set: HashSet<&str> = lg.iter().map(|x| x.as_str()).collect();
                        let mut inter = 0usize;
                        for t in sm {
                            if lg_set.contains(t.as_str()) {
                                inter += 1;
                            }
                        }
                        let max_len = ta.len().max(tb.len());
                        let balanced = inter as f64 / max_len as f64 >= POLARITY_TOPIC_BALANCE;
                        if inter >= need && balanced {
                            let ov = inter as f64 / min_len as f64;
                            if ov >= POLARITY_TOPIC_OVERLAP {
                                issues.push(LintIssue {
                                    rule: "polarity-conflict".into(),
                                    severity: "warn".into(),
                                    rel_path: ea.rel_path.clone(),
                                    line: None,
                                    message: format!(
                                        "与 {} 的话题高度重叠但一方含否定表述，可能结论相反",
                                        eb.rel_path
                                    ),
                                    hint: "确认是否为新旧决策；若是更正，用知识卡 supersede 或更新旧文档，避免两份矛盾结论并存".into(),
                                    fix: None,
                                });
                                continue;
                            }
                        }
                    }
                }
                // 尺寸剪枝：Jaccard ≤ min(|A|,|B|)/max(|A|,|B|)，小于阈值不可能近重复
                let (la, lb) = (sa.len(), sb.len());
                let (small, large) = if la <= lb { (la, lb) } else { (lb, la) };
                if (small as f64) / (large as f64) < NEAR_DUP_JACCARD {
                    continue;
                }
                let inter = sa.intersection(sb).count();
                if inter == 0 {
                    continue;
                }
                let union = la + lb - inter;
                let j = inter as f64 / union as f64;
                if j >= NEAR_DUP_JACCARD {
                    issues.push(LintIssue {
                        rule: "near-duplicate".into(),
                        severity: "warn".into(),
                        rel_path: ea.rel_path.clone(),
                        line: None,
                        message: format!("与 {} 内容高度相似（Jaccard {:.2}）", eb.rel_path, j),
                        hint: "保留一份；若是新旧两版，用知识卡 supersede 或归档旧版".into(),
                        fix: None,
                    });
                }
            }
        }
    }

    // 3) 过期未处理 / 可以清理    // 3) 过期未处理 / 可以清理
    let wait = p.config.policy.stale_gc_days;
    for e in &entries {
        let Some(d) = e.days_left else { continue };
        if d < 0 && matches!(e.meta.status, Status::Draft | Status::Active) {
            issues.push(LintIssue {
                rule: "expired".into(),
                severity: "warn".into(),
                rel_path: e.rel_path.clone(),
                line: None,
                message: format!("已超期 {} 天，但仍处于 {} 状态", -d, e.meta.status.as_str()),
                hint: "运行 qb tick 标记为过期；若还需要就设为 active 或调大 qb_ttl_days".into(),
                fix: None,
            });
        } else if e.meta.status == Status::Stale {
            let age = age_days(&e.meta.updated);
            if age >= wait {
                issues.push(LintIssue {
                    rule: "expired".into(),
                    severity: "info".into(),
                    rel_path: e.rel_path.clone(),
                    line: None,
                    message: format!("已过期 {age} 天，满足清理条件"),
                    hint: "qb gc 预演确认后执行（移入回收站，可恢复）".into(),
                    fix: None,
                });
            }
        }
    }

    // 4) 孤立页：没被任何文档 / AGENTS.md 引用，也没有任何引用边
    let mut connected: HashSet<String> = HashSet::new();
    for l in idx.link_edges()? {
        connected.insert(l.src);
        connected.insert(l.dst);
    }
    for e in &entries {
        if matches!(e.meta.status, Status::Archived | Status::Stale) {
            continue;
        }
        if e.refs == 0 && !connected.contains(&e.meta.id) {
            issues.push(LintIssue {
                rule: "orphan".into(),
                severity: "info".into(),
                rel_path: e.rel_path.clone(),
                line: None,
                message: "没有任何文档或 AGENTS.md 引用它".into(),
                hint: "在相关文档里链接它，或归档".into(),
                fix: None,
            });
        }
    }

    // 5) 知识卡：qb_supersedes 必须指向存在的另一张卡
    for e in &entries {
        if e.meta.kind != Kind::Card || e.meta.supersedes.trim().is_empty() {
            continue;
        }
        let t = e.meta.supersedes.trim();
        let hit = entries.iter().find(|c| {
            c.meta.id == t || c.rel_path == t || base_name(&c.rel_path) == t || c.title == t
        });
        match hit {
            None => issues.push(LintIssue {
                rule: "broken-supersede".into(),
                severity: "warn".into(),
                rel_path: e.rel_path.clone(),
                line: None,
                message: format!("qb_supersedes 指向不存在的卡片：{t}"),
                hint: "改成旧卡的 id、相对路径或文件名".into(),
                fix: None,
            }),
            Some(c) if c.meta.kind != Kind::Card => issues.push(LintIssue {
                rule: "broken-supersede".into(),
                severity: "warn".into(),
                rel_path: e.rel_path.clone(),
                line: None,
                message: format!("qb_supersedes 指向的不是知识卡：{}", c.rel_path),
                hint: "supersedes 只能指向另一张知识卡".into(),
                fix: None,
            }),
            _ => {}
        }
    }

    // 6) 知识卡「结论」小节：每条列表项都要有证据（写出存在的证据文档文件名）
    for e in &entries {
        if e.meta.kind != Kind::Card
            || matches!(e.meta.status, Status::Archived | Status::Superseded)
        {
            continue;
        }
        let Ok(loaded) = meta_io::load(&p.abs(&e.rel_path)) else {
            continue;
        };
        let mut in_conclusion = false;
        let mut in_fence = false;
        for (i, line) in loaded.body.lines().enumerate() {
            let t = line.trim_start();
            if t.starts_with("```") || t.starts_with("~~~") {
                in_fence = !in_fence;
                continue;
            }
            if in_fence {
                continue;
            }
            if let Some((level, text)) = atx_heading(t) {
                if in_conclusion && level <= 2 {
                    in_conclusion = false;
                }
                if level == 2 && text.starts_with("结论") {
                    in_conclusion = true;
                }
                continue;
            }
            if !in_conclusion || !is_bullet(t) {
                continue;
            }
            let has_evidence = md_refs(&strip_inline_code(line))
                .iter()
                .any(|tk| names.contains(tk) || exists_on_disk(p, &e.rel_path, tk));
            if !has_evidence {
                issues.push(LintIssue {
                    rule: "claim-without-evidence".into(),
                    severity: "warn".into(),
                    rel_path: e.rel_path.clone(),
                    line: Some((i + 1) as u32),
                    message: "结论没有引用任何证据文档".into(),
                    hint: "在这条结论里写出证据文件名（如 排查报告.md），并在「## 证据」小节汇总".into(),
                    fix: None,
                });
            }
        }
    }

    // 7) 同主题多张生效知识卡：task（或首个 tag）相同 → 可能互相矛盾，或有新旧关系未声明
    let mut by_topic: std::collections::BTreeMap<String, Vec<&crate::Entry>> =
        std::collections::BTreeMap::new();
    for e in &entries {
        if e.meta.kind != Kind::Card || e.meta.status != Status::Active {
            continue;
        }
        let key = if !e.meta.task.trim().is_empty() {
            e.meta.task.trim().to_string()
        } else if let Some(t) = e.meta.tags.first() {
            t.trim().to_string()
        } else {
            continue;
        };
        if !key.is_empty() {
            by_topic.entry(key).or_default().push(e);
        }
    }
    for (topic, cards) in &by_topic {
        if cards.len() < 2 {
            continue;
        }
        let names: Vec<&str> = cards.iter().map(|c| base_name(&c.rel_path)).collect();
        issues.push(LintIssue {
            rule: "duplicate-topic".into(),
            severity: "warn".into(),
            rel_path: cards[0].rel_path.clone(),
            line: None,
            message: format!(
                "主题「{topic}」下有 {} 张生效的知识卡：{}",
                cards.len(),
                names.join("、")
            ),
            hint: "合并成一张，或在新卡上用 qb_supersedes 显式替代旧卡".into(),
            fix: None,
        });
    }

    // 8) report / log 没有 TTL
    for e in &entries {
        if matches!(e.meta.kind, Kind::Report | Kind::Log) && e.meta.ttl_days.is_none() {
            issues.push(LintIssue {
                rule: "missing-ttl".into(),
                severity: "warn".into(),
                rel_path: e.rel_path.clone(),
                line: None,
                message: format!(
                    "{} 没有设置存活期（qb_ttl_days），永远不会过期",
                    e.meta.kind.as_str()
                ),
                hint: "在 frontmatter 里补 qb_ttl_days（如 14）".into(),
                fix: None,
            });
        }
    }

    // 6) 长期没动过的草稿（长期资产类）
    for e in &entries {
        if e.meta.status == Status::Draft && e.days_left.is_none() && age_days(&e.meta.updated) >= 30 {
            issues.push(LintIssue {
                rule: "stale-draft".into(),
                severity: "info".into(),
                rel_path: e.rel_path.clone(),
                line: None,
                message: format!("草稿已经 {} 天没有更新", age_days(&e.meta.updated)),
                hint: "确认是否还有效：设为生效、归档或移入回收站".into(),
                fix: None,
            });
        }
    }

    // 策略扩展（[lint]）：关闭规则或覆盖严重度
    let disabled: HashSet<String> = p
        .config
        .lint
        .disabled
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    if !disabled.is_empty() {
        issues.retain(|i| !disabled.contains(&i.rule.to_ascii_lowercase()));
    }
    // 路径排除（导入只读语料等）：rel_path 含任一配置片段就不体检
    let excludes: Vec<String> = p
        .config
        .lint
        .exclude_paths
        .iter()
        .map(|s| s.trim().replace('\\', "/"))
        .filter(|s| !s.is_empty())
        .collect();
    if !excludes.is_empty() {
        issues.retain(|i| {
            let rel = i.rel_path.replace('\\', "/");
            !excludes.iter().any(|e| rel.contains(e.as_str()))
        });
    }
    for i in &mut issues {
        if let Some(s) = p.config.lint.severity.get(&i.rule) {
            let s = s.trim().to_ascii_lowercase();
            if matches!(s.as_str(), "error" | "warn" | "info") {
                i.severity = s;
            }
        }
    }
    // 失败动作（[lint.on_fail]，借 Guardrails OnFailAction 语义，优先级高于 severity）
    if !p.config.lint.on_fail.is_empty() {
        let on_fail: std::collections::HashMap<String, String> = p
            .config
            .lint
            .on_fail
            .iter()
            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_ascii_lowercase()))
            .collect();
        let mut kept: Vec<LintIssue> = Vec::with_capacity(issues.len());
        for mut i in issues {
            match on_fail.get(&i.rule.to_ascii_lowercase()).map(|s| s.as_str()) {
                Some("off") | Some("filter") => continue,
                Some("error") | Some("exception") => i.severity = "error".into(),
                Some("warn") | Some("reask") => i.severity = "warn".into(),
                Some("info") | Some("noop") => i.severity = "info".into(),
                Some("fix") | Some("fix_reask") => i.fix = Some(rule_fix(&i.rule)),
                _ => {}
            }
            kept.push(i);
        }
        issues = kept;
    }

    sort_issues(&mut issues);

    Ok(LintReport {
        checked: entries.len(),
        issues,
    })
}


/// 每条规则的默认修复建议（on_fail = fix 时写入 `LintIssue.fix`）。
pub fn rule_fix(rule: &str) -> String {
    let base = rule.split(':').next().unwrap_or(rule);
    let text = match base {
        "broken-link" => "修正链接目标、删掉无效引用，或补建被引用的文档",
        "secret-leak" => "删除凭据并轮换密钥；共享前用 qb promote --redact",
        "pii-leak" => "脱敏后再入库（邮箱/IP/电话换成占位符），共享前用 qb promote --redact",
        "low-information" => "删除该文件，或改写为有实质内容（≥ 20 字）的说明",
        "stale-index" => "运行 qb reindex 刷新索引",
        "duplicate" => "保留一份，另一份用 qb archive 归档或移入回收站",
        "near-duplicate" => "合并重复内容，或显式 supersede 替换旧版",
        "polarity-conflict" => "人工确认哪条结论正确，用 supersede 或修订消除相反说法",
        "expired" => "qb tick 后 qb propose gc（由人批准），或延长 qb_ttl_days / 设为 active",
        "orphan" => "在其它文档中引用它，或归档",
        "missing-ttl" => "在 frontmatter 补 qb_ttl_days: <天数>（或 0 表示长期保留）",
        "stale-draft" => "确认是否有效：qb set-status <id> active / archived / 回收站",
        "broken-supersede" => "修正 qb_supersedes 指向存在的旧卡",
        "claim-without-evidence" => "在正文补「证据：<文档>」引用",
        "duplicate-topic" => "合并为一张卡，并用 qb_supersedes 替代旧卡",
        _ if rule.starts_with("plugin:") => "检查外部插件配置与输出格式（见 docs/PLUGINS.md）",
        _ => "按提示修正该问题",
    };
    text.to_string()
}

/// 统一校验结果（借 Guardrails ValidationOutcome 形态）：
/// MCP 写工具与 `qb preflight` 共用同一份「是否通过 / 失败摘要 / 修复建议」。
#[derive(Debug, Clone, Serialize, Default)]
pub struct ValidationOutcome {
    pub passed: bool,
    pub errors: usize,
    pub warnings: usize,
    pub infos: usize,
    /// 失败项摘要（`[severity] rule loc — message`），可直接回喂给 agent 修正
    pub messages: Vec<String>,
    /// 带修复建议的条目（`rel_path: fix`）
    pub fixes: Vec<String>,
}

pub fn outcome(issues: &[LintIssue]) -> ValidationOutcome {
    let errors = issues.iter().filter(|i| i.severity == "error").count();
    let warnings = issues.iter().filter(|i| i.severity == "warn").count();
    let infos = issues.len().saturating_sub(errors + warnings);
    ValidationOutcome {
        passed: errors == 0 && warnings == 0,
        errors,
        warnings,
        infos,
        messages: issues
            .iter()
            .take(20)
            .map(|i| {
                let loc = match i.line {
                    Some(n) => format!("{}:{}", i.rel_path, n),
                    None => i.rel_path.clone(),
                };
                format!("[{}] {} {} — {}", i.severity, i.rule, loc, i.message)
            })
            .collect(),
        fixes: issues
            .iter()
            .filter_map(|i| i.fix.as_ref().map(|f| format!("{}: {}", i.rel_path, f)))
            .collect(),
    }
}

/// 统一排序：severity（error > warn > info）→ rel_path → line → rule。
pub fn sort_issues(issues: &mut [LintIssue]) {
    issues.sort_by(|a, b| {
        severity_rank(&a.severity)
            .cmp(&severity_rank(&b.severity))
            .then(a.rel_path.cmp(&b.rel_path))
            .then(a.line.cmp(&b.line))
            .then(a.rule.cmp(&b.rule))
    });
}

/// 运行配置里的外部 lint 插件（仅显式 opt-in 时调用；argv 不经 shell）。
///
/// 契约：命令 stdout 输出 JSON —— `{ "issues": [ {rule?, severity?, rel_path, line?, message, hint?} ] }`
/// 或直接是 issue 数组。失败（启动失败 / 非零退出 / JSON 解析失败）不会中断其他插件，
/// 而是产出一条 `severity: "error"` 的 `plugin:<name>` 问题如实上报。
pub fn run_external_plugins(p: &Project) -> Vec<LintIssue> {
    let mut out: Vec<LintIssue> = Vec::new();
    for plug in &p.config.lint.plugins {
        let fail = |msg: String| LintIssue {
            rule: format!("plugin:{}", plug.name),
            severity: "error".into(),
            rel_path: String::new(),
            line: None,
            message: msg,
            hint: "检查 .quillbox/config.toml 的 [[lint.plugins]] 配置与插件输出".into(),
            fix: None,
        };
        let res = std::process::Command::new(&plug.command)
            .args(&plug.args)
            .current_dir(&p.root)
            .env("QB_PROJECT_ROOT", &p.root)
            .stdin(std::process::Stdio::null())
            .output();
        let output = match res {
            Ok(o) => o,
            Err(e) => {
                out.push(fail(format!("插件 {} 启动失败：{e}", plug.command)));
                continue;
            }
        };
        if !output.status.success() {
            let err: String = String::from_utf8_lossy(&output.stderr).chars().take(300).collect();
            out.push(fail(format!(
                "插件 {} 退出码 {:?}：{err}",
                plug.name,
                output.status.code()
            )));
            continue;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let v: serde_json::Value = match serde_json::from_str(text.trim()) {
            Ok(v) => v,
            Err(e) => {
                out.push(fail(format!("插件 {} 输出不是合法 JSON：{e}", plug.name)));
                continue;
            }
        };
        let arr = v
            .get("issues")
            .and_then(|x| x.as_array())
            .cloned()
            .or_else(|| v.as_array().cloned())
            .unwrap_or_default();
        for item in arr {
            let rel_path = item
                .get("rel_path")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let message = item
                .get("message")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            if rel_path.is_empty() || message.is_empty() {
                continue;
            }
            let rule = item
                .get("rule")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("plugin:{}", plug.name));
            let sev = item.get("severity").and_then(|x| x.as_str()).unwrap_or("warn");
            let severity = match sev.to_ascii_lowercase().as_str() {
                "error" => "error",
                "info" => "info",
                _ => "warn",
            };
            out.push(LintIssue {
                rule,
                severity: severity.into(),
                rel_path,
                line: item.get("line").and_then(|x| x.as_u64()).map(|n| n as u32),
                message,
                hint: item
                    .get("hint")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                fix: None,
            });
        }
    }
    out
}

fn severity_rank(s: &str) -> u8 {
    match s {
        "error" => 0,
        "warn" => 1,
        _ => 2,
    }
}

fn base_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

fn is_negated_body(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    NEGATION_MARKERS
        .iter()
        .any(|m| lower.contains(&m.to_ascii_lowercase()))
}


/// 解析 ATX 标题行：返回 (级别, 标题文本)。
fn atx_heading(t: &str) -> Option<(usize, String)> {
    let hashes = t.chars().take_while(|c| *c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &t[hashes..];
    if !(rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t')) {
        return None;
    }
    Some((hashes, rest.trim().trim_end_matches('#').trim().to_string()))
}

/// 是否列表项（`- ` / `* ` / `+ ` / `1. `）。
fn is_bullet(t: &str) -> bool {
    if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") {
        return true;
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    digits > 0 && t[digits..].starts_with(". ")
}

/// 去掉一行里的 `行内代码`（成对反引号之间视为代码）。
fn strip_inline_code(line: &str) -> String {
    let mut out = String::new();
    let mut in_code = false;
    for (i, seg) in line.split('`').enumerate() {
        if i > 0 {
            in_code = !in_code;
        }
        if !in_code {
            out.push_str(seg);
        }
    }
    out
}

/// 提取看起来像文档文件名的 token（以 .md / .markdown / .mdx 结尾），跳过 URL。
fn md_refs(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();

    fn flush(cur: &mut String, out: &mut Vec<String>) {
        if cur.is_empty() {
            return;
        }
        let raw = cur.trim_end_matches(['.', '/', '\\']);
        let token = if raw.contains("://") {
            ""
        } else if let Some((_, rest)) = raw.rsplit_once(':') {
            rest
        } else {
            raw
        };
        let token = token.trim_start_matches("./").to_string();
        cur.clear();
        if token.len() <= 3 {
            return;
        }
        let lower = token.to_ascii_lowercase();
        if [".md", ".markdown", ".mdx"].iter().any(|e| lower.ends_with(e)) && !out.contains(&token) {
            out.push(token);
        }
    }

    for ch in text.chars() {
        let is_token = ch.is_alphanumeric()
            || is_cjk(ch)
            || matches!(ch, '_' | '-' | '.' | '/' | '\\' | ':');
        if is_token {
            cur.push(ch);
        } else {
            flush(&mut cur, &mut out);
        }
    }
    flush(&mut cur, &mut out);
    out
}

/// 磁盘上是否存在：项目根 / docs / scripts / 源文档所在目录 之一。
fn exists_on_disk(p: &Project, src_rel: &str, token: &str) -> bool {
    if p.root.join(token).is_file()
        || p.layout.docs().join(token).is_file()
        || p.layout.scripts().join(token).is_file()
    {
        return true;
    }
    let src = p.abs(src_rel);
    if let Some(parent) = src.parent() {
        if parent.join(token).is_file() {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Meta;
    use crate::Entry;

    fn setup(name: &str) -> (std::path::PathBuf, Project) {
        let root = std::env::temp_dir().join(format!(
            "qb-lint-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        (root, p)
    }

    #[test]
    fn detects_broken_links_but_skips_code_and_urls() {
        let (root, p) = setup("links");
        std::fs::write(root.join(".quillbox/docs/蓝图.md"), "# 蓝图\n\n内容。\n").unwrap();
        std::fs::write(
            root.join(".quillbox/docs/正文.md"),
            "# 正文\n\n参考 蓝图.md。\n\n失效: 幽灵文档.md\n\n见 https://example.com/a/b.md 与 `代码.md`\n\n```\n围栏里的 假文件.md\n```\n",
        )
        .unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();
        let rep = lint(&p, &idx).unwrap();

        let broken: Vec<&LintIssue> = rep.issues.iter().filter(|i| i.rule == "broken-link").collect();
        assert_eq!(broken.len(), 1, "只应报 幽灵文档.md：{broken:?}");
        assert_eq!(broken[0].rel_path, ".quillbox/docs/正文.md");
        assert_eq!(broken[0].line, Some(5));
        assert!(broken[0].message.contains("幽灵文档.md"));
        assert_eq!(broken[0].severity, "warn");
    }

    #[test]
    fn clean_interlinked_docs_have_no_issues() {
        let (root, p) = setup("clean");
        std::fs::write(
            root.join(".quillbox/docs/a.md"),
            "# 缓存方案设计\n\n本文档描述缓存方案的整体结构：采用两级缓存，并在 TTL 上加入随机抖动以规避雪崩。相关回滚步骤见 b.md。\n",
        )
        .unwrap();
        std::fs::write(
            root.join(".quillbox/docs/b.md"),
            "# 回滚操作步骤\n\n本文档给出回滚流程：先切流量到旧版本，再清理新增字段，最后验证监控面板。背景设计见 a.md。\n",
        )
        .unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();
        let rep = lint(&p, &idx).unwrap();
        assert_eq!(rep.checked, 2);
        assert!(rep.issues.is_empty(), "{:?}", rep.issues);
    }

    #[test]
    fn detects_duplicates_expired_orphans_and_missing_ttl() {
        let (root, p) = setup("rules");
        // 重复内容
        std::fs::write(root.join(".quillbox/docs/甲.md"), "# 甲\n\n同样内容。\n").unwrap();
        std::fs::write(root.join(".quillbox/docs/乙.md"), "# 甲\n\n同样内容。\n").unwrap();
        // 超期的报告
        std::fs::write(root.join(".quillbox/docs/压测报告.md"), "# 压测报告\n\n结论。\n").unwrap();
        p.sync().unwrap();

        // 把报告更新时间拨回很久以前 → 超期但仍 draft
        let idx = p.index().unwrap();
        let rep_entry = idx.by_path(".quillbox/docs/压测报告.md").unwrap().unwrap();
        let mut meta = rep_entry.meta.clone();
        meta.updated = "2026-01-01T00:00:00Z".into();
        meta_io::update_meta(&p.abs(&rep_entry.rel_path), &meta).unwrap();
        p.sync().unwrap();

        // 塞一个没有 TTL 的 report 条目（正常流程会被补齐，这里直接验规则本身）
        let fake = Entry {
            meta: Meta {
                id: "qb-fake-no-ttl".into(),
                kind: Kind::Report,
                status: Status::Draft,
                ttl_days: None,
                ..Default::default()
            },
            rel_path: ".quillbox/docs/无TTL报告.md".into(),
            title: "无TTL报告".into(),
            ..Default::default()
        };
        let idx = p.index().unwrap();
        idx.upsert(&fake, "# 无TTL报告\n\n正文。\n").unwrap();

        let rep = lint(&p, &idx).unwrap();

        let dup: Vec<_> = rep.issues.iter().filter(|i| i.rule == "duplicate").collect();
        assert_eq!(dup.len(), 1, "{:?}", rep.issues);
        assert!(dup[0].message.contains("甲.md") && dup[0].message.contains("乙.md"));

        let expired: Vec<_> = rep
            .issues
            .iter()
            .filter(|i| i.rule == "expired" && i.severity == "warn")
            .collect();
        assert_eq!(expired.len(), 1, "{:?}", rep.issues);
        assert!(expired[0].rel_path.ends_with("压测报告.md"));

        let no_ttl: Vec<_> = rep.issues.iter().filter(|i| i.rule == "missing-ttl").collect();
        assert_eq!(no_ttl.len(), 1, "{:?}", rep.issues);
        assert!(no_ttl[0].rel_path.ends_with("无TTL报告.md"));

        assert!(rep.issues.iter().any(|i| i.rule == "orphan"));

        // 排序：warn 全在 info 之前
        let first_info = rep.issues.iter().position(|i| i.severity == "info");
        let last_warn = rep.issues.iter().rposition(|i| i.severity == "warn");
        if let (Some(fi), Some(lw)) = (first_info, last_warn) {
            assert!(lw < fi, "warn 应排在 info 前面");
        }
    }

    #[test]
    fn card_rules_supersede_and_claim_evidence() {
        let (root, p) = setup("cards");
        std::fs::write(root.join(".quillbox/docs/证据.md"), "# 证据\n\n实测数据。\n").unwrap();
        std::fs::write(
            root.join(".quillbox/cards/旧卡.md"),
            "---\nqb_kind: card\nqb_status: active\n---\n\n# 旧卡\n\n旧结论。\n",
        )
        .unwrap();
        std::fs::write(
            root.join(".quillbox/cards/新卡.md"),
            "---\nqb_kind: card\nqb_status: active\nqb_supersedes: 旧卡.md\n---\n\n# 新卡\n\n## 结论\n\n- 有证据的结论（证据：证据.md）\n- 没有证据的结论\n\n## 证据\n\n- 证据.md\n",
        )
        .unwrap();
        std::fs::write(
            root.join(".quillbox/cards/坏卡.md"),
            "---\nqb_kind: card\nqb_status: active\nqb_supersedes: 幽灵卡.md\n---\n\n# 坏卡\n\n## 结论\n\n- 证据见 证据.md\n",
        )
        .unwrap();
        p.sync().unwrap();

        let idx = p.index().unwrap();
        let old = idx.by_path(".quillbox/cards/旧卡.md").unwrap().unwrap();
        assert_eq!(old.meta.status, Status::Superseded, "旧卡应被标记为 superseded");
        let old_text = std::fs::read_to_string(root.join(".quillbox/cards/旧卡.md")).unwrap();
        assert!(old_text.contains("旧结论"), "旧卡内容不能被覆盖");

        let rep = lint(&p, &idx).unwrap();
        let broken: Vec<_> = rep.issues.iter().filter(|i| i.rule == "broken-supersede").collect();
        assert_eq!(broken.len(), 1, "{:?}", rep.issues);
        assert!(broken[0].rel_path.ends_with("坏卡.md"));

        let claims: Vec<_> = rep
            .issues
            .iter()
            .filter(|i| i.rule == "claim-without-evidence")
            .collect();
        assert_eq!(claims.len(), 1, "{:?}", claims);
        assert!(claims[0].rel_path.ends_with("新卡.md"));
        // 行号是正文相对行号（不含身份块），与 recall / read 口径一致
        assert_eq!(claims[0].line, Some(7));
    }

    #[test]
    fn duplicate_topic_flags_multiple_active_cards() {
        let (root, p) = setup("topic");
        std::fs::write(root.join(".quillbox/docs/证据.md"), "# 证据\n\n数据。\n").unwrap();
        for (name, title) in [("甲卡.md", "甲"), ("乙卡.md", "乙")] {
            std::fs::write(
                root.join(".quillbox/cards").join(name),
                format!(
                    "---\nqb_kind: card\nqb_status: active\nqb_task: 缓存策略\n---\n\n# {title}\n\n## 结论\n\n- 结论（证据：证据.md）\n"
                ),
            )
            .unwrap();
        }
        p.sync().unwrap();
        let idx = p.index().unwrap();
        let rep = lint(&p, &idx).unwrap();
        let dup: Vec<_> = rep.issues.iter().filter(|i| i.rule == "duplicate-topic").collect();
        assert_eq!(dup.len(), 1, "{:?}", rep.issues);
        assert!(dup[0].message.contains("缓存策略"));
        assert!(dup[0].message.contains("甲卡.md") && dup[0].message.contains("乙卡.md"));
        assert!(rep
            .issues
            .iter()
            .all(|i| i.rule != "claim-without-evidence" && i.rule != "broken-supersede"));
    }

    #[test]
    fn lint_policy_can_disable_rules_and_override_severity() {
        let (root, p) = setup("policy");
        std::fs::write(root.join(".quillbox/docs/孤立.md"), "# 孤立\n\n内容。\n").unwrap();
        std::fs::write(root.join(".quillbox/docs/坏链.md"), "# 坏链\n\n见 幽灵.md\n").unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();
        let rep = lint(&p, &idx).unwrap();
        assert!(rep.issues.iter().any(|i| i.rule == "orphan"));
        assert!(rep
            .issues
            .iter()
            .any(|i| i.rule == "broken-link" && i.severity == "warn"));

        // 策略：关闭 orphan；把 broken-link 升为 error
        std::fs::write(
            root.join(".quillbox/config.toml"),
            "[lint]\ndisabled = [\"orphan\"]\n[lint.severity]\n\"broken-link\" = \"error\"\n",
        )
        .unwrap();
        let p2 = Project::open(&root).unwrap();
        let rep = lint(&p2, &idx).unwrap();
        assert!(rep.issues.iter().all(|i| i.rule != "orphan"), "orphan 应被关闭");
        let bl: Vec<&LintIssue> = rep.issues.iter().filter(|i| i.rule == "broken-link").collect();
        assert!(!bl.is_empty());
        assert!(bl.iter().all(|i| i.severity == "error"));
        assert_eq!(rep.issues[0].severity, "error", "error 应排在最前");
    }

    #[test]
    fn on_fail_actions_drop_escalate_and_attach_fix_suggestions() {
        let (root, p) = setup("onfail");
        std::fs::write(root.join(".quillbox/docs/孤立.md"), "# 孤立\n\n内容。\n").unwrap();
        std::fs::write(root.join(".quillbox/docs/坏链.md"), "# 坏链\n\n见 幽灵.md\n").unwrap();
        std::fs::write(
            root.join(".quillbox/docs/老草稿.md"),
            "---\nqb_status: draft\nqb_updated: 2024-01-01T00:00:00Z\n---\n\n# 老草稿\n\n内容。\n",
        )
        .unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();
        let rep0 = lint(&p, &idx).unwrap();
        assert!(rep0.issues.iter().any(|i| i.rule == "stale-draft"));
        assert!(rep0.issues.iter().find(|i| i.rule == "broken-link").unwrap().fix.is_none());

        // on_fail：orphan 丢弃；broken-link 附修复建议；stale-draft 升为 error
        std::fs::write(
            root.join(".quillbox/config.toml"),
            "[lint.on_fail]\norphan = \"off\"\n\"broken-link\" = \"fix\"\n\"stale-draft\" = \"error\"\n",
        )
        .unwrap();
        let p2 = Project::open(&root).unwrap();
        let rep = lint(&p2, &idx).unwrap();
        assert!(rep.issues.iter().all(|i| i.rule != "orphan"), "orphan 应被 on_fail=off 丢弃");
        let bl = rep.issues.iter().find(|i| i.rule == "broken-link").expect("broken-link 应保留");
        assert!(bl.fix.as_ref().unwrap().contains("修正链接"), "{:?}", bl.fix);
        let sd: Vec<&LintIssue> = rep.issues.iter().filter(|i| i.rule == "stale-draft").collect();
        assert!(!sd.is_empty() && sd.iter().all(|i| i.severity == "error" && i.fix.is_none()));

        // 统一校验结果：未通过 + 失败摘要 + 修复建议
        let out = outcome(&rep.issues);
        assert!(!out.passed);
        assert!(out.errors >= 1 && out.warnings >= 1);
        assert!(out.fixes.iter().any(|f| f.contains("修正链接")), "{:?}", out.fixes);
        assert!(out.messages.iter().any(|m| m.contains("broken-link")), "{:?}", out.messages);
        assert!(outcome(&[]).passed);
    }

    #[test]
    fn exclude_paths_suppresses_issues_from_imported_corpus() {
        let (root, p) = setup("exclude");
        std::fs::create_dir_all(root.join(".quillbox/docs/corpus")).unwrap();
        std::fs::write(root.join(".quillbox/docs/corpus/外部.md"), "# 外部\n\n见 幽灵.md\n").unwrap();
        std::fs::write(root.join(".quillbox/docs/项目笔记.md"), "# 项目笔记\n\n见 幽灵2.md\n").unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();
        let rep = lint(&p, &idx).unwrap();
        assert!(rep.issues.iter().any(|i| i.rel_path.contains("corpus/外部.md")));
        std::fs::write(
            root.join(".quillbox/config.toml"),
            "[lint]\nexclude_paths = [\"docs/corpus\"]\n",
        )
        .unwrap();
        let p2 = Project::open(&root).unwrap();
        let rep = lint(&p2, &idx).unwrap();
        assert!(rep.issues.iter().all(|i| !i.rel_path.contains("corpus/")), "{:?}", rep.issues);
        assert!(rep.issues.iter().any(|i| i.rel_path.contains("项目笔记.md")), "非排除路径应保留");
    }

    #[test]
    fn secret_leak_warns_with_line_number() {
        let (root, p) = setup("secret");
        std::fs::write(
            root.join(".quillbox/docs/接口说明.md"),
            "# 接口说明\n\n正常内容。\n\n调试用：OPENAI_API_KEY=sk-proj-abcdefghijklmnop1234\n",
        )
        .unwrap();
        std::fs::write(root.join(".quillbox/docs/干净文档.md"), "# 干净文档\n\n没有密钥。\n").unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();
        let rep = lint(&p, &idx).unwrap();
        let leaks: Vec<&LintIssue> = rep.issues.iter().filter(|i| i.rule == "secret-leak").collect();
        assert_eq!(leaks.len(), 1, "{:?}", leaks);
        assert!(leaks[0].rel_path.ends_with("接口说明.md"));
        assert_eq!(leaks[0].line, Some(5));
        assert!(leaks[0].message.contains("openai-style-key"));
        assert_eq!(leaks[0].severity, "warn");
    }

    #[test]
    fn near_duplicate_flags_high_similarity_docs() {
        let (root, p) = setup("neardup");
        std::fs::write(
            root.join(".quillbox/docs/方案甲.md"),
            "# 方案甲\n\n缓存雪崩排查结论：TTL 需要随机抖动，避免大量键同一秒过期导致数据库压力翻倍。\n",
        )
        .unwrap();
        std::fs::write(
            root.join(".quillbox/docs/方案乙.md"),
            "# 方案乙\n\n缓存雪崩排查结论：TTL 需要随机抖动，避免大量键同一秒过期导致数据库压力上涨。\n",
        )
        .unwrap();
        std::fs::write(
            root.join(".quillbox/docs/无关文档.md"),
            "# 无关文档\n\n部署流水线与灰度发布步骤说明，与上面内容完全无关。\n",
        )
        .unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();
        let rep = lint(&p, &idx).unwrap();
        let nd: Vec<&LintIssue> = rep.issues.iter().filter(|i| i.rule == "near-duplicate").collect();
        assert_eq!(nd.len(), 1, "{:?}", nd);
        assert!(nd[0].message.contains("方案乙.md") || nd[0].message.contains("方案甲.md"));
        assert!(nd[0].message.contains("Jaccard"));
        assert!(rep.issues.iter().all(|i| i.rule != "duplicate"), "哈希不同不该报 duplicate");
    }

    #[test]
    fn pii_leak_and_low_information_and_stale_index_rules() {
        let (root, p) = setup("noise");
        std::fs::write(
            root.join(".quillbox/docs/联系人.md"),
            "# 联系人\n\n如有问题请联系 alice@example.com 或 13812345678，服务器在 10.0.0.12。\n",
        )
        .unwrap();
        std::fs::write(root.join(".quillbox/docs/空壳.md"), "# 空\n\n嗯。\n").unwrap();
        std::fs::write(
            root.join(".quillbox/docs/正常文档.md"),
            "# 正常文档\n\n这是足够长的正常正文内容，用来确认不会误报任何规则。\n",
        )
        .unwrap();
        p.sync().unwrap();
        // sync 之后直接改磁盘文件：制造索引漂移（不调用 sync）
        std::fs::write(
            root.join(".quillbox/docs/正常文档.md"),
            "# 正常文档\n\n这是足够长的正常正文内容，用来确认不会误报任何规则。追加一些新内容。\n",
        )
        .unwrap();

        let idx = p.index().unwrap();
        let rep = lint(&p, &idx).unwrap();

        let pii: Vec<&LintIssue> = rep.issues.iter().filter(|i| i.rule == "pii-leak").collect();
        assert_eq!(pii.len(), 3, "{:?}", pii);
        assert!(pii.iter().all(|i| i.line == Some(3)));
        for want in ["email", "ip", "phone"] {
            assert!(pii.iter().any(|i| i.message.contains(want)), "缺 {want}: {:?}", pii);
        }

        let low: Vec<&LintIssue> = rep
            .issues
            .iter()
            .filter(|i| i.rule == "low-information")
            .collect();
        assert_eq!(low.len(), 1, "{:?}", low);
        assert!(low[0].rel_path.ends_with("空壳.md"));
        assert!(low[0].message.contains("内容过短"));

        let stale: Vec<&LintIssue> = rep
            .issues
            .iter()
            .filter(|i| i.rule == "stale-index")
            .collect();
        assert_eq!(stale.len(), 1, "{:?}", stale);
        assert!(stale[0].rel_path.ends_with("正常文档.md"));
    }

    #[test]
    fn polarity_conflict_flags_opposite_claims() {
        let (root, p) = setup("polarity");
        std::fs::write(
            root.join(".quillbox/docs/锁策略A.md"),
            "# 锁策略A\n\n结论：必须使用全局锁来保护共享状态的写入操作，保证数据一致性。\n",
        )
        .unwrap();
        std::fs::write(
            root.join(".quillbox/docs/锁策略B.md"),
            "# 锁策略B\n\n结论：不要使用全局锁来保护共享状态的写入操作，改用无锁队列保证数据一致性。\n",
        )
        .unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();
        let rep = lint(&p, &idx).unwrap();
        let pol: Vec<&LintIssue> = rep
            .issues
            .iter()
            .filter(|i| i.rule == "polarity-conflict")
            .collect();
        assert_eq!(pol.len(), 1, "{:?}", rep.issues);
        assert!(pol[0].message.contains("锁策略"));
        assert!(
            rep.issues.iter().all(|i| i.rule != "near-duplicate"),
            "极性冲突对应不再重复报 near-duplicate: {:?}",
            rep.issues
        );
    }

    #[test]
    fn external_lint_plugins_parse_json_and_report_failures() {
        let (root, p) = setup("plugins");
        let json = r#"{"issues":[{"rule":"my-rule","severity":"warn","rel_path":".quillbox/docs/x.md","line":2,"message":"来自插件的提示","hint":"fix it"}]}"#;
        // 把 JSON 写文件再 type/cat 输出，避免 Windows cmd 引号转义吃掉引号
        std::fs::write(root.join("plugin_out.json"), json).unwrap();
        let (cmd, args): (&str, Vec<String>) = if cfg!(windows) {
            ("cmd", vec!["/C".to_string(), "type".to_string(), "plugin_out.json".to_string()])
        } else {
            ("cat", vec!["plugin_out.json".to_string()])
        };
        let mut cfg = p.config.clone();
        cfg.lint.plugins.push(crate::config::LintPlugin {
            name: "demo".into(),
            command: cmd.into(),
            args,
        });
        cfg.lint.plugins.push(crate::config::LintPlugin {
            name: "broken".into(),
            command: "definitely-not-a-real-binary-xyz".into(),
            args: vec![],
        });
        cfg.save(&p.layout.config()).unwrap();
        let p2 = Project::open(&root).unwrap();

        // 默认 lint() 不会跑插件
        let idx = p2.index().unwrap();
        let rep = lint(&p2, &idx).unwrap();
        assert!(rep.issues.iter().all(|i| !i.rule.starts_with("plugin:") && i.rule != "my-rule"));

        // 显式运行插件：正常插件产出解析后的 issue；坏插件如实报 error
        let mut issues = run_external_plugins(&p2);
        sort_issues(&mut issues);
        assert!(issues.iter().any(|i| i.rule == "my-rule" && i.line == Some(2) && i.severity == "warn"), "{issues:?}");
        assert!(issues.iter().any(|i| i.rule == "plugin:broken" && i.severity == "error"), "{issues:?}");
        assert_eq!(issues[0].severity, "error", "error 应排在前面");
    }
}
