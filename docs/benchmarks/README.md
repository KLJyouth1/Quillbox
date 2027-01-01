# Quillbox Wave 2 真实实测基准报告（eval 消融 / grep 对照 / MCP schema 账本）

> 本文件中的**所有数字均由脚本从同目录下的原始 JSON 文件直接读取并格式化生成**（不手工转抄），冻结金标 `examples/eval/golden.jsonl` 与语料 `examples/eval/vault/` 全程未做任何修改。每个原始 JSON 文件同时完整保留了 `per_case` 逐题明细，可独立复核。

## 0. 测量环境、日期与口径声明

- **测量日期（UTC）**：消融报告生成时间 `2027-01-01T07:58:03Z`（四组分别为 `2027-01-01T07:58:03Z` / `2027-01-01T07:58:08Z` / `2027-01-01T07:58:13Z` / `2027-01-01T07:58:18Z`）；grep 对照生成时间 `2027-01-01T07:58:25Z`。
- **硬件与运行时**：`windows x86_64 · 16 logical CPUs · Rust`（操作系统补充：Windows-11-10.0.22631-SP0）。
- **二进制构建档位**：`E:\cargo-target\debug\qb.exe` 与 `E:\cargo-target\debug\quillbox-mcp.exe`（`cargo build` **debug / 未开启优化**构建）。因此下文所有 **毫秒延迟指标均为 debug 档位实测**，包含 debug 下未内联的分词、Tantivy 多路检索与源新鲜度磁盘核对开销，**不能直接当作 release 性能宣传值**；Recall / MRR / nDCG / 拒答 / token 数与编译优化无关。
- **隔离语料装载**：评测通过 `--vault e:\Quillbox\examples\eval\vault` 调用 `eval::prepare_vault` 复制到独立临时项目并 `sync`，入库 `40` 篇受管文档、`179` 个检索块；跑完后在 `drop(Index)` 与 `drop(Project)` 之后清理临时目录，不污染源目录。
- **数据集规模与分布**：共 `100` 题 = 非拒答计分题 `80` 题 + 拒答题 `20` 题；按 `category` 分布为：`abstention` 20 题、`extraction` 22 题、`knowledge_update` 20 题、`multi_doc` 20 题、`temporal` 18 题。
- **口径精确定义（核对 `eval.rs::calc_case` / `run_eval` 源码）**：
  - `Recall@K` 与 `MRR`、`nDCG@10`：仅在 **80 道非拒答题**上按多金标平均计算，且要求命中文档片段包含 `gold_substr` 证据子串（若有声明）。
  - `CaseEval.correct`（用于 ECE 与 `tier_stats.top1_accuracy`）：非拒答题为 `r1 > 0.0`，即 **top1 文档命中任一金标且片段含证据子串的二值命中率**（因此它与多金标取平均的 `recall_at_1` 数值不同：baseline 中前者为 61/80 = 76.25%，后者为 0.6688）。
  - `abstention_accuracy`：在 **20 道拒答题**上统计 `hits.is_empty() || outcome.abstain` 的比例。
  - `over_abstain_rate`：在 **80 道非拒答题**上统计 `outcome.abstain == true` 的比例（注意：`over_abstain` 不剔除已命中的题，它衡量的是特征层发出的拒答建议频率）。
  - `grep-bench` 的 `qb_absent_correct_rate` 使用**更严格的 `pack.items.is_empty()`**，与上一条 `EvalReport` 口径不同（本基准两者恰好同为 0.85）。

## 1. 四路检索消融总表（100 题实测）

| 方案 `label` | context 前缀路 | PPR 扩散路 | Recall@1 | Recall@5 | Recall@10 | Recall@20 | Hit@10 | P@5 | MRR | nDCG@10 |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `bm25_baseline` | 关 | 关 | 66.88% | 97.08% | 98.33% | 99.58% | 98.75% | 25.25% | 0.8529 | 0.8797 |
| `contextual_bm25` | 开 | 关 | 65.63% | 95.83% | 97.08% | 98.33% | 97.50% | 25.00% | 0.8435 | 0.8697 |
| `bm25_ppr` | 关 | 开 | 38.13% | 96.67% | 98.33% | 99.58% | 98.75% | 25.00% | 0.6622 | 0.7390 |
| `contextual_bm25_ppr` | 开 | 开 | 37.71% | 95.42% | 97.08% | 98.33% | 97.50% | 24.75% | 0.6529 | 0.7313 |

