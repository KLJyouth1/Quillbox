export interface HighlightSegment {
  text: string;
  hit: boolean;
}

const CN_STOP_CHARS = new Set(["的", "了", "在", "和", "与", "或", "请", "帮", "我", "吗", "呢"]);

/** 从查询中提取高亮词：英文按词（过滤单字母虚词），中文保留整词与二字词，长词优先。 */
export function tokenizeQuery(query: string): string[] {
  const raw = query.match(/[A-Za-z0-9_][A-Za-z0-9_.:/-]*|[\u4e00-\u9fff]+/g) ?? [];
  const terms: string[] = [];
  const seen = new Set<string>();
  const push = (t: string) => {
    const v = t.trim().toLowerCase();
    if (v && !seen.has(v)) {
      seen.add(v);
      terms.push(v);
    }
  };

  for (const token of raw) {
    if (/^[\u4e00-\u9fff]+$/.test(token)) {
      if (token.length === 1) {
        if (!CN_STOP_CHARS.has(token)) push(token);
      } else if (token.length === 2) {
        push(token);
      } else {
        push(token);
        for (let i = 0; i < token.length - 1; i++) push(token.slice(i, i + 2));
        if (token.length <= 3) {
          for (const ch of token) if (!CN_STOP_CHARS.has(ch)) push(ch);
        }
      }
    } else if (token.length >= 2) {
      push(token);
    }
  }
  return terms;
}

/**
 * 纯函数高亮切分：重叠候选区间按「长度优先（同长起点靠前者优先）」接受，
 * 再按原文位置合并相邻命中，确保 segments.map(s => s.text).join("") === 原文。
 * 返回纯文本片段，由 React <mark> 渲染，绝不拼接 HTML。
 */
export function splitHighlight(text: string, terms: string[]): HighlightSegment[] {
  if (!text) return [{ text: "", hit: false }];
  const cleaned = Array.from(
    new Set(terms.map((t) => t.trim().toLowerCase()).filter((t) => t.length > 0)),
  ).sort((a, b) => b.length - a.length || a.localeCompare(b));

  if (cleaned.length === 0) return [{ text, hit: false }];

  const lower = text.toLowerCase();
  const accepted: Array<{ start: number; end: number }> = [];

  const overlaps = (s: number, e: number) =>
    accepted.some((r) => s < r.end && e > r.start);

  for (const term of cleaned) {
    let from = 0;
    while (from <= lower.length - term.length) {
      const idx = lower.indexOf(term, from);
      if (idx === -1) break;
      const end = idx + term.length;
      if (!overlaps(idx, end)) accepted.push({ start: idx, end });
      from = end;
    }
  }

  if (accepted.length === 0) return [{ text, hit: false }];

  accepted.sort((a, b) => a.start - b.start || a.end - b.end);
  const merged: Array<{ start: number; end: number }> = [];
  for (const r of accepted) {
    const last = merged[merged.length - 1];
    if (last && r.start <= last.end) last.end = Math.max(last.end, r.end);
    else merged.push({ ...r });
  }

  const out: HighlightSegment[] = [];
  let cursor = 0;
  for (const r of merged) {
    if (r.start > cursor) out.push({ text: text.slice(cursor, r.start), hit: false });
    out.push({ text: text.slice(r.start, r.end), hit: true });
    cursor = r.end;
  }
  if (cursor < text.length) out.push({ text: text.slice(cursor), hit: false });
  return out;
}
