# 企业 / OPC / 教务 / 个人 / 智能体长线任务 —— 痛点研究、能力缺口与前瞻设计（2026-12-29）

> 目的：面向「企业真实业务、多项目管理、学校真实教务、个人日常办公、智能体长线开发（数月至数年大型复杂复合任务）」给出**有依据的痛点清单 → Quillbox 能力缺口 → 可执行的后续设计与测试扩展**。
> 依据：本轮联网调研（来源链接见文末与 `docs/RESEARCH.md`）、三场景实测（`showcase/EVALUATION.md`）以及 Quillbox 现有代码/测试。所有外部结论均标注来源，产品设计为 Quillbox 推断。

## 1. 五大场景痛点地图（调研 + 实测）

### 1.1 智能体长线开发（数周~数年复合任务）
| 痛点 | 证据/来源 | Quillbox 现状 | 缺口 |
| --- | --- | --- | --- |
| 上下文爆炸与「中间迷失」：长任务 30+ 轮后忘记目标/约束、重复劳动 | 长程 Agent 上下文管理；agentmemory「跨会话丢失上下文而不膨胀窗口」 | `qb context` 预算包 + `qb handoff` + `qb preflight` | 无自动会话摘录→卡片沉淀；无子任务/子代理隔离的记忆边界 |
| 记忆冲突/时效：旧状态与新决策并存，向量库把「住上海/搬北京」同时召回 | 18 个开源 Agent 记忆项目（双时态/推理图谱需求） | `superseded` 排他 + 双时态 `as_of` + `lint polarity-conflict` + 卡片 supersede | 无自动冲突消解提案；无「工作记忆 vs 长期记忆」分层策略（研究指出最常见失败是把工作记忆塞进长期库） |
| 多智能体/多工具状态断层：换客户端/换 Agent 后进度断裂；多会话并发覆盖文件 | 多 Agent 管理系统观察（T3 Code/Paseo 等）；企业 Agent 治理盘点 | `COORDINATION` 约定 + `proposal-approval` + `handoff`；场景1/3 实测 | 无区域锁/所有权租约（file lock + owner + TTL）；无跨 Agent task ledger；无成本/额度计量 |
| 记忆只增不减变噪音；检索结果不可信/不可被 Agent 直接复用 | agentmemory 评论；36kr LLM Wiki（检索内容不可信/不可用） | `usage`+Hebbian 衰减、`confidence`（本轮修复为尺度鲁棒）、`explain`、`chunk_hash`、`manifest` | 无定期 consolidate/摘要任务；无置信度驱动的自动复核/回退策略；无「引自原文」防幻觉校验命令 |

### 1.2 企业真实业务 & 多项目管理
| 痛点 | 证据/来源 | 现状 | 缺口 |
| --- | --- | --- | --- |
| 知识孤岛：文档静态、脱离语境、项目结束即沉睡；跨工具（飞书/Drive/邮件/IM）分散 | Atlassian Rovo 企业知识孤岛；2027 AI 项目管理「知识被存储却没被激活」；Databricks Unity Ontology「context silos are new data silos」 | 单项目 `.quillbox/` + 全局库 `promote` + `export .qbpkg` | 无跨项目联邦检索/工作区（workspace）概念；无连接器导入（飞书/Confluence/Notion/邮箱/IM） |
| Agent 治理：数十~数百 Agent 时，谁能访问什么数据/调什么工具/改了什么不可追溯 | 2026 企业级 AI Agent 盘点（Agent 成为需治理的数字资产） | MCP 只读/写分级、无 approve 工具、提案台账、`audit` | 无主体身份/角色（RBAC）、按项目的权限域、导出到 SIEM 的审计流、工具调用配额 |
| 权限与隐私：动态权限、敏感数据（PII/密钥）外泄 | 2026 AI 知识库避坑指南（业务/法务/IT 共治、标签与检索同步） | `privacy::scan_secrets/pii`、`redact`、`promote --redact` | 无字段级密级标签、无导出/共享审批流（提案类型未覆盖 export/promote）、无密钥轮换提醒 |
| 知识更新/过时：旧文档未编译、检索到过时结论 | 企业 Agent 案例（提示一批未编译旧文档） | `stale-index`、`expired`、`superseded`、`near-duplicate`、`manifest`、`preflight` | 无定期「知识体检报告」订阅/趋势图；无评估集（RAG eval）与回归门槛 |

