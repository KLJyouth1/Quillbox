import { useEffect, useState } from "react";
import type { Entry, Stray, TrashItem } from "../types";
import { useListNav } from "../hooks/useListNav";
import { FileList, StrayPanel, TrashPanel } from "./Panels";
import { Icon } from "./Icon";

type Toast = (msg: string, isError?: boolean) => void;

export interface FilesViewProps {
  entries: Entry[];
  strays: Stray[];
  trash: TrashItem[];
  subView: "files" | "strays" | "trash";
  onSubViewChange: (s: "files" | "strays" | "trash") => void;
  statusFilter: string | null;
  expiredOnly: boolean;
  query: string;
  onQueryChange: (q: string) => void;
  selectedId: string | null;
  onSelect: (id: string) => void;
  onOpen: (id: string) => void;
  onPeek: (items: Array<{ id: string; title: string; sub: string; kind?: string }>, index: number) => void;
  onSync: () => Promise<void> | void;
  onRefresh: () => Promise<void> | void;
  syncing?: boolean;
  toast: Toast;
}

export function FilesView(props: FilesViewProps) {
  const { entries, subView, selectedId } = props;
  const [activeIndex, setActiveIndex] = useState(0);

  useEffect(() => {
    const idx = entries.findIndex((e) => e.meta.id === selectedId);
    if (idx >= 0) setActiveIndex(idx);
  }, [selectedId, entries]);

  useEffect(() => {
    setActiveIndex((i) => Math.max(0, Math.min(entries.length - 1, i)));
  }, [entries.length]);

  useEffect(() => {
    if (subView !== "files") return;
    const el = document.querySelector(".file-rows [data-active='true']");
    (el as HTMLElement | null)?.scrollIntoView?.({ block: "nearest" });
  }, [activeIndex, subView]);

  useListNav({
    next: () => {
      if (subView !== "files" || entries.length === 0) return;
      const next = Math.min(entries.length - 1, activeIndex + 1);
      setActiveIndex(next);
      props.onSelect(entries[next].meta.id);
    },
    prev: () => {
      if (subView !== "files" || entries.length === 0) return;
      const prev = Math.max(0, activeIndex - 1);
      setActiveIndex(prev);
      props.onSelect(entries[prev].meta.id);
    },
    open: () => {
      if (subView === "files" && entries[activeIndex]) props.onOpen(entries[activeIndex].meta.id);
    },
    peek: () => {
      if (subView !== "files" || entries.length === 0) return false;
      props.onPeek(
        entries.map((e) => ({
          id: e.meta.id,
          title: e.title || e.rel_path,
          sub: e.rel_path,
          kind: e.meta.kind,
        })),
        activeIndex,
      );
      return true;
    },
  });

  return (
    <div className="panel-fill">
      {subView === "files" && (
        <>
          <div className="toolbar slim">
            <div className="file-filter-input">
              <Icon name="filter" size={13} />
              <input
                aria-label="筛选标题或文件名"
                placeholder="筛选标题 / 文件名（全文块检索请用「检索」页）…"
                value={props.query}
                onChange={(e) => props.onQueryChange(e.target.value)}
              />
              {props.query && (
                <button className="icon-btn tiny" onClick={() => props.onQueryChange("")} aria-label="清空筛选">
                  <Icon name="x" size={12} />
                </button>
              )}
            </div>
            {props.statusFilter && (
              <span className="chip tiny neutral">状态：{props.statusFilter}</span>
            )}
            {props.expiredOnly && <span className="chip tiny warn">仅已过期</span>}
            <span className="grow" />
            <span className="mono small muted">{entries.length} 个文件</span>
            <button className="btn sm" disabled={props.syncing} onClick={() => void props.onSync()}>
              <Icon name="refresh" size={13} /> {props.syncing ? "同步中…" : "同步索引"}
            </button>
            <button className="btn sm" onClick={() => props.onSubViewChange("strays")}>
              扫描并收编游离产物
            </button>
          </div>
          <div className="view-scroll">
            <FileList
              entries={entries}
              selectedId={selectedId}
              activeIndex={activeIndex}
              onSelect={(id) => {
                const idx = entries.findIndex((e) => e.meta.id === id);
                if (idx >= 0) setActiveIndex(idx);
                props.onSelect(id);
              }}
              onOpen={props.onOpen}
            />
          </div>
        </>
      )}

      {subView === "strays" && (
        <StrayPanel strays={props.strays} onChanged={() => void props.onRefresh()} toast={props.toast} />
      )}

      {subView === "trash" && (
        <TrashPanel items={props.trash} onChanged={() => void props.onRefresh()} toast={props.toast} />
      )}
    </div>
  );
}