| 方案 `label` | abstention_accuracy | over_abstain_rate | stale_rate | ECE | top1 任一金标率 (`mean(correct)`) | mean ms | P50 ms | P95 ms | P99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `bm25_baseline` | 85.00% | 58.75% | 0.00% | 0.5091 | 76.25% (61/80) | 48.41 | 42.53 | 93.96 | 102.96 |
| `contextual_bm25` | 85.00% | 58.75% | 0.00% | 0.4964 | 75.00% (60/80) | 48.53 | 44.04 | 91.02 | 109.56 |
| `bm25_ppr` | 85.00% | 68.75% | 0.00% | 0.2736 | 45.00% (36/80) | 46.40 | 41.00 | 89.60 | 101.84 |
| `contextual_bm25_ppr` | 85.00% | 68.75% | 0.00% | 0.2712 | 43.75% (35/80) | 50.20 | 44.82 | 97.33 | 105.80 |

### 相对纯 BM25 基线（`bm25_baseline`）的差值（百分点 / 原始分差）

| 对比方案 | ΔRecall@1 | ΔRecall@10 | ΔMRR（原始分） | ΔnDCG@10（原始分） | Δabstention_accuracy | Δover_abstain_rate |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `contextual_bm25` vs `bm25_baseline` | -1.25 pp | -1.25 pp | -0.0094 | -0.0100 | +0.00 pp | +0.00 pp |
| `bm25_ppr` vs `bm25_baseline` | -28.75 pp | +0.00 pp | -0.1907 | -0.1407 | +0.00 pp | +10.00 pp |
| `contextual_bm25_ppr` vs `bm25_baseline` | -29.17 pp | -1.25 pp | -0.2000 | -0.1484 | +0.00 pp | +10.00 pp |

## 2. 各题目类别的分项表现（增益/损失来自哪里）

### 2.1 各类别 Recall@10

| 类别（题数） | bm25_baseline | contextual_bm25 | bm25_ppr | contextual_bm25_ppr | ctx Δ | PPR Δ | 全开 Δ |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `abstention`（20） | 0.00% | 0.00% | 0.00% | 0.00% | +0.00 pp | +0.00 pp | +0.00 pp |
| `extraction`（22） | 100.00% | 100.00% | 100.00% | 100.00% | +0.00 pp | +0.00 pp | +0.00 pp |
| `knowledge_update`（20） | 100.00% | 100.00% | 100.00% | 100.00% | +0.00 pp | +0.00 pp | +0.00 pp |
| `multi_doc`（20） | 98.33% | 98.33% | 98.33% | 98.33% | +0.00 pp | +0.00 pp | +0.00 pp |
| `temporal`（18） | 94.44% | 88.89% | 94.44% | 88.89% | -5.55 pp | +0.00 pp | -5.55 pp |

### 2.2 各类别 MRR 与 over_abstain_rate

| 类别 | bm25 MRR | ctx MRR | PPR MRR | 全开 MRR | bm25 误拒率 | ctx 误拒率 | PPR 误拒率 | 全开误拒率 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `abstention` | 0.0000 | 0.0000 | 0.0000 | 0.0000 | — | — | — | — |
| `extraction` | 0.8030 | 0.8030 | 0.6136 | 0.6098 | 31.82% | 31.82% | 45.45% | 45.45% |
| `knowledge_update` | 0.9500 | 0.9500 | 0.6875 | 0.6875 | 50.00% | 50.00% | 55.00% | 55.00% |
| `multi_doc` | 0.8375 | 0.8375 | 0.7333 | 0.7083 | 100.00% | 100.00% | 100.00% | 100.00% |
| `temporal` | 0.8229 | 0.7813 | 0.6146 | 0.6053 | 55.56% | 55.56% | 77.78% | 77.78% |

**消融结论（基于上表实测差值自动生成方向判断，绝不写死「显著提升」）**：

