import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api } from "./api";
import type {
  Density,
  Entry,
  FileContent,
  LocalGraph,
  LocalGraphNode,
  Mode,
  ProjectInfo,
  Proposal,
  ReviewItem,
  StandaloneDoc,
  StatusOverview,
  Stray,
  TimelineResult,
  TrashItem,
} from "./types";
import type { DoctorReport, HitCard } from "./types";
import { TitleBar, type DoctorChipState } from "./components/TitleBar";
import { ActivityBar } from "./components/ActivityBar";
import { ContextSidebar } from "./components/ContextSidebar";
import { StatusBar } from "./components/StatusBar";
import { BottomPanel } from "./components/BottomPanel";
import { PeekOverlay, type PeekItem } from "./components/PeekOverlay";
import { CommandPalette, type PaletteAction } from "./components/CommandPalette";
import { ShortcutsOverlay } from "./components/ShortcutsOverlay";
import { Welcome } from "./components/Common";
import { Icon, BrandMark } from "./components/Icon";
import { Viewer } from "./components/Viewer";
import { Inspector } from "./components/Inspector";
import { TodayView } from "./components/TodayView";
import { ApprovalsView } from "./components/ApprovalsView";
import { ProposalDecisionPanel } from "./components/ProposalDecisionPanel";
import { SearchView } from "./components/SearchView";
import { FilesView } from "./components/FilesView";
import { DoctorView, type DoctorSubTab } from "./components/DoctorView";
import { DiskView } from "./components/DiskView";
import { TimelineView } from "./components/TimelineView";
import { GraphView } from "./components/GraphView";
import { SettingsView } from "./components/SettingsView";
import { useKeyboard } from "./hooks/useKeyboard";
import { ListNavContext, type ListNav } from "./hooks/useListNav";
import { useProposalDesk } from "./hooks/useProposalDesk";
import { getSavedQueries, getRecentProjects, getRecentQueries, loadJson, pushRecentProject, removeRecentProject, removeSavedQuery, saveJson, type SavedQuery } from "./utils/storage";

const MODE_TITLES: Record<Mode, string> = {
  today: "今日治理",
  approvals: "审批台",
  search: "全文检索",
  files: "文档库",
  doctor: "Doctor 工作台",
  disk: "磁盘账本",
  timeline: "时间线",
  graph: "局部图谱",
  settings: "设置",
};