### 1.3 学校真实教务（场景 3 实测放大）
| 痛点 | 证据/来源 | 实测/缺口 |
| --- | --- | --- |
| 排课：新高考 3+1+2 产生 ≥12 种选科组合，走班使「教师-教室-时间」三维升级为多维；调课牵一发动全身 | 2026 民办学校排课选型、校宝/爱耕云等排课痛点文 | 场景 3 用贪心生成 36 班 1440 节（0 冲突）；**缺约束求解器（分层走班/连堂/教师雷点/场地）与调代课流程** |
| 选课走班、考务、成绩统计、学籍异动靠 Excel/纸质，跨学期数据滞后 | 重庆某完中教务案例（排课加班一周、选课一周、成绩统计 3-4 天） | 场景 3 已做 24 场次/12776 座位/828 监考（回避 0 违规）/成绩分析；**缺审签流（异动/缓考/复核）与家校通知** |
| 教师负担：职称材料、继续教育、班主任年限核对耗时；智慧校园「不会用反增负担」 | 职评改革文件要点；智慧校园落地吐槽 | `title_assistant` 规则引擎可算缺口与得分；**缺政策年度版本化、批量申报材料生成、公示与申诉留痕** |
| 收费/资助/书单公示与审计；多角色（教务/班主任/教师/财务/团委/党务/学生）权限 | 教财〔2020〕5 号；团/党发展细则 | 收费 7020 行逐行守恒；**缺 RBAC、收费/资助审批、退费流程、电子签章** |

### 1.4 个人日常办公 & OPC（一人公司）
| 痛点 | 证据/来源 | 现状/缺口 |
| --- | --- | --- |
| 工具碎片化：笔记/待办/网盘/聊天/邮件各自为政，无法回答「为何保存、关联什么、何时用」 | 记录文档选购指南 2026；PKM 研究 | Markdown 本地库 + 检索已具备；**缺收件箱（inbox）/每日回顾/任务看板、剪藏入口（浏览器/微信/邮件/PDF）** |
| OPC 角色全包：获客、交付、客服、财务、合规一人扛；60% 认为获客最难，现金流/税务/售后不能省 | OPC 真相与门槛；腾讯云 OPC 白皮书（80% AI+20% 品味） | 可做项目/客户/合同/发票模板与检索；**缺客户 CRM 轻模板、账期提醒、周报月报生成、合同/发票合规清单** |
| 长时间项目/副业：多项目并行、资料散落导致「想不起来」；需要能跨月/跨年的记忆与复盘 | 2027 AI 项目管理；PKM 评论 | 跨项目全局库 promote、handoff；**缺年度归档/复盘模板、多项目仪表盘、定时巡检提醒** |

## 2. Quillbox 顶层差距归纳（按优先级）
- **P0（可信底座）**：① 脱离 SQLite → **已完成**：Tantivy 单引擎（见 `docs/STORAGE_ENGINE.md`；场景 3 索引 14.5MB→1.3MB，场景 1 188MB→16MB，场景 2 272MB→64MB）；② 置信度公式校准（**已完成**：尺度鲁棒 margin+HHI 集中度）；③ 多进程/多线程并发读写与增量同步（**已完成**：进程级共享 Engine + `.qb-engine-commit` 令牌跨进程刷新 + 提交后释放写锁 + soft_dirty）；④ 数据迁移/兼容与恢复（**已完成**：旧 `.db` 自动忽略、新索引缺失/损坏自动重建，T4/T7 回归）。
- **P1（长线协同）**：⑤ 工作区（workspace）与多项目联邦检索/跨项目 promote 审批；⑥ 多智能体任务台账 + 区域锁/租约（agent ownership）；⑦ 定期 consolidate/体检报告（周报/月报/过期/冲突/置信度）；⑧ 角色/权限域与审计导出。
- **P2（场景产品化）**：⑨ 教务域包（排课约束求解 sidecar、考务编排、职评、收费/党群表单）；⑩ 个人/OPC 域包（inbox、客户/合同/发票台账、周月报）；⑪ 连接器/剪藏插件（飞书/Confluence/Notion/邮箱/浏览器/PDF/Office 抽取）；⑫ 可选本地小参数向量模型 sidecar 做语义补充，与 BM25/RRF 混合。

## 3. 未来趋势（2027+）前瞻设计
1. **Harness / Context Engineering 成为一等公民**：模型外层的 guides/sensors/预算/评估决定可靠性 → Quillbox 继续做「outer harness 的文档与知识控制面」：preflight 门禁、handoff、explain/confidence、审计、提案-批准。
2. **Agent 治理与身份**：企业会像管员工一样管 Agent（谁、能看什么、改了什么、花了多少）→ 需要 per-agent identity、capability manifest、用量/成本计量、审计流导出。
3. **记忆成为可验证资产**：来源引用、时效/双时态、冲突消解、可回滚；向量不再是唯一答案，**混合检索（BM25 + 图谱/PPR + 可选向量）+ 置信度** 成为主流。
4. **本地优先 + 端侧小模型**：隐私与离线驱动；小模型做 query 改写/重排/摘要，规则与索引保证确定性；Quillbox 的本地索引 + 可插拔模型 sidecar 适配此趋势。
5. **知识即代码（Docs-as-Code）+ 结构化元数据**：Markdown+frontmatter 继续作为事实源，可 diff、可评审、可审计；工具互操作走 MCP/ACP 等协议。
6. **多模态与连接器**：PDF/Office/图片/音视频转写进入统一知识层；需要可替换的抽取流水线与来源溯源。

