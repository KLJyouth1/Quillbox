import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api";
import type { Proposal, ProposalDetail } from "../types";
import {
  isSnoozedActive,
  isViewedCurrent,
  riskForProposal,
  sortProposalsByRisk,
  viewFingerprint,
  type RiskLevel,
} from "../utils/proposals";

type Toast = (msg: string, isError?: boolean) => void;

export interface UseProposalDeskOptions {
  proposals: Proposal[];
  toast: Toast;
  onRefresh: () => Promise<void> | void;
  enabled?: boolean;
  resetKey?: string | null;
}

export function useProposalDesk(opts: UseProposalDeskOptions) {
  const { proposals, toast, enabled = true, resetKey = null } = opts;
  const [selectedId, setSelectedIdState] = useState<string | null>(null);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [viewedMap, setViewedMap] = useState<Record<string, string>>({});
  const [snoozed, setSnoozed] = useState<Record<string, string>>({});
  const [sessionDecided, setSessionDecided] = useState<Set<string>>(new Set());

  const [detail, setDetail] = useState<ProposalDetail | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);

  const [busyId, setBusyId] = useState<string | null>(null);
  const [rejectOpen, setRejectOpen] = useState(false);
  const [rejectReason, setRejectReason] = useState("");
  const [confirmArmed, setConfirmArmed] = useState(false);

  const rejectRef = useRef<HTMLTextAreaElement | null>(null);
  const detailSeq = useRef(0);
  const confirmTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const autoSelectRef = useRef(true);
  const onRefreshRef = useRef(opts.onRefresh);
  onRefreshRef.current = opts.onRefresh;

  const queuePending = useMemo(() => {
    const pend = proposals.filter((p) => p.status === "pending");
    return sortProposalsByRisk(pend.filter((p) => !isSnoozedActive(snoozed, p.id)));
  }, [proposals, snoozed]);

  const snoozedPending = useMemo(() => {
    const pend = proposals.filter((p) => p.status === "pending");
    return sortProposalsByRisk(pend.filter((p) => isSnoozedActive(snoozed, p.id)));
  }, [proposals, snoozed]);

  const decidedList = useMemo(() => {
    return proposals
      .filter((p) => p.status !== "pending")
      .sort((a, b) => (b.decided_at || "").localeCompare(a.decided_at || ""))
      .slice(0, 30);
  }, [proposals]);

  const orderedList = useMemo(
    () => [...queuePending, ...snoozedPending, ...decidedList],
    [queuePending, snoozedPending, decidedList],
  );

  const refreshSnoozed = useCallback(async () => {
    try {
      const res = await api.proposalSnoozed();
      setSnoozed(res.snoozed ?? {});
    } catch {
      // 搁置表读取失败不阻塞主流程
    }
  }, []);

  useEffect(() => {
    if (!enabled) return;
    void refreshSnoozed();
  }, [enabled, resetKey, refreshSnoozed]);

  // 切换项目时清空跨项目残留裁决状态
  useEffect(() => {
    setSelectedIdState(null);
    setSelectedIds(new Set());
    setViewedMap({});
    setSessionDecided(new Set());
    setDetail(null);
    setRejectOpen(false);
    setRejectReason("");
    setConfirmArmed(false);
    autoSelectRef.current = true;
  }, [resetKey, enabled]);

  const setSelectedId = useCallback((id: string | null) => {
    autoSelectRef.current = false;
    setSelectedIdState(id);
  }, []);

  // 初始队列就绪后自动选中第一条待审，保证键盘流立即可用
  useEffect(() => {
    if (!enabled) return;
    if (autoSelectRef.current && selectedId === null) {
      const first = queuePending[0] ?? orderedList[0];
      if (first) {
        autoSelectRef.current = false;
        setSelectedIdState(first.id);
      }
    }
  }, [enabled, selectedId, queuePending, orderedList]);

  // 拉取选中提案详情：序号竞态保护，防止快速 J/K 时旧响应覆盖新提案
  useEffect(() => {
    if (!enabled || !selectedId) {
      setDetail(null);
      setDetailLoading(false);
      setDetailError(null);
      return;
    }
    const seq = ++detailSeq.current;
    setDetailLoading(true);
    setDetailError(null);
    api
      .proposalDetail(selectedId)
      .then((d) => {
        if (seq !== detailSeq.current) return;
        setDetail(d);
        setDetailLoading(false);
      })
      .catch((e) => {
        if (seq !== detailSeq.current) return;
        setDetail(null);
        setDetailError(String(e));
        setDetailLoading(false);
      });
  }, [enabled, selectedId]);

  // 切换提案时重置内联退回框与二次确认倒计时
  useEffect(() => {
    setRejectOpen(false);
    setRejectReason("");
    setConfirmArmed(false);
    if (confirmTimer.current) {
      clearTimeout(confirmTimer.current);
      confirmTimer.current = null;
    }
  }, [selectedId]);

  useEffect(() => {
    return () => {
      if (confirmTimer.current) clearTimeout(confirmTimer.current);
    };
  }, []);

  useEffect(() => {
    if (rejectOpen) {
      requestAnimationFrame(() => rejectRef.current?.focus());
    }
  }, [rejectOpen]);

  const currentProposal: Proposal | undefined = useMemo(() => {
    if (!selectedId) return undefined;
    return (
      proposals.find((p) => p.id === selectedId) ??
      (detail && detail.proposal.id === selectedId ? detail.proposal : undefined)
    );
  }, [proposals, selectedId, detail]);

  const detailMatches = !!(detail && selectedId && detail.proposal.id === selectedId);
  const riskLevel: RiskLevel = riskForProposal({
    kind: currentProposal?.kind ?? detail?.proposal.kind ?? "",
    risk_level: detailMatches ? detail?.risk_level : undefined,
  });
  const viewedCurrent = detailMatches && currentProposal
    ? isViewedCurrent(viewedMap, detail!.proposal)
    : false;

  const disarmConfirm = useCallback(() => {
    setConfirmArmed(false);
    if (confirmTimer.current) {
      clearTimeout(confirmTimer.current);
      confirmTimer.current = null;
    }
  }, []);

  const toggleViewedCurrent = useCallback(() => {
    const pr = detailMatches && detail ? detail.proposal : currentProposal;
    if (!pr) return;
    const fp = viewFingerprint(pr);
    setViewedMap((prev) => {
      const next = { ...prev };
      if (next[pr.id] === fp) delete next[pr.id];
      else next[pr.id] = fp;
      return next;
    });
  }, [currentProposal, detail, detailMatches]);

  const computeNextPendingId = useCallback(
    (excludeIds: Set<string>, currentSnoozed: Record<string, string>): string | null => {
      const idx = orderedList.findIndex((p) => p.id === selectedId);
      const rotated =
        idx >= 0 ? [...orderedList.slice(idx + 1), ...orderedList.slice(0, idx)] : orderedList;
      const nextP = rotated.find(
        (p) =>
          p.status === "pending" &&
          !excludeIds.has(p.id) &&
          !isSnoozedActive(currentSnoozed, p.id),
      );
      if (nextP) return nextP.id;
      const fallback = rotated.find((p) => !excludeIds.has(p.id));
      return fallback?.id ?? null;
    },
    [orderedList, selectedId],
  );

  const approveBlockedReason = useCallback((): string | null => {
    const pr = currentProposal;
    if (!pr) return "请先选择一条提案";
    if (pr.status !== "pending") return "该提案已裁决，无需重复批准";
    if (!detail || !detailMatches) return "预演详情尚未加载完成，请稍候再批准";
    if (detail.args_integrity_ok === false) {
      return "安全拦截：参数哈希不一致，已禁止批准";
    }
    const r = detail.risk_level || riskForProposal(pr);
    if (r === "high" && !isViewedCurrent(viewedMap, detail.proposal)) {
      return "高风险操作需先勾选「我已核对预演」（可按 Space 勾选）";
    }
    return null;
  }, [currentProposal, detail, detailMatches, viewedMap]);

  const canApprove = approveBlockedReason() === null;

  const requestApprove = useCallback(async () => {
    const blocked = approveBlockedReason();
    if (blocked) {
      toast(
        blocked,
        blocked.includes("安全拦截") || blocked.includes("参数哈希"),
      );
      return;
    }
    const pr = detail!.proposal;
    const risk = detail!.risk_level || riskForProposal(pr);
    if (risk === "high" && !confirmArmed) {
      setConfirmArmed(true);
      if (confirmTimer.current) clearTimeout(confirmTimer.current);
      confirmTimer.current = setTimeout(() => {
        setConfirmArmed(false);
        confirmTimer.current = null;
      }, 3000);
      toast("高风险操作：请在 3 秒内再次点击确认执行（或再按一次 1）");
      return;
    }

    disarmConfirm();
    setBusyId(pr.id);
    try {
      const done = await api.proposalApprove(pr.id);
      setSessionDecided((prev) => new Set(prev).add(pr.id));
      setRejectOpen(false);
      toast(`已批准并执行：${done.result || pr.id}`);
      const nextId = computeNextPendingId(new Set([pr.id]), snoozed);
      setSelectedId(nextId);
      await onRefreshRef.current();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusyId(null);
    }
  }, [
    approveBlockedReason,
    confirmArmed,
    computeNextPendingId,
    detail,
    disarmConfirm,
    setSelectedId,
    snoozed,
    toast,
  ]);

  const openReject = useCallback(() => {
    if (!currentProposal || currentProposal.status !== "pending") {
      toast("只能退回处于待审状态的提案");
      return;
    }
    disarmConfirm();
    setRejectOpen(true);
  }, [currentProposal, disarmConfirm, toast]);

  const submitReject = useCallback(
    async (reasonOverride?: string) => {
      const pr = currentProposal;
      if (!pr || pr.status !== "pending" || busyId) return;
      const reason = (reasonOverride ?? rejectReason).trim();
      setBusyId(pr.id);
      try {
        await api.proposalReject(pr.id, reason);
        setSessionDecided((prev) => new Set(prev).add(pr.id));
        setRejectOpen(false);
        setRejectReason("");
        toast(`已退回提案 ${pr.id}，理由已写入审计`);
        const nextId = computeNextPendingId(new Set([pr.id]), snoozed);
        setSelectedId(nextId);
        await onRefreshRef.current();
      } catch (e) {
        toast(String(e), true);
      } finally {
        setBusyId(null);
      }
    },
    [busyId, computeNextPendingId, currentProposal, rejectReason, setSelectedId, snoozed, toast],
  );

  const snooze = useCallback(
    async (ids: string[], hours: number) => {
      if (ids.length === 0 || busyId) return;
      setBusyId(ids[0]);
      try {
        const res = await api.proposalSnooze(ids, hours);
        const nextSnoozed = res.snoozed ?? {};
        setSnoozed(nextSnoozed);
        toast(
          hours <= 0
            ? "已取消搁置，回到待审队列"
            : `已搁置 ${hours >= 24 ? `${hours / 24} 天` : `${hours} 小时`}，自动前进下一条`,
        );
        if (selectedId && ids.includes(selectedId) && hours > 0) {
          setSelectedId(computeNextPendingId(new Set(ids), nextSnoozed));
        }
        await onRefreshRef.current();
      } catch (e) {
        toast(String(e), true);
      } finally {
        setBusyId(null);
      }
    },
    [busyId, computeNextPendingId, selectedId, setSelectedId, toast],
  );

  const snoozeCurrent = useCallback(
    async (hours = 24) => {
      if (!selectedId) return;
      await snooze([selectedId], hours);
    },
    [selectedId, snooze],
  );

  const effectiveMultiIds = useCallback((): string[] => {
    const set = new Set(selectedIds);
    if (selectedId && set.size > 0) set.add(selectedId);
    else if (selectedIds.size === 0) return [];
    return orderedList.filter((p) => set.has(p.id)).map((p) => p.id);
  }, [orderedList, selectedId, selectedIds]);

  const toggleMulti = useCallback(
    (id: string) => {
      setSelectedIds((prev) => {
        const next = new Set(prev);
        if (next.has(id)) next.delete(id);
        else next.add(id);
        return next;
      });
    },
    [],
  );

  const clearMulti = useCallback(() => setSelectedIds(new Set()), []);

  const mergeSelected = useCallback(async () => {
    const ids = effectiveMultiIds();
    if (ids.length < 2 || busyId) return;
    const keepId = selectedId && ids.includes(selectedId) ? selectedId : ids[0];
    const dropIds = ids.filter((id) => id !== keepId);
    setBusyId(keepId);
    try {
      const res = await api.proposalMerge(keepId, dropIds);
      toast(
        `已合并归档 ${res.merged.length} 条重复提案至 ${res.keep_id}${res.skipped.length ? `，跳过 ${res.skipped.length} 条` : ""}`,
      );
      setSelectedIds(new Set());
      autoSelectRef.current = false;
      setSelectedId(keepId);
      await onRefreshRef.current();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusyId(null);
    }
  }, [busyId, effectiveMultiIds, selectedId, setSelectedId, toast]);

  const mergeFromKey = useCallback(async () => {
    if (effectiveMultiIds().length < 2) {
      toast("先用 X 多选至少 2 条重复提案再合并");
      return;
    }
    await mergeSelected();
  }, [effectiveMultiIds, mergeSelected, toast]);

  const batchApproveLowRisk = useCallback(async () => {
    const ids = new Set(effectiveMultiIds());
    const targets = proposals.filter((p) => {
      if (p.status !== "pending" || !ids.has(p.id)) return false;
      return riskForProposal(p) !== "high" || p.kind === "gc" || p.kind === "cache_clean";
    });
    if (targets.length === 0) {
      toast("所选提案中没有可批量批准的低/中风险待审提案", true);
      return;
    }
    setBusyId(targets[0].id);
    let okCount = 0;
    let failCount = 0;
    const doneIds = new Set<string>();
    try {
      for (const p of targets) {
        try {
          await api.proposalApprove(p.id);
          okCount++;
          doneIds.add(p.id);
        } catch {
          failCount++;
        }
      }
      const skippedHigh = proposals.filter(
        (p) => p.status === "pending" && ids.has(p.id) && riskForProposal(p) === "high",
      ).length;
      toast(
        `已批准 ${okCount} 条，跳过 ${skippedHigh} 条高风险（需逐条核对）${failCount ? `，${failCount} 条执行失败` : ""}`,
        failCount > 0,
      );
      setSessionDecided((prev) => new Set([...prev, ...doneIds]));
      setSelectedIds(new Set());
      const nextId = computeNextPendingId(doneIds, snoozed);
      setSelectedId(nextId);
      await onRefreshRef.current();
    } finally {
      setBusyId(null);
    }
  }, [computeNextPendingId, effectiveMultiIds, proposals, setSelectedId, snoozed, toast]);

  // 供全局键盘 Escape 链询问本地浮层状态
  const handleEscapeLayer = useCallback((): boolean => {
    if (confirmArmed) {
      disarmConfirm();
      return true;
    }
    if (rejectOpen) {
      setRejectOpen(false);
      return true;
    }
    if (selectedIds.size > 0) {
      setSelectedIds(new Set());
      return true;
    }
    return false;
  }, [confirmArmed, disarmConfirm, rejectOpen, selectedIds.size]);

  return {
    proposals,
    selectedId,
    setSelectedId,
    selectedIds,
    setSelectedIds,
    toggleMulti,
    clearMulti,
    effectiveMultiIds,
    viewedMap,
    setViewedMap,
    viewedCurrent,
    toggleViewedCurrent,
    snoozed,
    setSnoozed,
    refreshSnoozed,
    sessionDecided,
    queuePending,
    snoozedPending,
    decidedList,
    orderedList,
    currentProposal,
    detail: detailMatches ? detail : null,
    detailLoading,
    detailError,
    reloadDetail: async () => {
      if (!selectedId) return;
      setDetailLoading(true);
      try {
        const d = await api.proposalDetail(selectedId);
        if (d.proposal.id === selectedId) setDetail(d);
        setDetailError(null);
      } catch (e) {
        setDetailError(String(e));
      } finally {
        setDetailLoading(false);
      }
    },
    busyId,
    rejectOpen,
    setRejectOpen,
    rejectReason,
    setRejectReason,
    rejectRef,
    confirmArmed,
    disarmConfirm,
    riskLevel,
    canApprove,
    approveBlockedReason,
    requestApprove,
    openReject,
    submitReject,
    snooze,
    snoozeCurrent,
    mergeSelected,
    mergeFromKey,
    batchApproveLowRisk,
    handleEscapeLayer,
  };
}

export type ProposalDesk = ReturnType<typeof useProposalDesk>;
