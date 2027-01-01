import { humanBytes } from "../api";
import { Icon } from "./Icon";

interface SkippedEntry {
  path: string;
  reason: string;
}

function asPath(v: unknown): string {
  if (typeof v === "string") return v;
  if (Array.isArray(v)) return String(v[0] ?? "");
  if (v && typeof v === "object") {
    const o = v as Record<string, unknown>;
    return String(o.path ?? o.rel_path ?? o.from ?? "");
  }
  return String(v ?? "");
}

function parseSkipped(list: unknown): SkippedEntry[] {
  if (!Array.isArray(list)) return [];
  return list.map((item) => {
    if (Array.isArray(item)) return { path: String(item[0] ?? ""), reason: String(item[1] ?? "") };
    if (item && typeof item === "object") {
      const o = item as Record<string, unknown>;
      return {
        path: String(o.path ?? o.rel_path ?? o.from ?? ""),
        reason: String(o.reason ?? ""),
      };
    }
    return { path: String(item ?? ""), reason: "" };
  });
}

function parsePurged(list: unknown): Array<{ path: string; bytes: number }> {
  if (!Array.isArray(list)) return [];
  return list.map((item) => {
    if (Array.isArray(item)) return { path: String(item[0] ?? ""), bytes: Number(item[1] ?? 0) };
    if (item && typeof item === "object") {
      const o = item as Record<string, unknown>;
      return {
        path: String(o.rel_path ?? o.path ?? o.name ?? ""),
        bytes: Number(o.bytes ?? o.size ?? 0),
      };
    }
    return { path: String(item ?? ""), bytes: 0 };
  });
}

function isSecretReason(reason: string): boolean {
  return /密钥|凭据|secret|credential/i.test(reason);
}