## 4. 扩展复杂测试场景规划（对应第 5 项）
在既有 3 个 showcase 场景与 88 项单测之外，新增/扩展以下自动化与场景夹具：
| 编号 | 场景/测试 | 覆盖 |
| --- | --- | --- |
| T1 | **多年长线项目时间旅行**（2024→2027 文档生命周期：创建/续期/过期/替代/归档/恢复/清理，`as_of` 历史检索） | 生命周期 + 双时态 + 旧结论不复活 |
| T2 | **多项目与全局库**（两个项目 promote/冲突/同名覆盖/supersede 改写/全局 lint/handoff） | 多项目管理、跨项目复用 |
| T3 | **多智能体并发与交接**（模拟 4 个会话/2 个 Agent 交替写同一项目：handoff、stale 检测、提案-批准、并发锁） | 长线协同与人机缰绳 |
| T4 | **企业治理**（密钥/PII 脱敏、导出 `.qbpkg` 白名单、审计重建、manifest 漂移自愈、索引损坏重建） | 审计/安全/恢复 |
| T5 | **学校教务全流程**（36 班/320 教师/选科走班/考务/职评/收费/党群，数据一致性 + 容量压测） | 真实业务规模（已在 `showcase/03-high-school`，扩展回归脚本） |
| T6 | **个人/OPC 年度台账**（客户/合同/发票/周月报模板 + 检索问答 + 提醒） | 个人办公与一人公司 |
| T7 | **存储引擎迁移回归**（旧 SQLite 索引 → 新 Tantivy 自动重建；重启/多线程并发/混合读写基准对比） | 第 3 项改造验收 |

> 落地状态（2026-12-30）：**T1–T4、T7 已落地并全绿**（`crates/quillbox-core/tests/long_horizon.rs`，5 项：多年生命周期/双时态/回收站恢复、多项目 promote + `.qbpkg` 往返、交接 + 提案拒绝/批准 + 审计、密钥/PII 脱敏共享 + 索引自愈、8 线程并发读 + 重开持久化）；T5 已有实证（`showcase/03-high-school` + 新引擎 Tantivy 容量基准）；T6 作为下一迭代 showcase 模板（见 `docs/BACKLOG.md` §K）。

## 5. 参考来源（本轮联网调研，2026-12-29）
- 长程 Agent 上下文管理：<https://m.blog.csdn.net/weixin_29095049/article/details/170016279>
- 18 个开源 Agent 记忆项目 2026 全景：<https://cloud.tencent.com/developer/article/2797031>
- 从零开发 Agent 长期记忆 12 类生产故障：<https://m.blog.csdn.net/weixin_35774598/article/details/168978025>
- 上下文窗口装不下的长期项目（工作/长期记忆分层）：<https://www.cloud.tencent.com/developer/article/2762003>
- agentmemory（跨会话记忆痛点）：<https://www.agent-memory.dev/>
- 多 Agent 管理系统观察（多客户端状态断裂/并发覆盖）：<https://m.toutiao.com/article/7724546784055312946/>
- 2027 AI 项目管理新方向（知识不再沉睡）：<https://m.sohu.com/a/1117775716_100062024>
- 2026 企业级 AI Agent 应用盘点（Agent 治理）：<https://www.thinkingai.cn/blog/enterprise-ai-agent-applications-scenarios/>
- Atlassian Rovo 与企业知识孤岛：<https://community.atlassian.com/forums/discussion/3007688/what-is-atlassian-rovo>
- Databricks Unity Ontology（context silos）：<https://aihot.virxact.com/items/f3etug4p23hjwaxknmn1n0rmm>
- 2026 AI 企业知识库实施避坑指南：<https://blog.csdn.net/weixin_33525298/article/details/170259188>
- 学校教务系统痛点（重庆某完中案例）：<http://www.redso.com.cn/cases/software-145.html>
- 2026 民办学校排课软件选型（走班多维约束）：<https://m.sohu.com/a/1077323564_122371465/>
- 排课难在哪（调课/教师诉求/沟通成本）：<https://m.163.com/dy/article/KR6P862G0556DYFF.html>
- 智慧校园痛点与落地吐槽：<https://www.finebi.com/blog/article/68baaf5128946ecca864dd82>
- OPC 真相与门槛：<https://m.toutiao.com/a7716758458938163755/>
- 腾讯云 2026 WorkBuddy OPC 白皮书：<https://m.renrendoc.com/paper/541441201.html>
- 2026 个人知识管理应用与误区：<https://hovernotes.io/zh/blog/personal-knowledge-management-software>、<https://worktile.com/solution-1/archives/97870>
- Tantivy vs Lucene / Rust 全文检索：<https://m.blog.csdn.net/gitblog_00947/article/details/151505850>
- SQLite FTS5 性能与定位（对照）：<https://m.toutiao.com/article/7697515099002520098/>、<https://blog.csdn.net/weixin_29722783/article/details/167864089>
