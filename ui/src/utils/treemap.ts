export interface TreemapInput {
  id: string;
  value: number;
}

export interface TreemapRect {
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

interface AreaItem {
  id: string;
  area: number;
  index: number;
}

interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

function worstRatio(row: AreaItem[], side: number): number {
  if (row.length === 0 || side <= 0) return Number.POSITIVE_INFINITY;
  let sum = 0;
  let maxA = 0;
  let minA = Number.POSITIVE_INFINITY;
  for (const r of row) {
    sum += r.area;
    if (r.area > maxA) maxA = r.area;
    if (r.area < minA) minA = r.area;
  }
  if (sum <= 0 || minA <= 0) return Number.POSITIVE_INFINITY;
  const s2 = side * side;
  return Math.max((s2 * maxA) / (sum * sum), (sum * sum) / (s2 * minA));
}

/** 确定性 squarified treemap：互不重叠、严格落在画布内，面积与 value 成正比。 */
export function computeTreemap<T extends TreemapInput>(
  items: T[],
  width: number,
  height: number,
): TreemapRect[] {
  if (width <= 0 || height <= 0) return [];
  const positive = items
    .map((it, index) => ({ id: it.id, value: Number(it.value) || 0, index }))
    .filter((it) => it.value > 0);
  if (positive.length === 0) return [];

  const totalValue = positive.reduce((acc, it) => acc + it.value, 0);
  const totalArea = width * height;
  const sorted = [...positive].sort((a, b) => b.value - a.value || a.index - b.index);
  const queue: AreaItem[] = sorted.map((it) => ({
    id: it.id,
    area: (it.value / totalValue) * totalArea,
    index: it.index,
  }));

  const rects: Array<{ id: string; box: Box; index: number }> = [];
  let remaining: Box = { x: 0, y: 0, w: width, h: height };
  let row: AreaItem[] = [];

  const flushRow = () => {
    if (row.length === 0) return;
    const rowArea = row.reduce((s, r) => s + r.area, 0);
    if (remaining.w <= remaining.h) {
      const colW = remaining.h > 0 ? rowArea / remaining.h : 0;
      let cy = remaining.y;
      for (const r of row) {
        const rh = colW > 0 ? r.area / colW : 0;
        rects.push({ id: r.id, index: r.index, box: { x: remaining.x, y: cy, w: colW, h: rh } });
        cy += rh;
      }
      remaining = {
        x: remaining.x + colW,
        y: remaining.y,
        w: Math.max(0, remaining.w - colW),
        h: remaining.h,
      };
    } else {
      const rowH = remaining.w > 0 ? rowArea / remaining.w : 0;
      let cx = remaining.x;
      for (const r of row) {
        const rw = rowH > 0 ? r.area / rowH : 0;
        rects.push({ id: r.id, index: r.index, box: { x: cx, y: remaining.y, w: rw, h: rowH } });
        cx += rw;
      }
      remaining = {
        x: remaining.x,
        y: remaining.y + rowH,
        w: remaining.w,
        h: Math.max(0, remaining.h - rowH),
      };
    }
    row = [];
  };

  while (queue.length > 0) {
    const next = queue[0];
    const side = Math.min(remaining.w, remaining.h);
    if (row.length === 0 || worstRatio([...row, next], side) <= worstRatio(row, side)) {
      row.push(queue.shift()!);
    } else {
      flushRow();
    }
  }
  flushRow();

  rects.sort((a, b) => a.index - b.index);
  return rects.map((r) => ({
    id: r.id,
    x: r.box.x,
    y: r.box.y,
    w: r.box.w,
    h: r.box.h,
  }));
}

export function colorForItem(
  item: { id?: string; tier?: string; age_days?: number },
  colorBy: "tier" | "age",
): string {
  if (colorBy === "age") {
    const age = item.age_days ?? 0;
    if (age <= 7) return "#5b8fb9";
    if (age <= 30) return "#7f9f8b";
    if (age <= 90) return "#c9a25e";
    if (age <= 180) return "#c47c4c";
    return "#a8523d";
  }
  switch (item.tier) {
    case "safe":
      return "#3c8c6e";
    case "confirm":
      return "#c28d2b";
    case "protected":
      return "#bdb6a8";
    case "other":
      return "#d8d2c4";
    default:
      return "#8f99a8";
  }
}