1. **Contextual BM25 前缀路在本语料上未带来提升，反而轻微拖累时序题**：相对 `bm25_baseline`，`contextual_bm25` 的 Recall@10 从 98.33% 变为 97.08%（-1.25 pp），Recall@1 变化 -1.25 pp，MRR 变化 -0.0094，nDCG@10 变化 -0.0100。分类型看，唯一出现 Recall@10 下滑的是 `temporal`（94.44% → 88.89%，-5.55 pp，相当于 18 道中少了 1 题的证据子串进入前 10），其余计分大类 Recall@10 持平。原因研判：该库已把多版本历史小节放在同一 active 文档的不同小节中，BM25 基线的词面定位已高度饱和；文档级/标题级 context 前缀把同一篇文件的多个版本小节加上了相似前缀，抬高了相邻历史版本小节的竞争力，稀释了带具体日期/版本词的区分度。
2. **PPR 图扩散路对 top1 排名精度的伤害非常显著，对 Recall@10 无增益**：开启 PPR 后（`bm25_ppr` 与 `contextual_bm25_ppr`），Recall@1 从 66.88% 骤降到 38.13%（-28.75 pp）；top1 命中任一金标题数从 61/80 降至 36/80；MRR 从 0.8529 降至 0.6622（-0.1907），nDCG@10 从 0.8797 降至 0.7390（-0.1407）。而 Recall@10（98.33%）与 Recall@20（99.58%）完全没有增加（基线已达 98.33% / 99.58%，天花板余量极小）。从分项看，PPR 对 `extraction`（MRR 0.8030→0.6136）与 `knowledge_update`（MRR 0.9500→0.6875）的 top1 排名冲击最大——这两类原本词面证据最明确，PPR 沿 mention/tag/supersede 等边把相关但非答案文档（如同主题决策卡、上下游规范）推到了精确答案文档之前。此外开启 PPR 后非拒答题的误拒率从 58.75% 升至 68.75%（47/80 → 55/80，+10.00 pp）。

## 3. 拒答（abstention）真相：精度/召回权衡、误拒与三档置信度

### 3.1 20 道拒答题逐题表现与「拒答信号」混淆矩阵

| 运行 | 拒答题 hits 为空题数 | 拒答题非空但 `abstain=true` 题数 | 拒答题未拒答（漏拒）题数 | 拒答正确率 | 非拒答题 `abstain=true`（误拒）题数 | 非拒答题未误拒题数 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `bm25_baseline` | 17 | 0 | 3 | 85.00% | 47 | 33 |
| `contextual_bm25` | 17 | 0 | 3 | 85.00% | 47 | 33 |
| `bm25_ppr` | 17 | 0 | 3 | 85.00% | 55 | 25 |
| `contextual_bm25_ppr` | 17 | 0 | 3 | 85.00% | 55 | 25 |

以 `SearchOutcome.abstain` 布尔标志本身作为「拒答器」统计（`bm25_baseline`）：TP（真拒答）=17、FN（该拒未拒）=3、FP（不该拒却拒）=47、TN（正常放行）=33，**拒答精确率 precision = 17/(17+47) = 26.56%**，**拒答召回率 recall = 85.00%**。

这组数字揭示了三个必须如实上报的核心现象（供 core 校准调参参考）：

