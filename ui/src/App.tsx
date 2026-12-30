import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api } from "./api";
import type { Entry, FileContent, ProjectInfo, Proposal, StandaloneDoc, Stray, TrashItem } from "./types";
import { Sidebar, type View } from "./components/Sidebar";
import { Viewer } from "./components/Viewer";
import { Inspector } from "./components/Inspector";
import { FileList, GuardPanel, StrayPanel, TrashPanel } from "./components/Panels";
import { ProposalsPanel } from "./components/Proposals";
import { Overview } from "./components/Overview";
import { Empty, Modal, Welcome } from "./components/Common";

const STATUS_TITLE: Record<string, string> = {
  draft: "草稿",
  active: "生效",
  archived: "归档",
};

export function App() {
  const [loaded, setLoaded] = useState(false);
  const [project, setProject] = useState<ProjectInfo | null>(null);
  const [welcomeError, setWelcomeError] = useState<string | null>(null);

  const [view, setView] = useState<View>({ kind: "files", status: null, expiredOnly: false });
  const [query, setQuery] = useState("");
  const [entries, setEntries] = useState<Entry[]>([]);
  const [strays, setStrays] = useState<Stray[]>([]);
  const [trash, setTrash] = useState<TrashItem[]>([]);
  const [proposals, setProposals] = useState<Proposal[]>([]);
  const [expiredCount, setExpiredCount] = useState(0);
  const [version, setVersion] = useState(0);

  const [selected, setSelected] = useState<string | null>(null);
  const [content, setContent] = useState<FileContent | null>(null);
  const [busy, setBusy] = useState(false);

  const [toastMsg, setToastMsg] = useState<{ msg: string; error?: boolean } | null>(null);
  const [confirmTrash, setConfirmTrash] = useState(false);
  const [pendingInit, setPendingInit] = useState<{ path: string; reason: string } | null>(null);
  const [hotkey, setHotkey] = useState("");
  const [standalone, setStandalone] = useState<StandaloneDoc | null>(null);

  const rootRef = useRef<string | null>(null);
  rootRef.current = project?.root ?? null;

  const toast = useCallback((msg: string, isError = false) => {
    setToastMsg({ msg, error: isError });
  }, []);

  useEffect(() => {
    if (!toastMsg) return;
    const t = setTimeout(() => setToastMsg(null), 3600);
    return () => clearTimeout(t);
  }, [toastMsg]);

  useEffect(() => {
    api
      .projectState()
      .then(setProject)
      .catch(() => setProject(null))
      .finally(() => setLoaded(true));
    api
      .hotkey()
      .then(setHotkey)
      .catch(() => undefined);
    api
      .takeStandalone()
      .then((d) => {
        if (d) setStandalone(d);
      })
      .catch(() => undefined);
  }, []);

  // 第二个实例传来一个不在项目中的独立 md 文件（双击 .md 时的常见路径）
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

  const refresh = useCallback(async () => {
    if (!rootRef.current) return;
    try {
      const [info, straysList, trashList, expiredList, propList] = await Promise.all([
        api.projectState(),
        api.strays(),
        api.trashList(),
        api.files({ expiredOnly: true }),
        api.proposals(),
      ]);
      if (info) setProject(info);
      setStrays(straysList);
      setTrash(trashList);
      setProposals(propList);
      setExpiredCount(expiredList.length);
      setVersion((v) => v + 1);

      if (view.kind === "files") {
        setEntries(
          await api.files({
            status: view.status,
            expiredOnly: view.expiredOnly,
            query: query.trim() ? query : null,
          }),
        );
      }
    } catch (e) {
      toast(String(e), true);
    }
  }, [view, query, toast]);

  useEffect(() => {
    if (!project) return;
    const t = setTimeout(() => void refresh(), query ? 180 : 0);
    return () => clearTimeout(t);
  }, [project?.root, view, query, refresh]);

  const openFile = useCallback(async (id: string) => {
    try {
      const c = await api.readFile(id);
      setSelected(c.entry.meta.id);
      setContent(c);
    } catch (e) {
      toast(String(e), true);
    }
  }, [toast]);

  const openByPath = useCallback(
    async (rel: string) => {
      try {
        const c = await api.readFile(rel);
        setSelected(c.entry.meta.id);
        setContent(c);
        setView({ kind: "files", status: null, expiredOnly: false });
      } catch {
        toast(`找不到链接指向的文档：${rel}`, true);
      }
    },
    [toast],
  );

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && selected) setSelected(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [selected]);

  // 启动参数里带的文件：项目就绪后打开一次
  const initialRef = useRef(false);
  useEffect(() => {
    if (!project || initialRef.current) return;
    initialRef.current = true;
    api
      .takeInitialFile()
      .then((rel) => {
        if (rel) void openByPath(rel);
      })
      .catch(() => undefined);
  }, [project, openByPath]);

  // 第二个实例传来的路径：切换项目 / 打开文档
  useEffect(() => {
    const unlisten = listen<{ rel: string | null; switched: boolean }>("open-ref", (ev) => {
      const { rel, switched } = ev.payload;
      const go = async () => {
        if (switched) {
          const info = await api.projectState().catch(() => null);
          setProject(info);
          setSelected(null);
          setContent(null);
          setView({ kind: "files", status: null, expiredOnly: false });
        }
        if (rel) await openByPath(rel);
      };
      void go().catch(() => undefined);
    });
    return () => {
      void unlisten.then((f) => f());
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const switchView = (v: View) => {
    setSelected(null);
    setContent(null);
    setView(v);
  };

  const runMutation = async (fn: () => Promise<unknown>, ok?: string, keepOpen = true) => {
    setBusy(true);
    try {
      await fn();
      await refresh();
      if (keepOpen && selected) await openFile(selected);
      if (ok) toast(ok);
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  const syncNow = () =>
    void runMutation(async () => {
      const r = await api.sync();
      toast(`索引完成：${r.indexed} 个文件，补齐身份 ${r.injected} 个，移除失效 ${r.removed} 个`);
    }, undefined);

  const switchProject = async (init: boolean) => {
    setWelcomeError(null);
    let dir: string | null = null;
    try {
      dir = await api.pickFolder();
      if (!dir) return;
      if (init) {
        setProject(await api.initProject(dir));
      } else {
        setProject(await api.openProject(dir));
      }
      setSelected(null);
      setContent(null);
      setView({ kind: "files", status: null, expiredOnly: false });
    } catch (e) {
      if (!init && dir) {
        setPendingInit({ path: dir, reason: String(e) });
      } else {
        setWelcomeError(String(e));
      }
    }
  };

  const counts = useMemo(() => {
    const out: Record<string, number> = {};
    for (const [k, v] of project?.counts ?? []) out[k] = v;
    return out;
  }, [project]);

  if (!loaded) return <div className="welcome" />;

  if (standalone) {
    const closeStandalone = () => {
      void api
        .closeStandalone()
        .catch(() => undefined)
        .finally(() => setStandalone(null));
    };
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
      <div className="app" style={{ gridTemplateColumns: "1fr" }}>
        <main className="main">
          <div className="topbar">
            <div style={{ minWidth: 0 }}>
              <h1>独立文件 · {standalone.name}</h1>
              <div className="sub">
                {standalone.path} · 不在 Quillbox 项目中：可直接预览 / 编辑保存；要让 Quillbox 管理它，请打开该文件所在目录的项目
              </div>
            </div>
            <button className="btn sm" onClick={closeStandalone}>
              关闭
            </button>
          </div>
          <Viewer
            key={standalone.path}
            content={sfc}
            busy={false}
            onBack={closeStandalone}
            onNavigate={() =>
              toast("独立文件模式不支持跳转：请将该文件所在目录作为 Quillbox 项目打开", true)
            }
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
        </main>
        {toastMsg && <div className={`toast ${toastMsg.error ? "error" : ""}`}>{toastMsg.msg}</div>}
      </div>
    );
  }

  if (!project) {
    return (
      <>
        <Welcome
          onPick={() => void switchProject(false)}
          onInit={() => void switchProject(true)}
          error={welcomeError}
        />
        {pendingInit && (
          <Modal
            title="该文件夹尚未初始化"
            okLabel="初始化并打开"
            onOk={async () => {
              const dir = pendingInit.path;
              setPendingInit(null);
              try {
                const info = await api.initProject(dir);
                setProject(info);
                setWelcomeError(null);
              } catch (e) {
                setWelcomeError(String(e));
              }
            }}
            onCancel={() => setPendingInit(null)}
          >
            <p style={{ margin: 0, fontSize: 13, color: "var(--ink-2)" }}>
              初始化只会创建 <code>.quillbox/</code> 目录和一段 <code>AGENTS.md</code> 约定，不会移动或修改你的任何现有文件。
            </p>
          </Modal>
        )}
        {toastMsg && <div className={`toast ${toastMsg.error ? "error" : ""}`}>{toastMsg.msg}</div>}
      </>
    );
  }

  const viewTitle =
    view.kind === "files"
      ? view.expiredOnly
        ? "已过期"
        : view.status
          ? (STATUS_TITLE[view.status] ?? view.status)
          : "全部文档"
      : view.kind === "strays"
        ? "游离产物"
        : view.kind === "trash"
          ? "回收站"
          : view.kind === "proposals"
            ? "待批准提案"
            : "磁盘守卫";

  return (
    <div className="app">
      <Sidebar
        view={view}
        onView={switchView}
        counts={counts}
        expiredCount={expiredCount}
        strayCount={strays.length}
        trashCount={trash.length}
        pendingProposals={proposals.filter((p) => p.status === "pending").length}
        project={project}
      />

      <main className="main">
        {selected && content ? (
          <Viewer
            key={content.entry.meta.id}
            content={content}
            busy={busy}
            onBack={() => setSelected(null)}
            onNavigate={(rel) => void openByPath(rel)}
            onSave={async (raw) => {
              await runMutation(async () => {
                await api.writeFile(content.entry.meta.id, raw);
              }, "已保存", false);
              await openFile(content.entry.meta.id);
            }}
          />
        ) : (
          <>
            {view.kind === "files" && (
              <div className="topbar">
                <div style={{ minWidth: 0 }}>
                  <h1>{viewTitle}</h1>
                  <div className="sub">
                    {entries.length} 个文件 · {project.name}
                  </div>
                </div>
                <div className="search">
                  <span className="icon">⌕</span>
                  <input
                    placeholder="搜索标题与正文…"
                    value={query}
                    onChange={(e) => setQuery(e.target.value)}
                  />
                </div>
                <button className="btn sm" onClick={() => void switchProject(false)}>
                  切换项目
                </button>
                <button className="btn sm primary" disabled={busy} onClick={syncNow}>
                  同步索引
                </button>
              </div>
            )}
            {view.kind === "strays" && (
              <StrayPanel
                strays={strays}
                onChanged={() => void refresh()}
                toast={toast}
              />
            )}
            {view.kind === "trash" && (
              <TrashPanel
                items={trash}
                onChanged={() => void refresh()}
                toast={toast}
              />
            )}
            {view.kind === "guard" && (
              <GuardPanel version={version} onChanged={() => void refresh()} toast={toast} />
            )}
            {view.kind === "proposals" && (
              <ProposalsPanel proposals={proposals} onChanged={() => void refresh()} toast={toast} />
            )}
            {view.kind === "overview" && (
              <Overview version={version} onOpen={(id) => void openFile(id)} toast={toast} />
            )}
            {view.kind === "files" && (
              <FileList
                entries={entries}
                selectedId={selected}
                onOpen={(id) => void openFile(id)}
              />
            )}
          </>
        )}
      </main>

      {selected && content ? (
        <Inspector
          entry={content.entry}
          busy={busy}
          onSetStatus={(s) =>
            void runMutation(async () => {
              await api.setStatus(content.entry.meta.id, s);
            }, "状态已更新")
          }
          onArchive={() => {
            void runMutation(async () => {
              await api.archive(content.entry.meta.id);
            }, "已归档", false).then(() => {
              setSelected(null);
              setContent(null);
            });
          }}
          onTrash={() => setConfirmTrash(true)}
          onReveal={() => {
            const full = `${project.root.replace(/[\\/]+$/, "")}/${content.entry.rel_path}`;
            void navigator.clipboard
              .writeText(full)
              .then(() => toast("已复制完整路径"))
              .catch(() => toast(full));
          }}
        />
      ) : (
        <aside className="inspector">
          <div className="section">
            <h2 className="panel-title">项目</h2>
            <dl className="kv">
              <dt>名称</dt>
              <dd>{project.name}</dd>
              <dt>路径</dt>
              <dd className="mono">{project.root}</dd>
              <dt>草稿</dt>
              <dd>{counts.draft ?? 0}</dd>
              <dt>生效</dt>
              <dd>{counts.active ?? 0}</dd>
              <dt>已超期</dt>
              <dd>{expiredCount}</dd>
              <dt>游离产物</dt>
              <dd>{strays.length}</dd>
              <dt>回收站</dt>
              <dd>{trash.length}</dd>
            </dl>
          </div>
          <div className="section">
            <h2 className="panel-title">说明</h2>
            <p className="muted" style={{ fontSize: 13, margin: 0, lineHeight: 1.8 }}>
              点左侧任意文件即可秒开阅读。
              <br />
              「文档 / 脚本」长期保留，「报告 / 日志」到期只标记、不删除。
              <br />
              {hotkey ? (
                <>
                  全局快捷键 <code>{hotkey}</code> 可随时唤起本窗口。
                </>
              ) : (
                "可在任意窗口用全局快捷键唤起本窗口。"
              )}
            </p>
          </div>
          {entries.length === 0 && strays.length === 0 && (
            <Empty title="" />
          )}
        </aside>
      )}

      {confirmTrash && content && (
        <Modal
          title="移入回收站"
          danger
          okLabel="移入回收站"
          onOk={() => {
            setConfirmTrash(false);
            const id = content.entry.meta.id;
            void runMutation(async () => {
              await api.trashFile(id);
            }, "已移入回收站，可在左侧恢复", false).then(() => {
              setSelected(null);
              setContent(null);
            });
          }}
          onCancel={() => setConfirmTrash(false)}
        >
          <p style={{ margin: 0, fontSize: 13, color: "var(--ink-2)" }}>
            文件会被移动到 <code>.quillbox/trash/</code> 并保留身份与审计记录，随时可以恢复。
          </p>
        </Modal>
      )}

      {toastMsg && <div className={`toast ${toastMsg.error ? "error" : ""}`}>{toastMsg.msg}</div>}
    </div>
  );
}