export function ProposalPreview({
  kind,
  preview,
  previewSummary,
}: {
  kind: string;
  preview: any;
  previewSummary?: string;
}) {
  const pv = preview ?? {};
  const summaryBar = previewSummary ? (
    <div className="preview-summary">{previewSummary}</div>
  ) : null;

  if (kind === "gc") {
    const trashed: string[] = Array.isArray(pv.trashed) ? pv.trashed.map(asPath) : [];
    const skipped = parseSkipped(pv.skipped);
    return (
      <section className="preview-section" aria-label="GC 预演">
        {summaryBar}
        {trashed.length === 0 && skipped.length === 0 ? (
          <div className="preview-empty">本次预演没有符合清理条件的过期文件</div>
        ) : (
          <div className="preview-two-col">
            <div className="preview-pane">
              <div className="preview-pane-head">
                将移入回收站 <strong>{trashed.length}</strong> 个
              </div>
              {trashed.length === 0 ? (
                <div className="preview-empty sm">无待移入回收站的文件</div>
              ) : (
                <ul className="path-list">
                  {trashed.map((p, i) => (
                    <li className="mono" key={`${p}-${i}`} title={p}>
                      {p}
                    </li>
                  ))}
                </ul>
              )}
            </div>
            <div className="preview-pane">
              <div className="preview-pane-head">
                跳过 <strong>{skipped.length}</strong> 个
              </div>
              {skipped.length === 0 ? (
                <div className="preview-empty sm">没有被跳过的文件</div>
              ) : (
                <div className="tbl-wrap preview-scroll">
                  <table className="tbl">
                    <thead>
                      <tr>
                        <th>文件路径</th>
                        <th>跳过原因</th>
                      </tr>
                    </thead>
                    <tbody>
                      {skipped.map((s, i) => (
                        <tr key={`${s.path}-${i}`}>
                          <td className="mono">{s.path}</td>
                          <td>{s.reason || "—"}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </div>
          </div>
        )}
      </section>
    );
  }

  if (kind === "trash_purge") {
    const purged = parsePurged(pv.purged);
    const freed = Number(pv.freed ?? pv.freed_bytes ?? purged.reduce((s, p) => s + p.bytes, 0)) || 0;
    const kept = Number(pv.kept ?? 0) || 0;
    return (
      <section className="preview-section" aria-label="清空回收站预演">
        {summaryBar}
        <div className="danger-banner">
          <Icon name="alert" size={16} />
          <strong>永久删除操作 · 清空后不可从 Quillbox 恢复</strong>
        </div>
        <div className="purge-figures">
          <div className="fig-box">
            <div className="fig-label">预计释放空间</div>
            <div className="fig-value mono">{humanBytes(freed)}</div>
          </div>
          <div className="fig-box">
            <div className="fig-label">将永久删除</div>
            <div className="fig-value mono">{purged.length} 个文件</div>
          </div>
          <div className="fig-box">
            <div className="fig-label">保留文件数</div>
            <div className="fig-value mono">{kept} 个</div>
          </div>
        </div>
        {purged.length > 0 ? (
          <div className="tbl-wrap preview-scroll">
            <table className="tbl">
              <thead>
                <tr>
                  <th>将删除的路径</th>
                  <th className="right">大小</th>
                </tr>
              </thead>
              <tbody>
                {purged.map((p, i) => (
                  <tr key={`${p.path}-${i}`}>
                    <td className="mono">{p.path}</td>
                    <td className="mono right">{humanBytes(p.bytes)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        ) : (
          <div className="preview-empty">回收站当前没有可永久删除的文件</div>
        )}
      </section>
    );
  }

  if (kind === "adopt_all") {
    const moved: Array<{ from: string; to: string; id: string }> = Array.isArray(pv.moved)
      ? pv.moved.map((m: any) => ({
          from: String(m?.from ?? ""),
          to: String(m?.to ?? ""),
          id: String(m?.id ?? ""),
        }))
      : [];
    const skipped = parseSkipped(pv.skipped);
    return (
      <section className="preview-section" aria-label="收编预演">
        {summaryBar}
        {moved.length === 0 && skipped.length === 0 ? (
          <div className="preview-empty">当前无待收编的游离产物</div>
        ) : (
          <>
            <div className="preview-pane-head">将收编移动 {moved.length} 个</div>
            {moved.length > 0 && (
              <div className="tbl-wrap preview-scroll">
                <table className="tbl">
                  <thead>
                    <tr>
                      <th>原位置 from</th>
                      <th />
                      <th>收编到 to</th>
                    </tr>
                  </thead>
                  <tbody>
                    {moved.map((m, i) => (
                      <tr key={`${m.from}-${i}`}>
                        <td className="mono">{m.from}</td>
                        <td className="muted">→</td>
                        <td className="mono">{m.to}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
            <div className="preview-pane-head" style={{ marginTop: 12 }}>
              跳过 {skipped.length} 个
            </div>
            {skipped.length > 0 && (
              <div className="tbl-wrap">
                <table className="tbl">
                  <tbody>
                    {skipped.map((s, i) => {
                      const secret = isSecretReason(s.reason);
                      return (
                        <tr key={`${s.path}-${i}`} className={secret ? "row-warn-bg" : ""}>
                          <td className="mono" style={{ width: "45%" }}>{s.path}</td>
                          <td>
                            {secret ? (
                              <span className="secret-block">
                                <Icon name="shield" size={14} />
                                <strong>密钥保护拦截（原文件未动）</strong>
                                <span className="muted"> · {s.reason}</span>
                              </span>
                            ) : (
                              s.reason
                            )}
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            )}
          </>
        )}
      </section>
    );
  }

  if (kind === "cache_clean") {
    const freed = Number(pv.freed_bytes ?? pv.freed ?? 0) || 0;
    return (
      <section className="preview-section" aria-label="缓存清理预演">
        {summaryBar}
        <div className="card cache-card">
          <div className="kv" style={{ gridTemplateColumns: "110px minmax(0, 1fr)" }}>
            <dt>缓存目录</dt>
            <dd className="mono">{String(pv.dir ?? ".quillbox/cache")}</dd>
            <dt>预计释放</dt>
            <dd className="mono strong">{humanBytes(freed)}</dd>
            <dt>说明</dt>
            <dd>.quillbox/cache 为可重建临时区，清理后由索引与同步按需重建，不影响真源文档。</dd>
          </div>
        </div>
      </section>
    );
  }

  if (kind === "clean_dirs") {
    const items: any[] = Array.isArray(pv.items) ? pv.items : [];
    const skipped = parseSkipped(pv.skipped);
    const totalBytes = items.reduce((sum, it) => sum + (Number(it?.bytes) || 0), 0);
    return (
      <section className="preview-section" aria-label="目录隔离预演">
        {summaryBar}
        <div className="preview-pane-head">
          将隔离移动的目录 <span className="muted">（{items.length} 个）</span>
        </div>
        {items.length === 0 ? (
          <div className="preview-empty sm">当前没有可隔离移动的目录</div>
        ) : (
          <div className="tbl-wrap preview-scroll">
            <table className="tbl clean-dirs-tbl">
              <thead>
                <tr>
                  <th>已选</th>
                  <th>相对路径</th>
                  <th>档位</th>
                  <th className="right">大小</th>
                  <th>闲置</th>
                  <th>理由</th>
                </tr>
              </thead>
              <tbody>
                {items.map((it, i) => {
                  const tier = String(it?.tier ?? "confirm");
                  return (
                    <tr key={`${String(it?.path ?? i)}-${i}`}>
                      <td>
                        <span className="static-check" title="预演已选">
                          <Icon name="check" size={13} />
                        </span>
                      </td>
                      <td className="mono">{String(it?.path ?? "")}</td>
                      <td>
                        {tier === "safe" ? (
                          <span className="chip tiny ok">safe 纯缓存</span>
                        ) : tier === "confirm" ? (
                          <span className="chip tiny warn">confirm 需确认</span>
                        ) : (
                          <span className="chip tiny neutral">{tier}</span>
                        )}
                      </td>
                      <td className="mono right">{humanBytes(Number(it?.bytes ?? 0))}</td>
                      <td className="mono">闲置 {Math.round(Number(it?.age_days ?? 0))} 天</td>
                      <td>{String(it?.reason ?? "")}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
        <div className="clean-sum">
          合计 <strong className="mono">{humanBytes(totalBytes)}</strong>
          <span className="muted"> · 批准后只做同盘 rename 移入 .quillbox/trash/env-* 隔离区（秒级、可一键恢复），不永久删除</span>
        </div>

        <div className="preview-pane-head" style={{ marginTop: 14 }}>
          安全规则跳过/拒绝的目录 <span className="muted">（{skipped.length} 个）</span>
        </div>
        {skipped.length > 0 ? (
          <>
            <div className="protect-note">
              <Icon name="shield" size={14} /> 保护规则已生效：以下目录未被纳入本次清理，将保持原样。
            </div>
            <div className="tbl-wrap preview-scroll">
              <table className="tbl">
                <thead>
                  <tr>
                    <th>路径</th>
                    <th>保护 / 拦截理由</th>
                  </tr>
                </thead>
                <tbody>
                  {skipped.map((s, i) => (
                    <tr key={`${s.path}-${i}`}>
                      <td className="mono" style={{ width: "42%" }}>{s.path}</td>
                      <td>{s.reason || "安全规则保护"}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </>
        ) : (
          <div className="preview-empty sm">本次无被安全规则拦截跳过的目录</div>
        )}
      </section>
    );
  }

  return (
    <section className="preview-section" aria-label="通用预演">
      {summaryBar}
      <pre className="code-box mono">{JSON.stringify(preview ?? {}, null, 2)}</pre>
    </section>
  );
}