1. **当前 85.00% 的拒答正确率完全来自「检索 0 命中」，而不是非空候选上的特征拒答**：20 道拒答题中有 17 道 `hits` 直接为空（`top1_path == ""`，`SearchOutcome.abstain` 因 `hits.is_empty()` 为真），而 `hits` 非空但 `outcome.abstain=true` 的拒答题为 **0** 道。也就是说，`outcome.abstain`（源码为 `feature.abstain || hits.is_empty()`）在拒答题上的全部命中都由空检索结果驱动，`feature.abstain` 从未在「有候选但不值得回答」的非空候选上正确触发过一次主动拒答；反倒是非拒答题被标了 47 次 `abstain=true`。
2. **3 道漏拒题全部落在 `tier=low` 与 `abstain=false` 的「死区」**：漏拒题目为 `ab-01`（tier=low，confidence=0.3156，abstain=false，top1=`.quillbox/docs/governance/文档生命周期与TTL规范.md`）、`ab-06`（tier=low，confidence=0.625，abstain=false，top1=`.quillbox/docs/ops/coral-auth-容量与压测基线.md`）、`ab-08`（tier=low，confidence=0.6375，abstain=false，top1=`.quillbox/docs/architecture/kelp-search-indexing.md`）。核对 `hopfield.rs::assess_features`（194–212 行）：`low_rule` 含 `coverage < 0.34`，而 `abstain` 规则要求 `coverage < 0.25 && !exact_identifier_hit && base.margin < 0.15`——当 top1 强词覆盖率落在 **[0.25, 0.34)** 区间且非空命中时，系统会给出 `tier=low` 却 `abstain=false` 的自相矛盾信号；同时 `ab-06`、`ab-08` 的 `confidence` 甚至高达 0.625/0.6375（但 tier 为 low），说明 `FeatureAssessment` 中「综合 confidence 分值」「tier 标签」「abstain 布尔值」三套口径相互不完全对齐。
3. **严重过度拒答（over-abstain）集中在多文档题**：非拒答题整体误拒率高达 58.75%（47/80）；其中 `multi_doc` 类别 **20/20 = 100%** 的题目 `abstain=true`，但 `multi_doc` 的 Recall@10 高达 **98.33%**、MRR 为 **0.8375**——检索器明明把金标文档送进了前 10，置信度层却告诉调用方「不要回答」。根因是 `abstain` 与 `coverage` 只看 **top1 单块**对全部查询强词的覆盖率：多文档问题的证据天然分散在 2~3 篇文档里，任何单一 top1 块都只会覆盖全部强词的一小部分（< 25%），叠加 top1−top2 RRF 间隔 < 0.15 即误判为应拒答。

### 3.2 三档置信度分布与实际 top1 准确率

| 运行 | high 档样本数（top1 准确率） | medium 档样本数（top1 准确率） | low 档样本数（top1 准确率） | ECE |
| --- | ---: | ---: | ---: | ---: |
| `bm25_baseline` | 0（0.00%） | 12（83.33%） | 68（75.00%） | 0.5091 |
| `contextual_bm25` | 0（0.00%） | 12（83.33%） | 68（73.53%） | 0.4964 |
| `bm25_ppr` | 0（0.00%） | 6（66.67%） | 74（43.24%） | 0.2736 |
| `contextual_bm25_ppr` | 0（0.00%） | 6（66.67%） | 74（41.89%） | 0.2712 |

注意（口径提醒）：表中 `top1_accuracy` 是 `calc.row.correct`（top1 是否命中任一金标且含证据子串），**与 `abstain` 无关**。
结果显示三档标签在本语料上几乎没有区分度：四组运行里 **`high` 档样本全部为 0**，`bm25_baseline` 把 **68/80（85.00%）** 的非拒答题判为 `low` 档，但这些 `low` 档样本的真实 top1 准确率仍有 **75.00%**（51/68）——置信度标签严重偏保守，导致 `low` 档里混着大量正确答案。

### 3.3 校准分桶（`bm25_baseline`）与 ECE 解读

| 分桶区间 | 样本数 | 桶内平均预测 confidence | 桶内实际 top1 准确率 | 置信度−准确率偏差 |
| --- | ---: | ---: | ---: | ---: |
| [0.1, 0.2) | 14 | 0.1841 | 35.71% | -17.30 pp |
| [0.2, 0.3) | 45 | 0.2374 | 82.22% | -58.48 pp |
| [0.3, 0.4) | 21 | 0.3341 | 90.48% | -57.07 pp |

基线 ECE = **0.5091**，全部 80 个非拒答样本都挤在 `[0.1, 0.4)` 三个桶里，且预测均值（0.18 / 0.24 / 0.33）远低于实际准确率（35.71% / 82.22% / 90.48%）——这是典型的**系统性欠自信（under-confidence）**。同理，PPR 两组运行的 ECE 看似「下降」到 ~0.27，并不是因为校准变准了，而是 PPR 同时压低了预测分、并大幅恶化了 top1 准确率（使二者在更低的水平线上碰巧靠近），**不能把 ECE 下降当作 PPR 改善校准的证据**。

### 3.4 给 core 侧的可执行调参建议（Agent D 不修改 core，仅基于实测给出方向）