export function App() {
  const [loaded, setLoaded] = useState(false);
  const [project, setProject] = useState<ProjectInfo | null>(null);
  const [welcomeError, setWelcomeError] = useState<string | null>(null);
  const [pendingInit, setPendingInit] = useState<{ path: string; reason: string } | null>(null);
  const [hotkey, setHotkey] = useState("");
  const [standalone, setStandalone] = useState<StandaloneDoc | null>(null);

  const [mode, setMode] = useState<Mode>("today");
  const [density, setDensity] = useState<Density>(() => {
    const d = loadJson<Density>("qb_density", "compact");
    return d === "comfort" ? "comfort" : "compact";
  });
  const [sidebarOpen, setSidebarOpen] = useState(() => loadJson("qb_sidebar_open", true));
  const [inspectorOpen, setInspectorOpen] = useState(() => loadJson("qb_inspector_open", true));
  const [sidebarWidth, setSidebarWidth] = useState(() => {
    const w = Number(loadJson("qb_sidebar_width", 248));
    return Number.isFinite(w) ? Math.max(200, Math.min(360, w)) : 248;
  });
  const [bottomOpen, setBottomOpen] = useState(false);
  const [bottomTab, setBottomTab] = useState<"compile" | "audit">("compile");
  const [compileRefresh, setCompileRefresh] = useState(0);

  const [paletteOpen, setPaletteOpen] = useState(false);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [pendingChord, setPendingChord] = useState<string | null>(null);

  const [overview, setOverview] = useState<StatusOverview | null>(null);
  const [proposals, setProposals] = useState<Proposal[]>([]);
  const [strays, setStrays] = useState<Stray[]>([]);
  const [trash, setTrash] = useState<TrashItem[]>([]);
  const [entries, setEntries] = useState<Entry[]>([]);
  const [allFiles, setAllFiles] = useState<Entry[]>([]);
  const [reviewItems, setReviewItems] = useState<ReviewItem[]>([]);
  const [filesStatus, setFilesStatus] = useState<string | null>(null);
  const [filesExpiredOnly, setFilesExpiredOnly] = useState(false);
  const [filesSubView, setFilesSubView] = useState<"files" | "strays" | "trash">("files");
  const [filesFilterQuery, setFilesFilterQuery] = useState("");
  const [filesReloadTick, setFilesReloadTick] = useState(0);

  const [doctorReport, setDoctorReport] = useState<DoctorReport | null>(null);
  const [doctorScope, setDoctorScope] = useState("all");
  const [doctorBusy, setDoctorBusy] = useState(false);
  const [doctorSubTab, setDoctorSubTab] = useState<DoctorSubTab>("checks");
  const [doctorSeverity, setDoctorSeverity] = useState("all");
  const [doctorFocusId, setDoctorFocusId] = useState<string | null>(null);

  const [diskTab, setDiskTab] = useState<"ledger" | "batches">("ledger");
  const [diskTier, setDiskTier] = useState("all");

  const [timelineData, setTimelineData] = useState<TimelineResult | null>(null);
  const [timelineLane, setTimelineLane] = useState<string | null>(null);
  const [timelineAction, setTimelineAction] = useState<string | null>(null);
  const [timelineLoading, setTimelineLoading] = useState(false);

  const [graphCenterId, setGraphCenterId] = useState<string | null>(null);
  const [graphHops, setGraphHops] = useState(1);
  const [graphSynonyms, setGraphSynonyms] = useState(false);
  const [graphData, setGraphData] = useState<LocalGraph | null>(null);
  const [graphLoading, setGraphLoading] = useState(false);
  const [graphSelectedNodeId, setGraphSelectedNodeId] = useState<string | null>(null);
  const [graphTagNode, setGraphTagNode] = useState<LocalGraphNode | null>(null);

  const [selectedEntryId, setSelectedEntryId] = useState<string | null>(null);
  const [inspectorEntry, setInspectorEntry] = useState<Entry | null>(null);
  const [openContent, setOpenContent] = useState<FileContent | null>(null);
  const [highlightLines, setHighlightLines] = useState<{ start: number; end: number } | null>(null);

  const [searchQuery, setSearchQuery] = useState("");
  const [recentQueries, setRecentQueries] = useState<string[]>(() => getRecentQueries());
  const [savedQueries, setSavedQueries] = useState<SavedQuery[]>(() => getSavedQueries());
  const [recentProjects, setRecentProjects] = useState<string[]>(() => getRecentProjects());

  const [peek, setPeek] = useState<{ items: PeekItem[]; index: number } | null>(null);
  const [toastMsg, setToastMsg] = useState<{ msg: string; error?: boolean } | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [docBusy, setDocBusy] = useState(false);

  const rootRef = useRef<string | null>(null);
  rootRef.current = project?.root ?? null;
  const modeRef = useRef(mode);
  modeRef.current = mode;
  const mainRef = useRef<HTMLElement | null>(null);
  const listNavRef = useRef<ListNav | null>(null);
  const saveHandlerRef = useRef<(() => void) | null>(null);
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const viewStateRef = useRef<Partial<Record<Mode, { scrollTop: number; activeKey: string | null }>>>({});
  const initialHandledRef = useRef(false);
  const graphSeqRef = useRef(0);

  const toast = useCallback((msg: string, isError = false) => {
    setToastMsg({ msg, error: isError });
  }, []);

  useEffect(() => {
    if (!toastMsg) return;
    const t = setTimeout(() => setToastMsg(null), 3600);
    return () => clearTimeout(t);
  }, [toastMsg]);

  const statusCounts = useMemo(() => {
    if (overview?.status_counts) return overview.status_counts;
    const out: Record<string, number> = {};
    for (const [k, v] of project?.counts ?? []) out[k] = v;
    return out;
  }, [overview, project]);

  const pendingCount = overview ? overview.pending_proposals : proposals.filter((p) => p.status === "pending").length;
  const strayCount = overview ? overview.strays : strays.length;
  const reviewR = overview
    ? overview.quarantine_count + overview.stale_source_count + overview.expired_count
    : reviewItems.filter((i) => i.flags.some((f) => ["quarantine", "stale_source", "expired"].includes(f))).length;
  const expiredCount = overview ? overview.expired_count : 0;

  const refreshOverview = useCallback(async () => {
    try {
      setOverview(await api.statusOverview());
    } catch {
      // statusOverview 暂不可用时保留基础列表回退
    }
  }, []);

  const refreshAll = useCallback(async () => {
    if (!rootRef.current) return;
    const [info, ps, st, tr, af, rq] = await Promise.all([
      api.projectState().catch(() => null),
      api.proposals().catch(() => null),
      api.strays().catch(() => null),
      api.trashList().catch(() => null),
      api.files({}).catch(() => null),
      api.reviewQueue(null).catch(() => null),
    ]);
    if (info) setProject(info);
    if (ps) setProposals(ps);
    if (st) setStrays(st);
    if (tr) setTrash(tr);
    if (af) setAllFiles(af);
    if (rq) setReviewItems(rq.items ?? []);
    setFilesReloadTick((n) => n + 1);
    await refreshOverview();
  }, [refreshOverview]);

  const refreshAllRef = useRef(refreshAll);
  refreshAllRef.current = refreshAll;

  const desk = useProposalDesk({
    proposals,
    toast,
    onRefresh: refreshAll,
    enabled: !!project && !standalone,
    resetKey: project?.root ?? null,
  });
  const deskRef = useRef(desk);
  deskRef.current = desk;

  // 文档列表筛选（防抖 180ms）
  useEffect(() => {
    if (!project || standalone) return;
    const t = setTimeout(() => {
      api
        .files({
          status: filesStatus,
          expiredOnly: filesExpiredOnly,
          query: filesFilterQuery.trim() ? filesFilterQuery.trim() : null,
        })
        .then(setEntries)
        .catch(() => undefined);
    }, filesFilterQuery ? 180 : 0);
    return () => clearTimeout(t);
  }, [project, standalone, filesStatus, filesExpiredOnly, filesFilterQuery, filesReloadTick]);

  const switchMode = useCallback((next: Mode) => {
    const cur = modeRef.current;
    if (cur === next) return;
    const scroller = mainRef.current?.querySelector(".view-scroll, .approvals-scroll") as HTMLElement | null;
    viewStateRef.current[cur] = { scrollTop: scroller?.scrollTop ?? 0, activeKey: null };
    setOpenContent(null);
    setHighlightLines(null);
    setGraphTagNode(null);
    setMode(next);
  }, []);

  useLayoutEffect(() => {
    const saved = viewStateRef.current[mode];
    const t = requestAnimationFrame(() => {
      const scroller = mainRef.current?.querySelector(".view-scroll, .approvals-scroll") as HTMLElement | null;
      if (scroller && saved) scroller.scrollTop = saved.scrollTop;
    });
    return () => cancelAnimationFrame(t);
  }, [mode]);

  const focusSearchInput = useCallback(() => {
    requestAnimationFrame(() => searchInputRef.current?.focus());
    setTimeout(() => searchInputRef.current?.focus(), 80);
  }, []);

  const openByPath = useCallback(
    async (rel: string): Promise<boolean> => {
      try {
        const c = await api.readFile(rel);
        setOpenContent(c);
        setSelectedEntryId(c.entry.meta.id);
        setInspectorEntry(c.entry);
        setHighlightLines(null);
        setFilesSubView("files");
        setGraphTagNode(null);
        switchMode("files");
        return true;
      } catch {
        toast(`找不到链接指向的文档：${rel}`, true);
        return false;
      }
    },
    [switchMode, toast],
  );
  const openByPathRef = useRef(openByPath);
  openByPathRef.current = openByPath;

  const openFileById = useCallback(
    async (idOrPath: string) => {
      try {
        const c = await api.readFile(idOrPath);
        setOpenContent(c);
        setSelectedEntryId(c.entry.meta.id);
        setInspectorEntry(c.entry);
        setHighlightLines(null);
        setGraphTagNode(null);
        setFilesSubView("files");
        if (modeRef.current !== "search") switchMode("files");
      } catch (e) {
        toast(String(e), true);
      }
    },
    [switchMode, toast],
  );

  const openSearchHit = useCallback(
    async (hit: HitCard) => {
      try {
        const c = await api.readFile(hit.file_id || hit.rel_path);
        setOpenContent(c);
        setSelectedEntryId(c.entry.meta.id);
        setInspectorEntry(c.entry);
        setHighlightLines({ start: hit.line_start, end: hit.line_end });
        setGraphTagNode(null);
      } catch (e) {
        toast(String(e), true);
      }
    },
    [toast],
  );

  const handleGraphSelectNode = useCallback((node: LocalGraphNode | null) => {
    setGraphSelectedNodeId(node?.id ?? null);
    if (!node || node.group === "tag") {
      setGraphTagNode(node);
      return;
    }
    setGraphTagNode(null);
    api
      .readFile(node.rel_path || node.id)
      .then((c) => setInspectorEntry(c.entry))
      .catch(() => {
        // 节点可能在切换后已归档，保留原有 Inspector
      });
  }, []);

  // 启动读取状态与独立文件
  useEffect(() => {
    api
      .projectState()
      .then(setProject)
      .catch(() => setProject(null))
      .finally(() => setLoaded(true));
    api.hotkey().then(setHotkey).catch(() => undefined);
    api
      .takeStandalone()
      .then((d) => {
        if (d) setStandalone(d);
      })
      .catch(() => undefined);
  }, []);

  useEffect(() => {
    const unlisten = listen("open-standalone", () => {
      api
        .takeStandalone()
        .then((d) => {
          if (d) setStandalone(d);
        })
        .catch(() => undefined);
    });
    return () => {
      void unlisten.then((f) => f());
    };
  }, []);

  // 项目就绪后的初始加载
  useEffect(() => {
    if (!project) return;
    void refreshAll();
  }, [project?.root, refreshAll]);

  // 启动参数文件只取一次
  useEffect(() => {
    if (!project || initialHandledRef.current) return;
    initialHandledRef.current = true;
    api
      .takeInitialFile()
      .then((rel) => {
        if (rel) void openByPathRef.current(rel);
      })
      .catch(() => undefined);
  }, [project, project?.root]);

  // 第二实例 open-ref 事件
  useEffect(() => {
    const unlisten = listen<{ rel: string | null; switched: boolean }>("open-ref", (ev) => {
      const { rel, switched } = ev.payload;
      void (async () => {
        if (switched) {
          const info = await api.projectState().catch(() => null);
          setProject(info);
          setOpenContent(null);
          setSelectedEntryId(null);
          setInspectorEntry(null);
          setDoctorReport(null);
          setGraphCenterId(null);
          switchMode("files");
        }
        if (rel) await openByPathRef.current(rel);
      })().catch(() => undefined);
    });
    return () => {
      void unlisten.then((f) => f());
    };
  }, [switchMode]);

  // 局部图谱数据（seq 竞态保护）
  useEffect(() => {
    if (!project || !graphCenterId) return;
    const seq = ++graphSeqRef.current;
    setGraphLoading(true);
    api
      .localGraph(graphCenterId, { hops: graphHops, maxNodes: 60, includeSynonyms: graphSynonyms })
      .then((g) => {
        if (seq !== graphSeqRef.current) return;
        setGraphData(g);
        setGraphLoading(false);
      })
      .catch((e) => {
        if (seq !== graphSeqRef.current) return;
        setGraphLoading(false);
        toast(String(e), true);
      });
  }, [project, graphCenterId, graphHops, graphSynonyms, toast]);

  useEffect(() => {
    if (graphCenterId || allFiles.length === 0) return;
    const first = allFiles.find((d) => d.meta.status === "active") ?? allFiles[0];
    setGraphCenterId(first.meta.id);
  }, [allFiles, graphCenterId]);

  const refreshTimeline = useCallback(async () => {
    if (!project) return;
    setTimelineLoading(true);
    try {
      const t = await api.timeline({ limit: 200, lane: timelineLane, action: timelineAction });
      setTimelineData(t);
    } catch (e) {
      toast(String(e), true);
    } finally {
      setTimelineLoading(false);
    }
  }, [project, timelineLane, timelineAction, toast]);

  useEffect(() => {
    if (mode === "timeline" && project) void refreshTimeline();
  }, [mode, project, refreshTimeline]);

  const runDoctor = useCallback(
    async (scope?: string): Promise<DoctorReport | null> => {
      if (doctorBusy) return null;
      const sc = scope ?? doctorScope;
      setDoctorBusy(true);
      try {
        const r = await api.doctor(sc);
        setDoctorReport(r);
        void refreshOverview();
        return r;
      } catch (e) {
        toast(String(e), true);
        return null;
      } finally {
        setDoctorBusy(false);
      }
    },
    [doctorBusy, doctorScope, refreshOverview, toast],
  );

  const runDoctorRef = useRef(runDoctor);
  runDoctorRef.current = runDoctor;

  const handleProjectLoaded = useCallback(
    (info: ProjectInfo, path: string) => {
      setProject(info);
      setRecentProjects(pushRecentProject(path || info.root));
      setPendingInit(null);
      setWelcomeError(null);
      setOpenContent(null);
      setSelectedEntryId(null);
      setInspectorEntry(null);
      setHighlightLines(null);
      setDoctorReport(null);
      setGraphCenterId(null);
      setTimelineLane(null);
      setTimelineAction(null);
      setMode("today");
    },
    [],
  );

  const openProjectFlow = useCallback(
    async (init: boolean) => {
      setWelcomeError(null);
      setPaletteOpen(false);
      let dir: string | null = null;
      try {
        dir = await api.pickFolder();
        if (!dir) return;
        if (init) {
          handleProjectLoaded(await api.initProject(dir), dir);
        } else {
          try {
            handleProjectLoaded(await api.openProject(dir), dir);
          } catch (e) {
            setPendingInit({ path: dir, reason: String(e) });
          }
        }
      } catch (e) {
        setWelcomeError(String(e));
        toast(String(e), true);
      }
    },
    [handleProjectLoaded, toast],
  );

  const openRecentProject = useCallback(
    async (path: string) => {
      try {
        handleProjectLoaded(await api.openProject(path), path);
      } catch (e) {
        setRecentProjects(removeRecentProject(path));
        setWelcomeError(String(e));
        toast(`最近项目无法打开（已移出最近列表）：${String(e)}`, true);
      }
    },
    [handleProjectLoaded, toast],
  );

  const closeStandaloneFile = useCallback(() => {
    void api
      .closeStandalone()
      .catch(() => undefined)
      .finally(() => setStandalone(null));
  }, []);

  const syncNow = useCallback(async () => {
    setSyncing(true);
    try {
      const r = await api.sync();
      toast(`索引完成：${r.indexed} 个文件，补齐身份 ${r.injected} 个，移除失效 ${r.removed} 个`);
      await refreshAllRef.current();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setSyncing(false);
    }
  }, [toast]);

  const toggleDensity = useCallback(() => {
    setDensity((d) => {
      const next: Density = d === "compact" ? "comfort" : "compact";
      saveJson("qb_density", next);
      return next;
    });
  }, []);

  const closeViewer = useCallback(() => {
    setOpenContent(null);
    setHighlightLines(null);
  }, []);

  const registerSave = useCallback((fn: (() => void) | null) => {
    saveHandlerRef.current = fn;
  }, []);

  const registerListNav = useCallback((nav: ListNav | null) => {
    listNavRef.current = nav;
  }, []);

  useKeyboard({
    enabled: !standalone,
    paletteOpen,
    shortcutsOpen,
    peekOpen: !!peek,
    pendingChord,
    isListView: ["approvals", "search", "files", "timeline"].includes(mode),
    listNavRef,
    onPalette: () => {
      setShortcutsOpen(false);
      setPaletteOpen((v) => !v);
    },
    onToggleSidebar: () => {
      setSidebarOpen((v) => {
        saveJson("qb_sidebar_open", !v);
        return !v;
      });
    },
    onToggleInspector: () => {
      setInspectorOpen((v) => {
        saveJson("qb_inspector_open", !v);
        return !v;
      });
    },
    onToggleBottom: () => {
      setBottomOpen((v) => {
        if (!v) setBottomTab("compile");
        return !v;
      });
    },
    onSave: () => {
      saveHandlerRef.current?.();
    },
    onEscape: (fromTyping) => {
      if (shortcutsOpen) {
        setShortcutsOpen(false);
        return;
      }
      if (paletteOpen) {
        setPaletteOpen(false);
        return;
      }
      if (peek) {
        setPeek(null);
        return;
      }
      if (modeRef.current === "approvals" && deskRef.current.handleEscapeLayer()) {
        return;
      }
      if (fromTyping) {
        if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
        return;
      }
      if (openContent) {
        closeViewer();
        return;
      }
      if (selectedEntryId || inspectorEntry) {
        setSelectedEntryId(null);
        setInspectorEntry(null);
      }
    },
    onToggleShortcuts: () => {
      setPaletteOpen(false);
      setShortcutsOpen((v) => !v);
    },
    onFocusSearch: () => {
      switchMode("search");
      focusSearchInput();
    },
    onChordNavigate: (action) => {
      switchMode(action as Mode);
      if (action === "search") focusSearchInput();
    },
    onChordChange: (p) => setPendingChord(p),
    onSpace: () => {
      if (modeRef.current === "approvals") return; // ApprovalsView 自己处理 Space 勾选 Viewed
      const nav = listNavRef.current;
      nav?.peek?.();
    },
  });

  const onSidebarResizeStart = useCallback(
    (e: React.PointerEvent<HTMLDivElement>) => {
      e.preventDefault();
      const startX = e.clientX;
      const startW = sidebarWidth;
      const onMove = (ev: PointerEvent) => {
        const w = Math.max(200, Math.min(360, startW + (ev.clientX - startX)));
        setSidebarWidth(w);
        saveJson("qb_sidebar_width", w);
      };
      const onUp = () => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
    },
    [sidebarWidth],
  );

  const handlePaletteExecute = useCallback(
    (action: PaletteAction) => {
      if (action.type === "mode") {
        switchMode(action.mode);
        if (action.mode === "search") focusSearchInput();
      } else if (action.type === "doc") {
        void openFileById(action.id);
      } else if (action.type === "proposal") {
        switchMode("approvals");
        deskRef.current.setSelectedId(action.id);
      } else if (action.type === "searchQuery") {
        setSearchQuery(action.query);
        switchMode("search");
        focusSearchInput();
      } else if (action.type === "cmd") {
        switch (action.id) {
          case "sync":
            void syncNow();
            break;
          case "doctor":
            switchMode("doctor");
            setDoctorSubTab("checks");
            void runDoctorRef.current(doctorScope);
            break;
          case "density":
            toggleDensity();
            break;
          case "openProject":
            void openProjectFlow(false);
            break;
          case "shortcuts":
            setShortcutsOpen(true);
            break;
        }
      }
    },
    [doctorScope, focusSearchInput, openFileById, openProjectFlow, switchMode, syncNow, toggleDensity],
  );

  // ── 渲染 ────────────────────────────────────────────────────

  const toastNode = toastMsg ? (
    <div className={toastMsg.error ? "toast error" : "toast"} role="status">
      <i className={`dot ${toastMsg.error ? "danger" : "ok"}`} />
      <span className="toast-msg">{toastMsg.msg}</span>
      <button className="toast-x" onClick={() => setToastMsg(null)} aria-label="关闭提示">
        <Icon name="x" size={12} />
      </button>
    </div>
  ) : null;

  const initBannerNode = pendingInit ? (
    <div className="init-banner" role="region" aria-label="未初始化文件夹提示">
      <Icon name="folder" size={16} />
      <div className="grow" style={{ minWidth: 0 }}>
        <div>
          <strong>所选文件夹尚未初始化：</strong>
          <span className="mono">{pendingInit.path}</span>
        </div>
        <div className="small muted">
          初始化只创建 <code>.quillbox/</code> 与一段 <code>AGENTS.md</code> 约定，不会移动或修改任何现有文件。{pendingInit.reason ? `（${pendingInit.reason}）` : ""}
        </div>
      </div>
      <button
        className="btn sm primary"
        onClick={() => {
          const dir = pendingInit.path;
          setPendingInit(null);
          api
            .initProject(dir)
            .then((info) => handleProjectLoaded(info, dir))
            .catch((e) => {
              setWelcomeError(String(e));
              toast(String(e), true);
            });
        }}
      >
        初始化并打开
      </button>
      <button className="btn sm ghost" onClick={() => setPendingInit(null)}>
        取消
      </button>
    </div>
  ) : null;

  if (!loaded) {
    return <div className="welcome"><span className="muted">正在启动 Quillbox…</span></div>;
  }

  if (standalone) {
    const sfc: FileContent = {
      entry: {
        meta: {
          id: "standalone:" + standalone.path,
          kind: "doc",
          kind_name: "Markdown",
          status: "active",
          source: "",
          session: "",
          task: "",
          created: "",
          updated: "",
          ttl_days: null,
          hash: "",
          tags: [],
          origin: "",
          supersedes: "",
        },
        rel_path: standalone.path,
        size: standalone.raw.length,
        title: standalone.title,
        summary: "",
        refs: 0,
        days_left: null,
      },
      raw: standalone.raw,
      body: standalone.body,
      style: standalone.style,
    };
    return (
      <div className={`standalone-shell density-${density}`}>
        <header className="titlebar">
          <div className="tb-brand">
            <BrandMark size={22} />
            <strong>独立文件 · {standalone.name}</strong>
            <span className="chip tiny neutral">未关联项目</span>
          </div>
          <div className="spacer" />
          <span className="tiny-muted standalone-tip">
            独立文件模式：打开项目后可使用治理与检索 · Ctrl+S 保存
          </span>
          <button className="btn sm" onClick={() => void openProjectFlow(false)}>打开项目目录…</button>
          <button className="btn sm primary" onClick={closeStandaloneFile}>关闭文件</button>
        </header>
        {initBannerNode}
        <div className="standalone-body">
          <Viewer
            key={standalone.path}
            content={sfc}
            busy={false}
            backLabel="关闭文件"
            onBack={closeStandaloneFile}
            onNavigate={() =>
              toast("独立文件模式不支持跳转：请将该文件所在目录作为 Quillbox 项目打开", true)
            }
            registerSave={registerSave}
            onSave={async (raw) => {
              try {
                const nd = await api.saveStandaloneDoc(raw);
                setStandalone(nd);
                toast("已保存");
              } catch (e) {
                toast(String(e), true);
              }
            }}
          />
        </div>
        {toastNode}
      </div>
    );
  }

  if (!project) {
    return (
      <>
        <Welcome
          onPick={() => void openProjectFlow(false)}
          onInit={() => void openProjectFlow(true)}
          error={welcomeError}
          recentProjects={recentProjects}
          onOpenRecent={(p) => void openRecentProject(p)}
          hotkey={hotkey}
          banner={initBannerNode}
        />
        {toastNode}
      </>
    );
  }

  const goApprovalsProposal = (id: string) => {
    switchMode("approvals");
    deskRef.current.setSelectedId(id);
    setInspectorOpen(true);
  };

  const goDoctorReview = () => {
    switchMode("doctor");
    setDoctorSubTab("review");
  };

  const goFilesFilter = (f: { status?: string | null; expiredOnly?: boolean; query?: string }) => {
    setFilesSubView("files");
    setFilesStatus(f.status ?? null);
    setFilesExpiredOnly(!!f.expiredOnly);
    if (typeof f.query === "string") setFilesFilterQuery(f.query);
    switchMode("files");
  };

  const doctorChipState: DoctorChipState = doctorReport
    ? { ran: true, ok: doctorReport.ok, errors: doctorReport.summary.errors, warns: doctorReport.summary.warns }
    : { ran: false };

  const sevenDayUpdated = (() => {
    const cutoff = Date.now() - 7 * 86400 * 1000;
    return allFiles.filter((e) => {
      const t = Date.parse(e.meta.updated || e.meta.created || "");
      return !Number.isNaN(t) && t >= cutoff;
    }).length;
  })();

  const doctorCounts = doctorReport
    ? {
        all: doctorReport.checks.length,
        error: doctorReport.summary.errors,
        warn: doctorReport.summary.warns,
        ok: doctorReport.summary.oks,
        info: doctorReport.summary.infos,
      }
    : { all: 0, error: 0, warn: 0, ok: 0, info: 0 };

  const viewSubtitle = (() => {
    switch (mode) {
      case "today":
        return `治理收件箱 · ${project.name}`;
      case "approvals":
        return `${pendingCount} 条待审 · ${desk.queuePending.length} 条在待审队列 · Agent 只能提议，批准由人`;
      case "search":
        return "Tantivy 全文块检索 · 置信度与路由可解释";
      case "files":
        return `${entries.length} 个文件 · ${strayCount} 个游离 · ${trash.length} 个回收站`;
      case "doctor":
        return doctorReport ? `健康分 ${doctorReport.score} · 上次 ${doctorReport.generated_at.slice(11, 16)}` : "本次会话尚未体检";
      case "disk":
        return "treemap 空间分布 · 隔离提案清理 · 批次可逆恢复";
      case "timeline":
        return `${timelineData?.events.length ?? 0} 条事件 · 沉睡文档 ${timelineData?.dormant.length ?? 0}`;
      case "graph":
        return "Obsidian 式确定性局部关系图";
      case "settings":
        return "MCP 账本 · 隐私边界 · 键盘外观";
    }
  })();

  const renderMainContent = () => {
    if (openContent && (mode === "files" || mode === "search")) {
      return (
        <Viewer
          key={openContent.entry.meta.id}
          content={openContent}
          busy={docBusy}
          backLabel="返回列表"
          onBack={closeViewer}
          onNavigate={(rel) => void openByPath(rel)}
          highlightLines={highlightLines}
          onHighlightClear={() => setHighlightLines(null)}
          registerSave={registerSave}
          onSave={async (raw) => {
            setDocBusy(true);
            try {
              await api.writeFile(openContent.entry.meta.id, raw);
              toast("已保存");
              await refreshAll();
              const fresh = await api.readFile(openContent.entry.meta.id).catch(() => null);
              if (fresh) {
                setOpenContent(fresh);
                setInspectorEntry(fresh.entry);
              }
            } catch (e) {
              toast(String(e), true);
              throw e;
            } finally {
              setDocBusy(false);
            }
          }}
        />
      );
    }

    switch (mode) {
      case "today":
        return (
          <div className="view-scroll">
            <TodayView
              overview={overview}
              proposals={proposals}
              reviewItems={reviewItems}
              strays={strays}
              doctor={doctorReport}
              doctorBusy={doctorBusy}
              onRunDoctor={() => runDoctor("all")}
              onGoApprovals={goApprovalsProposal}
              onGoDoctorCheck={(checkId) => {
                switchMode("doctor");
                setDoctorSubTab("checks");
                setDoctorFocusId(checkId ?? null);
              }}
              onGoDoctor={() => switchMode("doctor")}
              onGoFilesStrays={() => {
                setFilesSubView("strays");
                switchMode("files");
              }}
              onOpenFile={(id) => void openFileById(id)}
              onChanged={refreshAll}
              sevenDayUpdated={sevenDayUpdated}
              toast={toast}
            />
          </div>
        );
      case "approvals":
        return (
          <ApprovalsView
            desk={desk}
            paletteOpen={paletteOpen || shortcutsOpen}
            onGoDiskRestore={() => {
              setDiskTab("batches");
              switchMode("disk");
            }}
          />
        );
      case "search":
        return (
          <SearchView
            query={searchQuery}
            onQueryChange={setSearchQuery}
            inputRef={searchInputRef}
            sampleTitles={allFiles.slice(0, 12).map((e) => e.title)}
            recentQueries={recentQueries}
            onRecentQueriesChange={setRecentQueries}
            savedQueries={savedQueries}
            onSavedQueriesChange={setSavedQueries}
            onOpenHit={(hit) => void openSearchHit(hit)}
            onPeek={(items, index) => setPeek({ items, index })}
            onInspect={(entry) => {
              if (entry) setInspectorEntry(entry);
            }}
            onCompileDone={() => {
              setBottomTab("compile");
              setBottomOpen(true);
              setCompileRefresh((n) => n + 1);
            }}
            onBrowseFiles={() => {
              setFilesStatus(null);
              setFilesExpiredOnly(false);
              setFilesSubView("files");
              switchMode("files");
            }}
            toast={toast}
          />
        );
      case "files":
        return (
          <FilesView
            entries={entries}
            strays={strays}
            trash={trash}
            subView={filesSubView}
            onSubViewChange={setFilesSubView}
            statusFilter={filesStatus}
            expiredOnly={filesExpiredOnly}
            query={filesFilterQuery}
            onQueryChange={setFilesFilterQuery}
            selectedId={selectedEntryId}
            onSelect={(id) => {
              setSelectedEntryId(id);
              api.readFile(id).then((c) => setInspectorEntry(c.entry)).catch(() => undefined);
            }}
            onOpen={(id) => void openFileById(id)}
            onPeek={(items, index) => setPeek({ items, index })}
            onSync={syncNow}
            onRefresh={refreshAll}
            syncing={syncing}
            toast={toast}
          />
        );
      case "doctor":
        return (
          <DoctorView
            report={doctorReport}
            onReportChange={setDoctorReport}
            subTab={doctorSubTab}
            onSubTabChange={setDoctorSubTab}
            severityFilter={doctorSeverity}
            onSeverityFilterChange={setDoctorSeverity}
            focusCheckId={doctorFocusId}
            scope={doctorScope}
            onScopeChange={setDoctorScope}
            doctorBusy={doctorBusy}
            onRunDoctor={runDoctor}
            reviewRBadge={reviewR}
            onRefreshStatus={refreshOverview}
            onOpenFileByPath={openByPath}
            onGoFilesFilter={(f) => {
              goFilesFilter(f);
              toast("已跳转到文档列表查看对应项");
            }}
            onGoProposal={goApprovalsProposal}
            toast={toast}
          />
        );
      case "disk":
        return (
          <DiskView
            tab={diskTab}
            onTabChange={setDiskTab}
            tierFilter={diskTier}
            onTierFilter={setDiskTier}
            projectRoot={project.root}
            onGoProposal={goApprovalsProposal}
            onRefreshStatus={refreshOverview}
            toast={toast}
          />
        );
      case "timeline":
        return (
          <TimelineView
            data={timelineData}
            loading={timelineLoading}
            laneFilter={timelineLane}
            onLaneFilter={setTimelineLane}
            actionFilter={timelineAction}
            onActionFilter={setTimelineAction}
            onOpenFileByPath={openByPath}
            onRefresh={async () => {
              await refreshTimeline();
              await refreshAll();
            }}
            toast={toast}
          />
        );
      case "graph":
        return (
          <GraphView
            graph={graphData}
            loading={graphLoading}
            centerId={graphCenterId}
            onCenterChange={(id) => {
              setGraphCenterId(id);
              setGraphTagNode(null);
            }}
            hops={graphHops}
            onHopsChange={setGraphHops}
            includeSynonyms={graphSynonyms}
            onIncludeSynonyms={setGraphSynonyms}
            docs={allFiles}
            selectedNodeId={graphSelectedNodeId}
            onSelectNode={handleGraphSelectNode}
            onOpenFile={(idOrPath) => void openFileById(idOrPath)}
            toast={toast}
          />
        );
      case "settings":
        return (
          <SettingsView
            overview={overview}
            hotkey={hotkey}
            density={density}
            onDensityChange={(d) => {
              setDensity(d);
              saveJson("qb_density", d);
            }}
            onTogglePanel={(which) => {
              if (which === "sidebar") setSidebarOpen((v) => !v);
              else if (which === "inspector") setInspectorOpen((v) => !v);
              else setBottomOpen((v) => !v);
            }}
            projectRoot={project.root}
            onOpenShortcuts={() => setShortcutsOpen(true)}
            toast={toast}
          />
        );
    }
  };

  const renderInspector = () => {
    if (mode === "approvals") {
      return (
        <aside className="wb-inspector" aria-label="裁决面板">
          <ProposalDecisionPanel desk={desk} toast={toast} />
        </aside>
      );
    }

    if (mode === "graph" && graphTagNode) {
      const node = graphTagNode;
      return (
        <aside className="wb-inspector">
          <div className="insp-top">
            <div className="ctx-section">
              <div className="section-label">标签节点</div>
              <h3 style={{ margin: "4px 0 8px" }}>{node.label || node.title}</h3>
              <p className="muted small">
                标签伪节点不属于受管文档，不执行文件读取。与其相连的文档边已在图中用 tag 色标出。
              </p>
              {graphData && (
                <div className="kv">
                  <dt>关联边</dt>
                  <dd className="mono">
                    {graphData.edges.filter((e) => e.src === node.id || e.dst === node.id).length} 条
                  </dd>
                </div>
              )}
            </div>
          </div>
        </aside>
      );
    }

    if (inspectorEntry && (mode === "files" || mode === "search" || mode === "today" || mode === "timeline" || mode === "graph")) {
      return (
        <aside className="wb-inspector" aria-label="文档属性">
          <Inspector
            entry={inspectorEntry}
            toast={toast}
            fullPath={`${project.root.replace(/[\\/]+$/, "")}/${inspectorEntry.rel_path}`}
            onChanged={async () => {
              const fresh = await api.readFile(inspectorEntry.meta.id).catch(() => null);
              if (fresh) setInspectorEntry(fresh.entry);
              await refreshAll();
            }}
            onOpenGraph={(id) => {
              setGraphCenterId(id);
              setGraphTagNode(null);
              switchMode("graph");
            }}
            onTrashed={() => {
              setSelectedEntryId(null);
              setInspectorEntry(null);
              setOpenContent(null);
            }}
          />
        </aside>
      );
    }

    return (
      <aside className="wb-inspector" aria-label="项目属性">
        <div className="insp-top">
          <div className="ctx-section">
            <div className="section-label">项目</div>
            <dl className="kv">
              <dt>名称</dt>
              <dd>{project.name}</dd>
              <dt>路径</dt>
              <dd className="mono">{project.root}</dd>
              <dt>生效</dt>
              <dd>{statusCounts.active ?? 0}</dd>
              <dt>草稿</dt>
              <dd>{statusCounts.draft ?? 0}</dd>
              <dt>已过期</dt>
              <dd>{expiredCount}</dd>
              <dt>游离</dt>
              <dd>{strayCount}</dd>
              <dt>待审</dt>
              <dd>{pendingCount}</dd>
            </dl>
          </div>
          <div className="ctx-section">
            <div className="section-label">提示</div>
            <p className="muted small" style={{ lineHeight: 1.7, margin: 0 }}>
              单击列表项在这里查看属性与治理动作；Enter 打开全文，Space 浮层预览。
              <br />
              按 <kbd>Ctrl+B</kbd> / <kbd>Ctrl+Alt+B</kbd> 收起两侧面板进入专注阅读。
            </p>
            <div className="btn-row" style={{ marginTop: 10 }}>
              <button
                className="btn xs"
                onClick={() => {
                  setSidebarOpen(false);
                  setInspectorOpen(false);
                }}
              >
                专注模式（收起两侧栏）
              </button>
            </div>
          </div>
        </div>
      </aside>
    );
  };

  return (
    <ListNavContext.Provider value={registerListNav}>
      <div className={`workbench density-${density}`}>
        <TitleBar
          projectName={project.name}
          projectRoot={project.root}
          version={overview?.quillbox_version || "0.1"}
          pendingCount={pendingCount}
          doctorState={doctorChipState}
          density={density}
          onOpenPalette={() => setPaletteOpen((v) => !v)}
          onOpenProject={(init) => void openProjectFlow(init)}
          onGoApprovals={() => switchMode("approvals")}
          onGoDoctor={() => {
            switchMode("doctor");
            setDoctorSubTab("checks");
          }}
          onToggleDensity={toggleDensity}
          onOpenShortcuts={() => setShortcutsOpen(true)}
        />

        {initBannerNode}

        <div className="wb-body">
          <ActivityBar
            mode={mode}
            onSelect={switchMode}
            todayBadge={pendingCount + reviewR > 0 ? pendingCount + reviewR : 0}
            pendingCount={pendingCount}
            doctorErrors={doctorReport ? doctorReport.summary.errors : null}
          />

          {sidebarOpen && (
            <ContextSidebar
              mode={mode}
              width={sidebarWidth}
              onResizeStart={onSidebarResizeStart}
              project={project}
              overview={overview}
              statusCounts={statusCounts}
              expiredCount={expiredCount}
              strayCount={strayCount}
              trashCount={trash.length}
              reviewR={reviewR}
              filesFilter={{ status: filesStatus, expiredOnly: filesExpiredOnly, subView: filesSubView }}
              onFilesFilter={(f) => {
                setFilesStatus(f.status);
                setFilesExpiredOnly(f.expiredOnly);
                setFilesSubView(f.subView);
              }}
              desk={desk}
              doctorSubTab={doctorSubTab}
              onDoctorSubTab={setDoctorSubTab}
              doctorSeverity={doctorSeverity}
              onDoctorSeverity={setDoctorSeverity}
              doctorCounts={doctorCounts}
              diskTier={diskTier}
              onDiskTier={setDiskTier}
              timelineLanes={timelineData?.lanes ?? []}
              timelineActions={timelineData?.action_counts ?? []}
              timelineLane={timelineLane}
              onTimelineLane={setTimelineLane}
              timelineAction={timelineAction}
              onTimelineAction={setTimelineAction}
              graphOrphans={graphData?.orphan_files ?? []}
              graphOrphanCount={graphData?.stats.orphan_count ?? 0}
              graphRecentDocs={allFiles.slice(0, 12).map((e) => ({ id: e.meta.id, title: e.title, rel_path: e.rel_path }))}
              graphCenterId={graphCenterId}
              onGraphCenter={(id) => {
                setGraphCenterId(id);
                setGraphTagNode(null);
              }}
              onArchiveOrphan={(id) => {
                void api
                  .setStatus(id, "archived")
                  .then(() => {
                    toast("已归档孤儿文档");
                    return refreshAll();
                  })
                  .then(() => {
                    if (graphCenterId) {
                      return api.localGraph(graphCenterId, { hops: graphHops, maxNodes: 60, includeSynonyms: graphSynonyms });
                    }
                    return null;
                  })
                  .then((g) => {
                    if (g) setGraphData(g);
                  })
                  .catch((e) => toast(String(e), true));
              }}
              recentQueries={recentQueries}
              savedQueries={savedQueries}
              onRunQuery={(q) => {
                setSearchQuery(q);
                switchMode("search");
              }}
              onRemoveSavedQuery={(label) => setSavedQueries(removeSavedQuery(label))}
              onSwitchMode={switchMode}
              onGoStrays={() => {
                setFilesSubView("strays");
                switchMode("files");
              }}
              onGoReview={goDoctorReview}
            />
          )}

          <div className="center-col">
            <main className="main-view" ref={mainRef}>
              {!(openContent && (mode === "files" || mode === "search")) && (
                <div className="view-header">
                  <div className="vh-left">
                    <h1>{MODE_TITLES[mode]}</h1>
                    <span className="vh-sub ellipsis" title={viewSubtitle}>{viewSubtitle}</span>
                  </div>
                  <div className="vh-right">
                    {mode === "files" && (
                      <div className="seg tiny-seg">
                        <button className={filesSubView === "files" ? "on" : ""} onClick={() => setFilesSubView("files")}>
                          文档
                        </button>
                        <button className={filesSubView === "strays" ? "on" : ""} onClick={() => setFilesSubView("strays")}>
                          游离 {strayCount}
                        </button>
                        <button className={filesSubView === "trash" ? "on" : ""} onClick={() => setFilesSubView("trash")}>
                          回收站 {trash.length}
                        </button>
                      </div>
                    )}
                    <button
                      className={inspectorOpen ? "icon-btn active-soft" : "icon-btn"}
                      onClick={() => setInspectorOpen((v) => !v)}
                      title="开关右侧 Inspector（Ctrl+Alt+B）"
                      aria-label="开关 Inspector"
                    >
                      <Icon name="columns" size={14} />
                    </button>
                  </div>
                </div>
              )}
              <div className="main-content">{renderMainContent()}</div>
            </main>
            <BottomPanel
              open={bottomOpen}
              tab={bottomTab}
              onTabChange={setBottomTab}
              onClose={() => setBottomOpen(false)}
              refreshKey={compileRefresh}
            />
          </div>

          {inspectorOpen && renderInspector()}
        </div>

        <StatusBar
          root={project.root}
          overview={overview}
          docCount={overview?.doc_count ?? Object.values(statusCounts).reduce((a, b) => a + b, 0)}
          strayCount={strays.length}
          pendingCount={pendingCount}
          onGoFiles={() => {
            setFilesSubView("files");
            switchMode("files");
          }}
          onGoStrays={() => {
            setFilesSubView("strays");
            switchMode("files");
          }}
          onGoApprovals={() => switchMode("approvals")}
          onGoReview={goDoctorReview}
          onGoDisk={() => {
            setDiskTab("ledger");
            switchMode("disk");
          }}
          onSync={() => void syncNow()}
          onGoSettings={() => switchMode("settings")}
        />

        {pendingChord === "g" && (
          <div className="chord-hint" role="status">
            G 和弦：H 今日 · A 审批 · S 检索 · F 文档 · D Doctor · L 磁盘 · T 时间线 · G 图谱 · P 设置
          </div>
        )}

        <CommandPalette
          open={paletteOpen}
          onClose={() => setPaletteOpen(false)}
          onExecute={handlePaletteExecute}
          proposals={proposals}
        />

        {shortcutsOpen && <ShortcutsOverlay onClose={() => setShortcutsOpen(false)} />}

        {peek && (
          <PeekOverlay
            items={peek.items}
            index={peek.index}
            onIndexChange={(i) => setPeek((p) => (p ? { ...p, index: i } : null))}
            onClose={() => setPeek(null)}
            onOpen={(item) => {
              setPeek(null);
              void openFileById(item.id);
            }}
          />
        )}

        {toastNode}
      </div>
    </ListNavContext.Provider>
  );
}
