export function loadJson<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return fallback;
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

export function saveJson(key: string, value: unknown): void {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // 存储不可用时静默降级
  }
}

export function getRecentQueries(): string[] {
  const list = loadJson<string[]>("qb_recent_queries", []);
  return Array.isArray(list) ? list.filter((x) => typeof x === "string").slice(0, 8) : [];
}

export function pushRecentQuery(q: string): string[] {
  const trimmed = q.trim();
  const next = trimmed
    ? [trimmed, ...getRecentQueries().filter((x) => x !== trimmed)].slice(0, 8)
    : getRecentQueries();
  saveJson("qb_recent_queries", next);
  return next;
}

export interface SavedQuery {
  label: string;
  query: string;
}

export function getSavedQueries(): SavedQuery[] {
  const list = loadJson<SavedQuery[]>("qb_saved_queries", []);
  return Array.isArray(list)
    ? list.filter((x) => x && typeof x.query === "string" && typeof x.label === "string").slice(0, 12)
    : [];
}

export function saveQueryItem(label: string, query: string): SavedQuery[] {
  const item = { label: label.trim() || query.trim(), query: query.trim() };
  if (!item.query) return getSavedQueries();
  const next = [item, ...getSavedQueries().filter((x) => x.query !== item.query)].slice(0, 12);
  saveJson("qb_saved_queries", next);
  return next;
}

export function removeSavedQuery(label: string): SavedQuery[] {
  const next = getSavedQueries().filter((x) => x.label !== label);
  saveJson("qb_saved_queries", next);
  return next;
}

export function getRecentProjects(): string[] {
  const list = loadJson<string[]>("qb_recent_projects", []);
  return Array.isArray(list) ? list.filter((x) => typeof x === "string").slice(0, 5) : [];
}

export function pushRecentProject(path: string): string[] {
  const next = [path, ...getRecentProjects().filter((x) => x !== path)].slice(0, 5);
  saveJson("qb_recent_projects", next);
  return next;
}

export function removeRecentProject(path: string): string[] {
  const next = getRecentProjects().filter((x) => x !== path);
  saveJson("qb_recent_projects", next);
  return next;
}