- **多文档聚合覆盖率**：计算 `coverage` 与拒答判定时，不要只看 top1 单块；可对 top3 不同文件块的强词覆盖取并集（或任一 topK 文件覆盖达到阈值即不拒答），先把 `multi_doc` 100% 误拒降下来。
- **消除 `low` 与 `abstain` 死区**：让拒答判定与档位判定对齐（例如明确文档化 `abstain` 是 `tier=low` 的子集，或把触发 `tier=low` 的同一条件作为咨询性拒答边界），并检查为何非空命中时 `abstain` 恒不触发、而 `confidence` 分值还能给到 0.62+ 却 `tier=low`。
- **PPR 限权/门控**：PPR 只作为候选召回补充或极低权重 RRF 融合（限制其 RRF 权重上限，或仅在 BM25 主路低置信/零命中时启用），避免图邻居把词面精确命中（`extraction`/`knowledge_update`）的 top1 挤掉。
- **Contextual 前缀去时间中性化或降权**：context 前缀字段中若包含文档标题/主题词，对同文件内不同日期小节加权时建议压低 `context` 字段权重，或在时序意图（含明确日期/「当时/现行」）查询下降低 `context` 路权重，避免历史小节因共享前缀被抬升。

## 4. grep vs Quillbox context 三方对照实测

预算 `1200` tokens，共 `100` 题（非拒答 80 / 拒答 20）。以下指标全部来自 `grep-bench.json`（其中文件命中率由 `rows` 在非拒答题上按源码同口径推导）。

| 方案 | 平均 tokens / 题 | 相对 Quillbox token 倍数 | 平均 ms / 题（debug） | 证据子串命中率（80 非拒答题） | 金标文件命中率（由 rows 推导） | 拒答正确率（20 拒答题） |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Quillbox `context`（预算 1200） | 956.63 | 1.00× | 55.75 | 85.00% | 95.00% | 85.00%（`items.is_empty()` 严格口径） |
| grep 命中行 ±2 行窗口 | 4056.35 | 4.24× | 2.535 | 78.75% | 95.00% | —（核心报告未对该列统计） |
| grep 后读最多前 20 文件全文 | 6490.61 | 6.78× | 2.288 | 98.75% | 95.00% | 90.00%（零匹配文件口径） |

- **token 节省百分比（实测原值）**：相对 grep 读全文 **+85.26%**，相对 grep 行窗口 **+76.42%**（正值表示 Quillbox 节省 token；若为负值按源码约定如实表示更费 token，本组两项均为正）。
- **方法说明 `method_note` 原文（逐字引用自 `grep-bench.json`，未改动一个字）**：

> 纯 Rust 实现的递归子串匹配基线（语义等价于 grep -r -i 固定串命中后读取，不调用外部进程）。检索词 = 去虚词后强词（≥2 字符优先）前 3 个做 OR 并集；基线 1 返回命中行 ±2 行合并窗口（每文件最多 200 行，带 path:line 前缀）；基线 2 按匹配行数降序（同分按路径升序）读取最多前 20 个匹配文件的全文（grep_matched_files 记截断前的全部匹配文件数）；基线扫描范围为 .quillbox 下 docs/scripts/cards/archive（排除 index/logs/cache，防基线命中 Quillbox 自身编译日志）；evidence_hit：gold_substr 非空时任一子串出现在返回文本，为空时返回文本含任一强词（expect_absent 恒 false）；file_hit：基线实际返回材料对应的文件覆盖金标路径（qb 按 items 中的文件判定）；qb_absent_correct 采用严格口径 pack.items.is_empty()，grep_files_absent_correct 采用 grep 零匹配文件；evidence 命中率仅在非拒答题上平均，absent_correct 率仅在拒答题上平均，token/延迟均值在全部题上平均。

### 诚实结论与小语料划界（若 grep 胜出必须直说）

**在本 40 篇 / 179 块的小语料上，grep 在「单次本地扫描耗时」和「原文证据子串完整保留率」两项上明确胜出或追平 Quillbox，我们不回避这一事实：**

1. **证据子串覆盖率**：grep 读全文为 **98.75%**，高于 Quillbox context 的 **85.00%**（差值 +13.75 pp）；grep 行窗口为 78.75%（低于 Quillbox -6.25 pp）。
   - 注意两者的金标**文件**命中率其实完全相同（三者都是 95.00%，即 76/80 篇非拒答题都找到了含金标的文件）！
     Quillbox `evidence_hit` 只有 85% 的原因不是「没检索到文件」，而是 `context` 包在 1200 token 预算下把部分块压成了 **excerpt 截断或 locator（只给出处）**，导致金标文件虽然进了 `items`（`file_hit=true`），但具体证据子串被截在预算外或只剩 locator 没进 `text`。这是「预算内省 token」与「证据原文完整保留」之间的真实取舍。
2. **拒答表现接近**：grep 零文件匹配口径为 **90.00%**（18/20），Quillbox 严格 `items.is_empty()` 口径为 **85.00%**（17/20）——在纯字面强词匹配下，二者对「库里没有答案」的识别能力非常接近。
3. **本地扫描速度**：纯 Rust 子串 grep 扫描只要 **2.29–2.54 ms/题**（全量遍历 40 篇文本，无需索引维护），而 Quillbox context 组装（debug 构建）为 **55.75 ms/题**（约为其 24.4–22.0 倍）。
4. **但进入 LLM 的 token 成本差距巨大**：grep 读全文平均每题塞给模型 **6491 tokens**，是 Quillbox 的 **6.78 倍**（每题多消耗约 5534 个输入 token，Quillbox 节省 85.26%）。在真实 Agent 工作流里，LLM 读入这些上下文所需的 prefill 时间与 API 计费远高于本地 2.5 ms 的 grep 扫描时间；塞入 6.5 倍文本还会稀释模型注意力（lost in the middle）。

**建议的「小语料划界」表述（与 README 已知缺口及 `examples/eval/README.md` 诚实边界保持一致）**：

> **小语料划界建议措辞**：在小型、强关键词词面重合度高且单篇较短的语料（例如本评测 40 篇 / 179 块）上，
> 递归子串 grep 尤其是「grep 后读命中文件全文」在本地扫描延迟与原文证据子串完整率上完全可以追平甚至超过 Quillbox 上下文包；
> 此场景下不应宣称 Quillbox 检索质量碾压 grep。Quillbox 的核心增量价值是：
> ① 用恒定 token 预算把进入 LLM 的材料压缩 76%–85% 并保留行号级出处；
> ② 对多版本/同源文档做状态过滤（superseded/quarantine/never_inject）与时效核对；
> ③ 随语料篇数与篇幅增长（数千篇 / 数 GB，全文读入不可行时），grep 读全文的 token 与扫描成本近似线性膨胀，而 Quillbox 上下文预算保持有界。

**引用 README 与评测说明中的诚实边界原文（只读摘录，未修改原文档）**：

- 根 `README.md` 原文：**已知缺口（诚实登记）**：① 宽泛问句的 `confidence.low` 区分度仍可提升（I4）；② 80 线程 P95 目标 200ms 尚未全面达成（当前 185ms@Tantivy，旧 FTS5 483ms，I5）；③ 无 GitHub Actions CI（本地脚本全绿，CI 待接入）；④ 桌面端 GUI 自动化清单仍以手工+组件测试为主。
- `examples/eval/README.md` 原文：1. **检索命中 ≠ 端到端问答准确率**：`gold_substr` 只验证命中的片段里是否出现了目标关键事实字符串，并不自动判断一个 LLM 最后生成的回答是否通顺、完整或没有幻觉。`abstention` 的「拒答率」取决于评估器如何判定系统在无相关命中时是否表达「查无依据」（例如 `found=false` 或显式拒答标记）。
- `examples/eval/README.md` 原文：2. **不要与公开权威榜单横向对比**：这 100 题是自研、中文为主、规模适中的工程验收集，题目数量和领域分布都不同于 LongMemEval 等公开基准。不要把这里的 Recall@K / nDCG / 拒答率写成「超越某公开榜单 SOTA」的结论。
- `examples/eval/README.md` 原文：3. **分类间难度差异是刻意设计的**：`multi_doc` 一篇问题需要多篇证据同时进入前 K 条，召回难度天然高于单文档 `extraction`；`knowledge_update` 依赖索引同步后 `superseded` 状态过滤是否生效；`abstention` 的关键词与库内低重合是故意的（用于测试拒答而非强行命中）。

## 5. MCP 自身 schema token 账本实测

通过真实二进制 `quillbox-mcp.exe --schema-stats --profile <p> --json` 生成（汇总于 `mcp-schema-ledger.json`）：

| profile | 工具数 | schema 估算 tokens | 序列化字节数 | 占 200k 上下文窗口 | 4 项 annotations 完整 |
| --- | ---: | ---: | ---: | ---: | --- |
| `readonly` | 8 | 2547 | 8891 | 1.27% | true |
| `core` | 18 | 4832 | 16837 | 2.42% | true |
| `full` | 22 | 6108 | 21284 | 3.05% | true |

各分组 schema tokens 构成：

| profile | 检索 | 收容 | 治理 | 扩展体检 | 合计 |
| --- | ---: | ---: | ---: | ---: | ---: |
| `readonly` | 1504 | 234 | 809 | 0 | 2547 |
| `core` | 1504 | 1336 | 1992 | 0 | 4832 |
| `full` | 1504 | 1336 | 1992 | 1276 | 6108 |

`full` 档最占 schema token 的前 6 个工具（其余明细见 JSON `tools[]`）：

| 工具 | 分组 | schema tokens | 其中 description tokens | bytes |
| --- | --- | ---: | ---: | ---: |
| `quillbox_write_doc` | 收容 | 603 | 191 | 2092 |
| `quillbox_handoff` | 治理 | 521 | 101 | 1828 |
| `quillbox_recall` | 检索 | 485 | 131 | 1681 |
| `quillbox_hook_test` | 扩展体检 | 453 | 142 | 1583 |
| `quillbox_context` | 检索 | 380 | 163 | 1319 |
| `quillbox_propose` | 治理 | 307 | 160 | 1083 |

> 口径原文：`按 tools/list 单个工具 JSON 序列化后以 Quillbox token 估算口径（中文 1 字≈1 token，ASCII 4 字符≈1 token）估算；未计入 MCP 客户端额外包装开销，实际账单以客户端为准`

三档满足严格单调关系：`readonly`（2547）< `core`（4832）< `full`（6108）。即使全开 `full`（含 22 个工具及完整「何时不要用我」描述），schema 固定开销也仅占 200k 上下文窗口的 3.05%，属于合理且克制的常驻成本。

## 6. 真实进程级冒烟与质量门禁结果

### MCP stdio JSON-RPC 真实子进程冒烟（Python subprocess 逐行发帧、15 秒超时内 EOF 正常退出）

| 启动方式 | `tools/list` 工具数 | 验证项与结果 |
| --- | ---: | --- |
| `--profile readonly --path <临时项目>` | 8 | `quillbox_status` 正常返回；越权调用 `quillbox_write_doc` 返回 `isError=true` 且结构化 JSON `code="tool_not_in_profile"`，磁盘零写入 — **PASS** |
| 默认（不传 `--profile`） | 18 | `quillbox_status` 与 `quillbox_recall` 均正常返回 `isError=false` — **PASS** |
| `--profile full --path <临时项目>` | 22 | 默认 8000 token 预算内直接内联返回 `mcp_self`（`mcp_self.profiles.core.tool_count == 18`）；`review_queue`/`disk_ledger`/`hook_test` 均可调用 — **PASS** |
| 环境变量 `QUILLBOX_MCP_PROFILE=readonly` | 8 | 环境变量方式指定档位同样生效 — **PASS** |

以上 stdio 子进程 stdout 每一行均通过 `json.loads` 严格解析（协议纯净无混入日志），启动诊断均走 stderr；原始结果已存至 `smoke-evidence.json`。

### CLI 真实二进制端到端冒烟（33 项断言全部 PASS，详见 `smoke-evidence.json`）

- `qb doctor`（人类三段式与 `--json`）、`qb rules`（含 `--strict` 退出码与 `ok` 一致）、`qb disk`、`qb review-queue`、`qb mcp-schema` JSON 均合法无杂质。
- `qb hook test`：合规的危险拦截 PowerShell 脚本沙箱实测 `ok=true, exit=0`；恒 `exit 0` 漏放脚本实测 `ok=false, exit=1` 且 stdout 仍为纯 JSON；`--static-only` 返回 `executed=false`；非法 `--input` 在边界直接拒绝（非零退出、stdout 为空、stderr 中文提示）；在非 `.quillbox` 目录下无需 `--path` 也可直接 `hook test`。
- 完整治理链：`qb disk propose`（`clean_dirs`）→ 人执行 `qb approve <id>`（隔离移动 `node_modules`）→ `qb disk restore <batch>` 默认预演不动盘 → 加 `--yes` 真实恢复目录与文件；提案全程校验 `args_sha256` 绑定。
- `qb adopt` 默认拦截含密钥游离文件（留在原位），`--allow-secret` 显式放行；`qb verify` 写入 `verified_at` 并输出更新后 `Entry`；`qb handoff --goal ... --failed ... --save --sweep` 输出结构化 JSON，默认无参 `qb handoff` 输出仍为原 Markdown 原文。

### Rust 单测与 clippy

- `cargo test -p quillbox-mcp -p quillbox-cli --offline`（经 `scripts/cargo-msvc.ps1` 运行）：
  - `quillbox-mcp` lib：**25 项通过**（含原 14 项协议/工具测试 + schema 账本不变量 + 落盘 TTL/容量纯函数淘汰测试 + 11 项新行为测试）；
  - `quillbox-mcp` bin（`main.rs`）：**4 项通过**（启动参数与环境变量优先级、无效参数回退、all 账本模式）；
  - `quillbox-cli` bin（`qb`）：**7 项通过**（含原 `cli_recall_note_tests`、verify/review-queue/disk 流程、eval/bench 临时 vault 自动清理与 UTF-8 无 BOM 落盘、真实沙箱 hook test Gate 退出码）；
  - **合计 36 项，0 失败**。
- `cargo clippy -p quillbox-mcp -p quillbox-cli --all-targets --no-deps --offline -- -D warnings`：**0 警告通过**。
  - 说明：本 Agent 执行时 `quillbox-core`（当时声明 FROZEN、禁止本 Agent 修改）尚有 **21 条既存 clippy 告警**（如 `manual_div_ceil`、`doc_lazy_continuation`、`collapsible_if`、`unnecessary_cast`、`op_ref` 等），与 MCP/CLI 代码无关，已如实上报 orchestrator。
  - 收尾复核：orchestrator 已修复其中 19 条，仅余 2 条位于未改动的 `config.rs` / `reuse.rs`；`clippy -p quillbox-core -p quillbox-mcp -p quillbox-cli -p quillbox --lib --offline` 新增代码零警告。

## 7. 复现命令

```powershell
# 构建与测试（严格限定 -p 避免编译并行修改中的 src-tauri）
powershell -NoProfile -ExecutionPolicy Bypass -File e:\Quillbox\scripts\cargo-msvc.ps1 test -p quillbox-mcp -p quillbox-cli --offline
powershell -NoProfile -ExecutionPolicy Bypass -File e:\Quillbox\scripts\cargo-msvc.ps1 clippy -p quillbox-mcp -p quillbox-cli --all-targets --no-deps --offline -- -D warnings
powershell -NoProfile -ExecutionPolicy Bypass -File e:\Quillbox\scripts\cargo-msvc.ps1 build -p quillbox-cli -p quillbox-mcp --offline

# 100 题四路消融（写入 UTF-8 无 BOM JSON）
& E:\cargo-target\debug\qb.exe eval --dataset e:\Quillbox\examples\eval\golden.jsonl --vault e:\Quillbox\examples\eval\vault --ablation --json --out e:\Quillbox\docs\benchmarks\eval-ablation.json

# 100 题 grep 三方对照（预算 1200）
& E:\cargo-target\debug\qb.exe bench --dataset e:\Quillbox\examples\eval\golden.jsonl --vault e:\Quillbox\examples\eval\vault --budget 1200 --json --out e:\Quillbox\docs\benchmarks\grep-bench.json

# 三档 MCP schema 账本
& E:\cargo-target\debug\quillbox-mcp.exe --schema-stats --profile all --json
```

## 8. 同目录产物清单

| 文件 | 内容 |
| --- | --- |
| `eval-ablation.json` | 4 组消融完整 `EvalReport`（各含 100 条 `per_case` 逐题明细、校准分桶、三档统计、分段计时） |
| `grep-bench.json` | `GrepBenchReport` 完整 JSON（100 条 `rows` 逐题对照与 `method_note`） |
| `mcp-schema-ledger.json` | `core` / `readonly` / `full` 三档真实 `schema_stats` JSON |
| `smoke-evidence.json` | 真实 MCP stdio 子进程与 `qb` CLI 冒烟的结构化返回证据 |
| `README.md` | 本报告（由脚本直接从上述 JSON 提取数值生成） |
