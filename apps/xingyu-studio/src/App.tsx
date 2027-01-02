import React, { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  BookMarked,
  Download,
  Globe,
  Keyboard,
  Mic,
  Monitor,
  Moon,
  Palette,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  Sun,
  Wrench,
  X,
} from "lucide-react";
import { api } from "./api";
import { AdvancedPage } from "./pages/AdvancedPage";
import { AiPage } from "./pages/AiPage";
import { AppearancePage } from "./pages/AppearancePage";
import { CommonPage } from "./pages/CommonPage";
import { DictPage } from "./pages/DictPage";
import { EcosystemPage } from "./pages/EcosystemPage";
import { KeysPage } from "./pages/KeysPage";
import { VoicePage } from "./pages/VoicePage";
import type {
  AdvancedSettings,
  AiSettings,
  AppCompatSettings,
  AppUpdateInfo,
  AppUpdateProgress,
  AppearanceSettings,
  AssetUpdateProgress,
  AssetUpdateReport,
  AutoUpdateStatusView,
  BootstrapState,
  DictSettings,
  ExtraDictStatus,
  FloatingBarSettings,
  FuzzyPinyinSettings,
  HotkeySettings,
  InputSettings,
  NavSection,
  ReloadStatus,
  VoiceSettings,
  XingYuSettings,
} from "./types";

function fmtAppUpdateBytes(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function fmtAppUpdateSpeed(bps: number): string {
  if (bps >= 1024 * 1024) return `${(bps / (1024 * 1024)).toFixed(1)} MB/s`;
  if (bps >= 1024) return `${Math.round(bps / 1024)} KB/s`;
  return `${bps} B/s`;
}

type ColorMode = "system" | "light" | "dark";

const NAV_ITEMS: { id: NavSection; label: string; short: string; icon: React.ReactNode }[] = [
  { id: "common", label: "常用", short: "常用", icon: <SlidersHorizontal /> },
  { id: "appearance", label: "外观与状态栏", short: "外观", icon: <Palette /> },
  { id: "keys", label: "按键与快捷键", short: "按键", icon: <Keyboard /> },
  { id: "dict", label: "词库与同步", short: "词库", icon: <BookMarked /> },
  { id: "ai", label: "AI 混输", short: "AI", icon: <Sparkles /> },
  { id: "voice", label: "语音听写", short: "语音", icon: <Mic /> },
  { id: "advanced", label: "高级", short: "高级", icon: <Wrench /> },
  { id: "ecosystem", label: "更新与关于", short: "关于", icon: <Globe /> },
];

function applyColorScheme(mode: ColorMode) {
  const meta = document.querySelector<HTMLMetaElement>('meta[name="color-scheme"]');
  if (meta) {
    meta.content = mode === "system" ? "light dark" : mode;
  }
  try {
    if (mode === "system") {
      localStorage.removeItem("xingyu-color-scheme");
    } else {
      localStorage.setItem("xingyu-color-scheme", mode);
    }
  } catch {
    // ignore storage restriction
  }
}

export default function App() {
  const [section, setSection] = useState<NavSection>("common");
  const [boot, setBoot] = useState<BootstrapState | null>(null);
  const [bootError, setBootError] = useState<string | null>(null);
  const [colorMode, setColorMode] = useState<ColorMode>(() => {
    try {
      const s = localStorage.getItem("xingyu-color-scheme");
      if (s === "light" || s === "dark") return s;
    } catch {
      // ignore
    }
    return "system";
  });
  const [toast, setToast] = useState<{ text: string; isError?: boolean } | null>(null);
  const settingsRef = useRef<XingYuSettings | null>(null);
  const lastCommittedSettingsRef = useRef<XingYuSettings | null>(null);
  const lastCommittedAuthRevRef = useRef<number>(0);
  const saveTimerRef = useRef<number | null>(null);
  const settingsSeqRef = useRef<number>(0);
  const prefsSeqRef = useRef<number>(0);
  const saveChainRef = useRef<Promise<void>>(Promise.resolve());
  const accountOpChainRef = useRef<Promise<void>>(Promise.resolve());
  const accountEpochRef = useRef<number>(0);
  const switchingAccountRef = useRef<boolean>(false);
  const bootstrapStaleRef = useRef<boolean>(false);
  const [bootstrapStale, setBootstrapStale] = useState<boolean>(false);
  const [updateInfo, setUpdateInfo] = useState<AppUpdateInfo | null>(null);
  const [updateProgress, setUpdateProgress] = useState<AppUpdateProgress | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState<boolean>(false);
  const [installingUpdate, setInstallingUpdate] = useState<boolean>(false);
  const [dismissedUpdateVer, setDismissedUpdateVer] = useState<string>("");
  const [updateModalOpen, setUpdateModalOpen] = useState<boolean>(false);
  const [updateAutoCountdown, setUpdateAutoCountdown] = useState<number | null>(null);
  const [autoUpdateStatus, setAutoUpdateStatus] = useState<AutoUpdateStatusView | null>(null);
  const [dictUpdateProgress, setDictUpdateProgress] = useState<AssetUpdateProgress | null>(null);
  const [modelUpdateProgress, setModelUpdateProgress] = useState<AssetUpdateProgress | null>(null);
  const [updatingDicts, setUpdatingDicts] = useState<boolean>(false);
  const [updatingModels, setUpdatingModels] = useState<boolean>(false);
  const [extraDictsSyncSnapshot, setExtraDictsSyncSnapshot] = useState<{
    seq: number;
    dicts: ExtraDictStatus[];
  } | null>(null);
  const [modelsUpdatedVersion, setModelsUpdatedVersion] = useState<number>(0);
  const [migratingLegacy, setMigratingLegacy] = useState<boolean>(false);
  const [lastReloadFailed, setLastReloadFailed] = useState<boolean>(false);
  const [unresolvedOpError, setUnresolvedOpError] = useState<string | null>(null);
  // R4-30: Incremented strictly AFTER backend `patchSettings` completes (never a fixed timer!)
  const [syncSaveVersion, setSyncSaveVersion] = useState<number>(0);
  const toastTimerRef = useRef<number | null>(null);
  const pendingPatchRef = useRef<Record<string, unknown>>({});
  const failedPatchRef = useRef<Record<string, unknown>>({});
  const pendingAuthBumpRef = useRef<boolean>(false);
  const failedAuthBumpRef = useRef<boolean>(false);
  const inFlightPatchesRef = useRef<Map<number, Record<string, unknown>>>(new Map());
  const nextInFlightPatchIdRef = useRef<number>(0);
  const localAiOpBusyRef = useRef<boolean>(false);
  const unresolvedOpErrorRef = useRef<string | null>(null);
  const activeSaveErrorCountRef = useRef<number>(0);
  const bootPlatformRef = useRef<string>("");
  const installingUpdateRef = useRef<boolean>(false);
  const updateModalOpenRef = useRef<boolean>(false);
  const dismissedUpdateVerRef = useRef<string>("");
  const appCheckRunningRef = useRef<boolean>(false);
  const updatingDictsRef = useRef<boolean>(false);
  const updatingModelsRef = useRef<boolean>(false);
  const updateModalRef = useRef<HTMLDivElement | null>(null);
  const updateModalPrimaryBtnRef = useRef<HTMLButtonElement | null>(null);
  const updateModalPrevFocusRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    bootPlatformRef.current = boot?.platform ?? "";
  }, [boot?.platform]);

  useEffect(() => {
    installingUpdateRef.current = installingUpdate;
  }, [installingUpdate]);

  useEffect(() => {
    updateModalOpenRef.current = updateModalOpen;
  }, [updateModalOpen]);

  useEffect(() => {
    dismissedUpdateVerRef.current = dismissedUpdateVer;
  }, [dismissedUpdateVer]);

  const extractUrlOriginKey = (raw: string): string => {
    const trimmed = (raw ?? "").trim();
    try {
      const u = new URL(trimmed);
      return `${u.protocol.toLowerCase()}//${u.host.toLowerCase()}`;
    } catch {
      return trimmed.replace(/\/+$/, "");
    }
  };

  // BAR03-C + R4-22 + R9-04: Treat `skin_overrides` as whole-object replacement, preserve the EARLIEST
  // `__custom_phrases_baseline` AND earliest `__webdav_cred_guard` baseline (`expected_url`/`expected_username`)
  // while OR-combining `sets_url`/`sets_username` when coalescing failed patches with newer queued patches!
  const mergePlainPatch = (target: Record<string, unknown>, src: Record<string, unknown>) => {
    for (const [k, v] of Object.entries(src)) {
      if (k === "__custom_phrases_baseline") {
        if (!(k in target)) {
          target[k] = v;
        }
      } else if (k === "__webdav_cred_guard" && v !== null && typeof v === "object") {
        const nextG = v as {
          expected_url?: string;
          expected_username?: string;
          sets_url?: boolean;
          sets_username?: boolean;
        };
        const prevG = target[k] as
          | {
              expected_url?: string;
              expected_username?: string;
              sets_url?: boolean;
              sets_username?: boolean;
            }
          | undefined;
        const srcSync =
          src.sync !== null && typeof src.sync === "object"
            ? (src.sync as Record<string, unknown>)
            : null;
        const srcSetsUrl = Boolean(nextG.sets_url || (srcSync && "e2ee_webdav_url" in srcSync));
        const srcSetsUser = Boolean(nextG.sets_username || (srcSync && "e2ee_webdav_username" in srcSync));
        if (prevG && typeof prevG === "object") {
          target[k] = {
            expected_url: srcSetsUrl
              ? (nextG.expected_url ?? prevG.expected_url ?? "")
              : (prevG.expected_url ?? nextG.expected_url ?? ""),
            expected_username: srcSetsUser
              ? (nextG.expected_username ?? prevG.expected_username ?? "")
              : (prevG.expected_username ?? nextG.expected_username ?? ""),
            sets_url: Boolean(prevG.sets_url || srcSetsUrl),
            sets_username: Boolean(prevG.sets_username || srcSetsUser),
          };
        } else {
          target[k] = {
            expected_url: nextG.expected_url ?? "",
            expected_username: nextG.expected_username ?? "",
            sets_url: srcSetsUrl,
            sets_username: srcSetsUser,
          };
        }
      } else if (k === "__ai_cred_guard" && v !== null && typeof v === "object") {
        const nextG = v as { expected_url?: string; sets_url?: boolean };
        const prevG = target[k] as { expected_url?: string; sets_url?: boolean } | undefined;
        const srcAi =
          src.ai !== null && typeof src.ai === "object"
            ? (src.ai as Record<string, unknown>)
            : null;
        const srcSetsUrl = Boolean(nextG.sets_url || (srcAi && "endpoint_url" in srcAi));
        const srcSetsToken = Boolean(srcAi && "api_token" in srcAi);
        if (prevG && typeof prevG === "object") {
          const prevOrigin = extractUrlOriginKey(prevG.expected_url ?? "");
          const nextOrigin = extractUrlOriginKey(nextG.expected_url ?? "");
          // AI07: NEVER overwrite a prior token's origin guard when merging a token-only edit
          // or a cross-origin URL switch!
          if (srcSetsUrl && srcSetsToken) {
            target[k] = {
              expected_url: nextG.expected_url ?? "",
              sets_url: true,
            };
          } else if (srcSetsUrl) {
            // Standalone URL switch onto an earlier token edit: clear the earlier token if origin changed!
            if (prevOrigin !== nextOrigin && target.ai && typeof target.ai === "object") {
              (target.ai as Record<string, unknown>).api_token = "";
            }
            target[k] = {
              expected_url: nextG.expected_url ?? "",
              sets_url: true,
            };
          } else if (srcSetsToken) {
            target[k] = {
              expected_url: nextG.expected_url ?? prevG.expected_url ?? "",
              sets_url: Boolean(prevG.sets_url && prevOrigin === nextOrigin),
            };
          } else {
            target[k] = {
              expected_url: prevG.expected_url ?? nextG.expected_url ?? "",
              sets_url: Boolean(prevG.sets_url),
            };
          }
        } else {
          target[k] = {
            expected_url: nextG.expected_url ?? "",
            sets_url: srcSetsUrl,
          };
        }
      } else if (k === "skin_overrides") {
        target[k] = v;
      } else if (
        v !== null &&
        typeof v === "object" &&
        !Array.isArray(v) &&
        target[k] !== null &&
        typeof target[k] === "object" &&
        !Array.isArray(target[k])
      ) {
        mergePlainPatch(target[k] as Record<string, unknown>, v as Record<string, unknown>);
      } else {
        target[k] = v;
      }
    }
    // R11-01: When a standalone `e2ee_webdav_url` or `e2ee_webdav_username` edit merges onto an existing
    // `__webdav_cred_guard` (e.g. failed password patch followed by same-origin URL `/one -> /two`), advance
    // the guard's `expected_url` / `expected_username` and `sets_*` flags to the merged payload's new value!
    const tgtGuard = target.__webdav_cred_guard as
      | {
          expected_url?: string;
          expected_username?: string;
          sets_url?: boolean;
          sets_username?: boolean;
        }
      | undefined;
    const srcSyncObj =
      src.sync !== null && typeof src.sync === "object"
        ? (src.sync as Record<string, unknown>)
        : null;
    if (tgtGuard && typeof tgtGuard === "object" && srcSyncObj) {
      if ("e2ee_webdav_url" in srcSyncObj) {
        tgtGuard.expected_url = String(srcSyncObj.e2ee_webdav_url ?? "");
        tgtGuard.sets_url = true;
      }
      if ("e2ee_webdav_username" in srcSyncObj) {
        tgtGuard.expected_username = String(srcSyncObj.e2ee_webdav_username ?? "");
        tgtGuard.sets_username = true;
      }
    }
    const tgtAiGuard = target.__ai_cred_guard as
      | { expected_url?: string; sets_url?: boolean }
      | undefined;
    const srcAiObj =
      src.ai !== null && typeof src.ai === "object"
        ? (src.ai as Record<string, unknown>)
        : null;
    if (srcAiObj && "endpoint_url" in srcAiObj && !("api_token" in srcAiObj)) {
      const tgtAi =
        target.ai !== null && typeof target.ai === "object"
          ? (target.ai as Record<string, unknown>)
          : null;
      const newUrl = String(srcAiObj.endpoint_url ?? "");
      const nextOrigin = extractUrlOriginKey(newUrl);
      const hasPrevGuard = Boolean(
        tgtAiGuard && typeof tgtAiGuard === "object" && typeof tgtAiGuard.expected_url === "string"
      );
      const prevGuardOrigin = hasPrevGuard
        ? extractUrlOriginKey(tgtAiGuard!.expected_url ?? "")
        : null;
      if (hasPrevGuard && prevGuardOrigin !== nextOrigin && tgtAi) {
        tgtAi.api_token = "";
      }
      if (tgtAiGuard && typeof tgtAiGuard === "object") {
        // AI07: Only advance sets_url when token was cleared or origin matched; never disguise a stale token!
        if (!hasPrevGuard || prevGuardOrigin === nextOrigin) {
          tgtAiGuard.expected_url = newUrl;
          tgtAiGuard.sets_url = true;
        }
      }
    }
  };

  // R9-04 + R11-01 + AI07: Recompute `__webdav_cred_guard` and `__ai_cred_guard` from the FINAL
  // merged payload right before dispatch.
  const finalizeOutgoingPatch = (payload: Record<string, unknown>) => {
    const aiG = payload.__ai_cred_guard as
      | { expected_url?: string; sets_url?: boolean }
      | undefined;
    if (aiG && typeof aiG === "object") {
      const aiObj =
        payload.ai !== null && typeof payload.ai === "object"
          ? (payload.ai as Record<string, unknown>)
          : null;
      const touchesToken = Boolean(aiObj && "api_token" in aiObj);
      if (!touchesToken) {
        delete payload.__ai_cred_guard;
      } else {
        const setsUrl = Boolean(aiObj && "endpoint_url" in aiObj);
        payload.__ai_cred_guard = {
          expected_url: setsUrl ? String(aiObj?.endpoint_url ?? "") : (aiG.expected_url ?? ""),
          sets_url: setsUrl,
        };
      }
    }
    const g = payload.__webdav_cred_guard as
      | {
          expected_url?: string;
          expected_username?: string;
          sets_url?: boolean;
          sets_username?: boolean;
        }
      | undefined;
    if (!g || typeof g !== "object") return;
    const syncObj =
      payload.sync !== null && typeof payload.sync === "object"
        ? (payload.sync as Record<string, unknown>)
        : null;
    const touchesCreds = Boolean(
      syncObj && ("e2ee_webdav_username" in syncObj || "e2ee_webdav_password" in syncObj)
    );
    if (!touchesCreds) {
      delete payload.__webdav_cred_guard;
      return;
    }
    const setsUrl = Boolean(syncObj && "e2ee_webdav_url" in syncObj);
    const setsUser = Boolean(syncObj && "e2ee_webdav_username" in syncObj);
    payload.__webdav_cred_guard = {
      expected_url: setsUrl ? String(syncObj?.e2ee_webdav_url ?? "") : (g.expected_url ?? ""),
      expected_username: setsUser ? String(syncObj?.e2ee_webdav_username ?? "") : (g.expected_username ?? ""),
      sets_url: setsUrl,
      sets_username: setsUser,
    };
  };

  // BAR03-H + AI07: Overlay ALL uncommitted edits (failed -> queued in-flight -> debounced pending) on top of an
  // authoritative base snapshot while STRICTLY isolating any token-only AI draft whose origin disagrees with the
  // base snapshot's `endpoint_url` so origin-A's token can NEVER be combined with origin-B's URL in UI state!
  const overlayUncommittedEdits = (base: XingYuSettings): XingYuSettings => {
    const hasFailed = Object.keys(failedPatchRef.current).length > 0;
    const hasInFlight = inFlightPatchesRef.current.size > 0;
    const hasPending = Object.keys(pendingPatchRef.current).length > 0;
    if (!hasFailed && !hasInFlight && !hasPending) return base;
    const cloned = JSON.parse(JSON.stringify(base)) as Record<string, unknown>;
    const applySafely = (patch: Record<string, unknown>) => {
      const pAi =
        patch.ai !== null && typeof patch.ai === "object"
          ? (patch.ai as Record<string, unknown>)
          : null;
      const pGuard = patch.__ai_cred_guard as { expected_url?: string; sets_url?: boolean } | undefined;
      const curAi = (cloned.ai as Record<string, unknown> | undefined) ?? {};
      const curUrl = String(curAi.endpoint_url ?? "");
      if (pAi && "api_token" in pAi && !("endpoint_url" in pAi)) {
        const expectedUrl = pGuard?.expected_url ?? "";
        if (!pGuard || extractUrlOriginKey(curUrl) !== extractUrlOriginKey(expectedUrl)) {
          // AI07: Isolate conflicting token-only draft (including empty-origin drafts) from a different origin!
          const filteredAi: Record<string, unknown> = { ...pAi };
          delete filteredAi.api_token;
          const filteredPatch: Record<string, unknown> = { ...patch, ai: filteredAi };
          delete filteredPatch.__ai_cred_guard;
          mergePlainPatch(cloned, filteredPatch);
          return;
        }
      }
      if (pAi && "endpoint_url" in pAi && !("api_token" in pAi)) {
        const nextUrl = String(pAi.endpoint_url ?? "");
        if (extractUrlOriginKey(curUrl) !== extractUrlOriginKey(nextUrl)) {
          // AI07: Overlaying a URL-only patch from origin A onto a base snapshot carrying origin B's token
          // MUST clear origin B's token so (urlA, tokB) can NEVER exist in UI state!
          if (cloned.ai && typeof cloned.ai === "object") {
            (cloned.ai as Record<string, unknown>).api_token = "";
          }
        }
      }
      mergePlainPatch(cloned, patch);
    };
    if (hasFailed) applySafely(failedPatchRef.current);
    for (const p of inFlightPatchesRef.current.values()) {
      applySafely(p);
    }
    if (hasPending) applySafely(pendingPatchRef.current);
    delete cloned.__custom_phrases_baseline;
    delete cloned.__webdav_cred_guard;
    delete cloned.__ai_cred_guard;
    return cloned as unknown as XingYuSettings;
  };

  const showToast = useCallback((text: string, isError = false, durationMs = 3200) => {
    setToast({ text, isError });
    if (toastTimerRef.current) window.clearTimeout(toastTimerRef.current);
    toastTimerRef.current = window.setTimeout(() => setToast(null), durationMs);
  }, []);

  // APP01-E: Distinguish server liveness from hot-reload outcome — "failed" means the server pipe existed
  // (service IS running) while hot-reload failed, so never mislabel a live server as standby/stopped!
  const serverRunningFromReload = (reloadStatus: ReloadStatus): boolean => reloadStatus !== "not_running";

  // APP01-E: Track latest hot-reload failure synchronously in a ref so refreshBootstrap preserves
  // a failed reload warning from an already-in-flight save even when the retry batch has no new patch!
  const lastReloadFailedRef = useRef(false);
  const updateLastReloadFailed = useCallback((failed: boolean) => {
    lastReloadFailedRef.current = failed;
    setLastReloadFailed(failed);
  }, []);

  const reportSaveToast = useCallback(
    (baseOkMsg: string | null, reloadStatus: ReloadStatus) => {
      updateLastReloadFailed(reloadStatus === "failed" || reloadStatus === "dict_reload_failed");
      if (reloadStatus === "dict_reload_failed") {
        const prefix = baseOkMsg ? `${baseOkMsg}（已保存）` : "配置已保存";
        showToast(`${prefix}，但扩展词库未能重新加载，请前往词库页检查并重试`, true, 6500);
      } else if (reloadStatus === "failed") {
        const prefix = baseOkMsg ? `${baseOkMsg}（已保存）` : "配置已保存";
        showToast(`${prefix}，但未能通知输入法服务刷新，请点击重试或重启输入法`, true, 6000);
      } else if (reloadStatus === "not_running") {
        if (baseOkMsg) {
          showToast(`${baseOkMsg}（已保存，下次切换至星语输入法时生效）`, false, 4000);
        }
      } else if (baseOkMsg) {
        showToast(baseOkMsg, false, 3200);
      }
    },
    [showToast, updateLastReloadFailed]
  );

  const loadInitialBootstrap = useCallback(() => {
    setBootError(null);
    const epoch = accountEpochRef.current;
    const sSeq = settingsSeqRef.current;
    const pSeq = prefsSeqRef.current;
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || sSeq !== settingsSeqRef.current || pSeq !== prefsSeqRef.current) return;
      try {
        const data = await api.getBootstrap();
        if (epoch !== accountEpochRef.current || sSeq !== settingsSeqRef.current || pSeq !== prefsSeqRef.current) return;
        bootstrapStaleRef.current = false;
        setBootstrapStale(false);
        setBootError(null);
        lastCommittedSettingsRef.current = data.settings;
        lastCommittedAuthRevRef.current = data.e2ee_auth_rev;
        settingsRef.current = data.settings;
        setBoot(data);
      } catch (err) {
        if (epoch === accountEpochRef.current) {
          const msg = `加载本地配置失败：${err}`;
          setBootError(msg);
          showToast(msg, true, 6000);
        }
      }
    });
    saveChainRef.current = task.catch(() => {});
  }, [showToast]);

  useEffect(() => {
    loadInitialBootstrap();
  }, [loadInitialBootstrap]);

  const handleColorMode = (mode: ColorMode) => {
    setColorMode(mode);
    applyColorScheme(mode);
  };

  // BAR03-A / BAR03-B / BAR03-G: Serialize focus refresh INSIDE saveChainRef so an earlier focus refresh
  // can NEVER race with or overwrite a newly started save or extra-dict install/uninstall!
  useEffect(() => {
    const onFocus = () => {
      if (
        switchingAccountRef.current ||
        saveTimerRef.current !== null ||
        inFlightPatchesRef.current.size > 0 ||
        Object.keys(pendingPatchRef.current).length > 0 ||
        Object.keys(failedPatchRef.current).length > 0
      ) {
        return;
      }
      const epoch = accountEpochRef.current;
      const sSeq = settingsSeqRef.current;
      const pSeq = prefsSeqRef.current;
      const task = saveChainRef.current.then(async () => {
        if (
          switchingAccountRef.current ||
          saveTimerRef.current !== null ||
          inFlightPatchesRef.current.size > 0 ||
          Object.keys(pendingPatchRef.current).length > 0 ||
          Object.keys(failedPatchRef.current).length > 0 ||
          epoch !== accountEpochRef.current ||
          sSeq !== settingsSeqRef.current ||
          pSeq !== prefsSeqRef.current
        ) {
          return;
        }
        try {
          const data = await api.getBootstrap();
          if (epoch === accountEpochRef.current && sSeq === settingsSeqRef.current && pSeq === prefsSeqRef.current) {
            bootstrapStaleRef.current = false;
            setBootstrapStale(false);
            setBootError(null);
            // BAR03-H: Keep lastCommittedSettingsRef & lastCommittedAuthRevRef synchronized on focus refresh!
            lastCommittedSettingsRef.current = data.settings;
            lastCommittedAuthRevRef.current = data.e2ee_auth_rev;
            settingsRef.current = data.settings;
            setBoot(data);
          }
        } catch (err) {
          if (epoch === accountEpochRef.current) {
            showToast(`刷新本地配置失败: ${err}`, true, 5000);
          }
        }
      });
      saveChainRef.current = task.catch(() => {});
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [showToast]);

  // BAR03-H + APP01-E: Single unified flush helper registering extracted pending edits in `inFlightPatchesRef`,
  // retrying `failedPatchRef` + `pendingToFlush` in order inside `saveChainRef`, re-overlaying uncommitted edits
  // on BOTH success and failure so UI never regresses behind failed patches, and returning real `reloadStatus`!
  const enqueueFlushUncommitted = useCallback(
    (
      epoch: number,
      opts?: {
        errorPrefix?: string;
        showErrorToast?: boolean;
        updateUi?: boolean;
        emitReloadToast?: boolean;
      }
    ): Promise<{ ok: boolean; reloadStatus: import("./types").ReloadStatus | null }> => {
      if (saveTimerRef.current !== null) {
        window.clearTimeout(saveTimerRef.current);
        saveTimerRef.current = null;
      }
      const pendingToFlush = pendingPatchRef.current;
      pendingPatchRef.current = {};
      const pendingAuthBump = pendingAuthBumpRef.current;
      pendingAuthBumpRef.current = false;
      const patchId = ++nextInFlightPatchIdRef.current;
      if (Object.keys(pendingToFlush).length > 0) {
        inFlightPatchesRef.current.set(patchId, pendingToFlush);
      }
      const resultBox: { ok: boolean; reloadStatus: import("./types").ReloadStatus | null } = {
        ok: true,
        reloadStatus: null,
      };
      const flushTask = saveChainRef.current.then(async () => {
        if (epoch !== accountEpochRef.current || bootstrapStaleRef.current) {
          inFlightPatchesRef.current.delete(patchId);
          // R2-37: Explicitly mark skipped flush as failed so dependent E2EE operations NEVER run on stale config!
          resultBox.ok = false;
          return;
        }
        const effectiveFlush: Record<string, unknown> = {};
        mergePlainPatch(effectiveFlush, failedPatchRef.current);
        mergePlainPatch(effectiveFlush, pendingToFlush);
        failedPatchRef.current = {};
        const mustBumpAuth = pendingAuthBump || failedAuthBumpRef.current;
        failedAuthBumpRef.current = false;
        if (Object.keys(effectiveFlush).length === 0 && !mustBumpAuth) {
          inFlightPatchesRef.current.delete(patchId);
          return;
        }
        try {
          if (mustBumpAuth) {
            await api.bumpE2eeAuthRev();
          }
          if (Object.keys(effectiveFlush).length === 0) {
            inFlightPatchesRef.current.delete(patchId);
            return;
          }
          finalizeOutgoingPatch(effectiveFlush);
          const flushed = await api.patchSettings(effectiveFlush);
          inFlightPatchesRef.current.delete(patchId);
          resultBox.reloadStatus = flushed.reload_status;
          if (epoch === accountEpochRef.current) {
            lastCommittedSettingsRef.current = flushed.data;
            if (typeof flushed.e2ee_auth_rev === "number") {
              lastCommittedAuthRevRef.current = flushed.e2ee_auth_rev;
            }
            setSyncSaveVersion((v) => v + 1);
            updateLastReloadFailed(flushed.reload_status === "failed");
            if (opts?.updateUi !== false) {
              const nextUi = overlayUncommittedEdits(flushed.data);
              settingsRef.current = nextUi;
              setBoot((prev) =>
                prev
                  ? { ...prev, settings: nextUi, server_running: serverRunningFromReload(flushed.reload_status) }
                  : prev
              );
            } else {
              setBoot((prev) =>
                prev ? { ...prev, server_running: serverRunningFromReload(flushed.reload_status) } : prev
              );
            }
            if (opts?.emitReloadToast !== false && flushed.reload_status === "failed") {
              reportSaveToast(null, flushed.reload_status);
            }
          }
        } catch (err) {
          inFlightPatchesRef.current.delete(patchId);
          const restored: Record<string, unknown> = {};
          mergePlainPatch(restored, effectiveFlush);
          mergePlainPatch(restored, failedPatchRef.current);
          failedPatchRef.current = restored;
          if (mustBumpAuth) {
            failedAuthBumpRef.current = true;
          }
          activeSaveErrorCountRef.current += 1;
          resultBox.ok = false;
          if (epoch === accountEpochRef.current) {
            if (lastCommittedSettingsRef.current) {
              const nextUi = overlayUncommittedEdits(lastCommittedSettingsRef.current);
              settingsRef.current = nextUi;
              setBoot((prev) => (prev ? { ...prev, settings: nextUi } : prev));
            }
            if (opts?.showErrorToast) {
              showToast(`${opts.errorPrefix ?? "保存待写入配置失败"}: ${err}`, true);
            }
          }
        }
      });
      saveChainRef.current = flushTask.catch(() => {});
      return flushTask.then(() => resultBox);
    },
    [reportSaveToast, showToast]
  );

  // APP01-A / APP01-C / APP01-D: Freeze NEW edits at entry only, drain ALL already-accepted operations
  // (including queued dict installs/removals/resets), retry & preserve any failed patch across retries,
  // and abort migration if ANY accepted save or operation remains unresolved!
  const handleMigrateLegacySession = async (merge: boolean) => {
    if (migratingLegacy || switchingAccountRef.current) return;
    setMigratingLegacy(true);
    switchingAccountRef.current = true;
    const drainEpoch = accountEpochRef.current;
    const errCountBeforeDrain = activeSaveErrorCountRef.current;

    ++settingsSeqRef.current;
    const flushPromise = enqueueFlushUncommitted(drainEpoch, {
      updateUi: true,
      emitReloadToast: false,
      showErrorToast: false,
    });

    try {
      await flushPromise;
      await saveChainRef.current.catch(() => {});
      if (Object.keys(failedPatchRef.current).length > 0) {
        showToast("迁移前保存待提交的配置或短语失败，已保留未保存修改并中止迁移；请修复后重试", true, 6500);
        return;
      }
      if (activeSaveErrorCountRef.current > errCountBeforeDrain || unresolvedOpErrorRef.current !== null) {
        const detail = unresolvedOpErrorRef.current ?? "有未完成的写入失败";
        showToast(`迁移前存在未解决的操作失败（${detail}），已中止迁移；请先重试该操作或点击顶部刷新确认`, true, 6500);
        return;
      }
      ++settingsSeqRef.current;
      ++prefsSeqRef.current;
      ++accountEpochRef.current;
      const outcome = await api.migrateLegacySession(merge);
      ++settingsSeqRef.current;
      ++prefsSeqRef.current;
      ++accountEpochRef.current;
      failedPatchRef.current = {};
      unresolvedOpErrorRef.current = null;
      setUnresolvedOpError(null);
      updateLastReloadFailed(Boolean(outcome.reload_warning));
      bootstrapStaleRef.current = false;
      setBootstrapStale(false);
      lastCommittedSettingsRef.current = outcome.bootstrap.settings;
      lastCommittedAuthRevRef.current = outcome.bootstrap.e2ee_auth_rev;
      settingsRef.current = outcome.bootstrap.settings;
      setBoot(outcome.bootstrap);
      if (outcome.reload_warning) {
        showToast(outcome.reload_warning, true, 6500);
      } else {
        showToast(
          merge
            ? "已将旧账号个人词库无损合并到本机，并解除旧会话绑定"
            : "已解除旧账号绑定并切回原本地词库（旧账号目录原样保留）"
        );
      }
    } catch (err) {
      showToast(`处理旧会话失败: ${err}`, true, 6000);
      try {
        const refreshed = await api.getBootstrap();
        ++settingsSeqRef.current;
        ++prefsSeqRef.current;
        ++accountEpochRef.current;
        bootstrapStaleRef.current = false;
        setBootstrapStale(false);
        lastCommittedSettingsRef.current = refreshed.settings;
        lastCommittedAuthRevRef.current = refreshed.e2ee_auth_rev;
        settingsRef.current = refreshed.settings;
        setBoot(refreshed);
      } catch {
        bootstrapStaleRef.current = true;
        setBootstrapStale(true);
      }
    } finally {
      switchingAccountRef.current = false;
      setMigratingLegacy(false);
    }
  };

  const commitPatch = useCallback(
    (
      patchObj: Record<string, unknown>,
      updater: (prev: XingYuSettings) => XingYuSettings,
      immediate = false,
      progressMsg?: { start: string; done: string },
      bumpAuthRev = false
    ) => {
      if (switchingAccountRef.current || bootstrapStaleRef.current) {
        if (bootstrapStaleRef.current) {
          showToast("账号切换后配置尚未刷新，已暂停保存以防串号，请点击顶部重试", true);
        }
        return;
      }
      const current = settingsRef.current;
      if (!current) return;
      const nextSnapshot = updater(current);
      settingsRef.current = nextSnapshot;
      setBoot((prev) => (prev ? { ...prev, settings: nextSnapshot } : prev));
      mergePlainPatch(pendingPatchRef.current, patchObj);
      if (bumpAuthRev) {
        pendingAuthBumpRef.current = true;
      }
      if (saveTimerRef.current) {
        window.clearTimeout(saveTimerRef.current);
        saveTimerRef.current = null;
      }
      ++settingsSeqRef.current;
      const epoch = accountEpochRef.current;
      const runSave = () => {
        // BAR03-A: Clear timer handle immediately when debounced save fires so future focus refreshes aren't blocked!
        saveTimerRef.current = null;
        const queuedPatch = pendingPatchRef.current;
        pendingPatchRef.current = {};
        const queuedAuthBump = pendingAuthBumpRef.current;
        pendingAuthBumpRef.current = false;
        if (Object.keys(queuedPatch).length === 0 && !queuedAuthBump) return;
        if (epoch !== accountEpochRef.current || bootstrapStaleRef.current) {
          return;
        }
        const patchId = ++nextInFlightPatchIdRef.current;
        if (Object.keys(queuedPatch).length > 0) {
          inFlightPatchesRef.current.set(patchId, queuedPatch);
        }
        if (progressMsg) {
          showToast(progressMsg.start, false, 20000);
        }
        saveChainRef.current = saveChainRef.current.then(async () => {
          // APP01-D + R7-04: Already-accepted saves run in strict FIFO order on saveChainRef;
          // auth version bump and settings persistence share the same chain so flushPendingForE2ee never races!
          if (epoch !== accountEpochRef.current || bootstrapStaleRef.current) {
            inFlightPatchesRef.current.delete(patchId);
            return;
          }
          const effectivePayload: Record<string, unknown> = {};
          mergePlainPatch(effectivePayload, failedPatchRef.current);
          mergePlainPatch(effectivePayload, queuedPatch);
          failedPatchRef.current = {};
          const mustBumpAuth = queuedAuthBump || failedAuthBumpRef.current;
          failedAuthBumpRef.current = false;
          try {
            if (mustBumpAuth) {
              await api.bumpE2eeAuthRev();
            }
            if (Object.keys(effectivePayload).length === 0) {
              inFlightPatchesRef.current.delete(patchId);
              return;
            }
            finalizeOutgoingPatch(effectivePayload);
            const res = await api.patchSettings(effectivePayload);
            inFlightPatchesRef.current.delete(patchId);
            if (epoch === accountEpochRef.current) {
              lastCommittedSettingsRef.current = res.data;
              if (typeof res.e2ee_auth_rev === "number") {
                lastCommittedAuthRevRef.current = res.e2ee_auth_rev;
              }
              setSyncSaveVersion((v) => v + 1);
              const nextUi = overlayUncommittedEdits(res.data);
              settingsRef.current = nextUi;
              setBoot((prev) =>
                prev
                  ? { ...prev, settings: nextUi, server_running: serverRunningFromReload(res.reload_status) }
                  : prev
              );
              reportSaveToast(progressMsg ? progressMsg.done : null, res.reload_status);
            }
          } catch (err) {
            inFlightPatchesRef.current.delete(patchId);
            // APP01-D + R7-04: Retain merged failed payload & failed auth-bump flag for next retry/barrier!
            const restored: Record<string, unknown> = {};
            mergePlainPatch(restored, effectivePayload);
            mergePlainPatch(restored, failedPatchRef.current);
            failedPatchRef.current = restored;
            if (mustBumpAuth) {
              failedAuthBumpRef.current = true;
            }
            activeSaveErrorCountRef.current += 1;
            if (epoch === accountEpochRef.current) {
              showToast(`保存设置失败: ${err}`, true);
            }
          }
        });
      };
      if (immediate) {
        runSave();
      } else {
        saveTimerRef.current = window.setTimeout(runSave, 180);
      }
    },
    [reportSaveToast, showToast]
  );

  const patchInput = (patch: Partial<InputSettings>) => {
    const needsRedeploy =
      "input_mode" in patch ||
      "shuangpin_scheme" in patch ||
      "super_jianpin" in patch ||
      "last_initial_enabled" in patch ||
      "xiaohe_aux_enabled" in patch;
    commitPatch(
      { input: patch },
      (s) => ({ ...s, input: { ...s.input, ...patch } }),
      true,
      needsRedeploy
        ? {
            start: "正在应用拼音方案…",
            done: "拼音方案已生效",
          }
        : undefined
    );
  };

  const patchFuzzy = (patch: Partial<FuzzyPinyinSettings>) =>
    commitPatch(
      { input: { fuzzy: patch } },
      (s) => ({ ...s, input: { ...s.input, fuzzy: { ...s.input.fuzzy, ...patch } } }),
      true,
      {
        start: "正在应用模糊音设置…",
        done: "模糊音设置已生效",
      }
    );

  const patchCompat = (patch: Partial<AppCompatSettings>) =>
    commitPatch({ app_compat: patch }, (s) => ({ ...s, app_compat: { ...s.app_compat, ...patch } }), true);

  const patchSync = (patch: Partial<import("./types").SyncSettings>) => {
    // R5-03 + R6-01 + R7-04 + R8-02: Synchronously register pending patch & auth-bump into the SAME saveChainRef
    // AND bind expected WebDAV origin/username whenever saving WebDAV credentials so another window's URL
    // change A->B can NEVER bind A's password onto B!
    const touchesAuth =
      "e2ee_mode" in patch ||
      "e2ee_passphrase" in patch ||
      "e2ee_folder_path" in patch ||
      "e2ee_webdav_url" in patch ||
      "e2ee_webdav_username" in patch ||
      "e2ee_webdav_password" in patch ||
      "e2ee_lan_peer_url" in patch ||
      "allow_lan_http" in patch ||
      "allow_webdav_lan_http" in patch ||
      "e2ee_sync_settings" in patch ||
      "e2ee_sync_prefs" in patch ||
      "e2ee_sync_userdb" in patch;
    const payload: Record<string, unknown> = { sync: patch };
    if (
      "e2ee_webdav_url" in patch ||
      "e2ee_webdav_username" in patch ||
      "e2ee_webdav_password" in patch
    ) {
      // R9-04 + R10-03 + R11-01: Capture the user's visible own-window WebDAV target/username intent at edit time
      // (including standalone URL changes so merging onto a failed password patch advances `expected_url` cleanly!).
      // Note: When changing ONLY URL (`!("e2ee_webdav_username" in patch || "e2ee_webdav_password" in patch)`),
      // only attach guard if this window already has uncommitted/failed/in-flight credential edits OR same-origin
      // credentials exist; otherwise `sets_url: true` + `sets_username: true` avoids blocking cross-origin URL switches!
      const curSync = settingsRef.current?.sync;
      payload.__webdav_cred_guard = {
        expected_url: ("e2ee_webdav_url" in patch ? patch.e2ee_webdav_url : curSync?.e2ee_webdav_url) ?? "",
        expected_username:
          ("e2ee_webdav_username" in patch ? patch.e2ee_webdav_username : curSync?.e2ee_webdav_username) ?? "",
        sets_url: "e2ee_webdav_url" in patch,
        sets_username: "e2ee_webdav_username" in patch,
      };
    }
    commitPatch(
      payload,
      (s) => ({ ...s, sync: { ...s.sync, ...patch } }),
      touchesAuth,
      undefined,
      touchesAuth
    );
  };

  // UI01 + R2-37 + R7-04 + R8-01: Wait until saveChainRef reaches quiescence AND confirm ZERO in-flight,
  // pending, or failed patches/auth-bumps remain before releasing E2EE sync / WebDAV / LAN actions!
  const flushPendingForE2ee = async (epoch: number): Promise<boolean> => {
    if (bootstrapStaleRef.current || epoch !== accountEpochRef.current) {
      return false;
    }
    const flushed = await enqueueFlushUncommitted(epoch, {
      updateUi: false,
      emitReloadToast: false,
      showErrorToast: true,
      errorPrefix: "保存同步配置失败",
    });
    for (let guard = 0; guard < 16; guard++) {
      const chainSnapshot = saveChainRef.current;
      await chainSnapshot.catch(() => {});
      if (
        saveChainRef.current === chainSnapshot &&
        inFlightPatchesRef.current.size === 0 &&
        Object.keys(pendingPatchRef.current).length === 0 &&
        !pendingAuthBumpRef.current
      ) {
        break;
      }
      if (Object.keys(pendingPatchRef.current).length > 0 || pendingAuthBumpRef.current) {
        const nextFlush = await enqueueFlushUncommitted(epoch, {
          updateUi: false,
          emitReloadToast: false,
          showErrorToast: true,
          errorPrefix: "保存同步配置失败",
        });
        if (!nextFlush.ok) return false;
      }
    }
    if (
      !flushed.ok ||
      bootstrapStaleRef.current ||
      epoch !== accountEpochRef.current ||
      failedAuthBumpRef.current ||
      pendingAuthBumpRef.current ||
      inFlightPatchesRef.current.size > 0 ||
      Object.keys(failedPatchRef.current).length > 0 ||
      Object.keys(pendingPatchRef.current).length > 0
    ) {
      return false;
    }
    return true;
  };

  // R9-03: Serialize cross-window mismatch bootstrap refresh strictly through `saveChainRef` and gate
  // by `settingsSeqRef` & `prefsSeqRef` so a late refresh NEVER overwrites newer committed saves!
  const scheduleMismatchBootstrapRefresh = (epoch: number) => {
    const sSeq = settingsSeqRef.current;
    const pSeq = prefsSeqRef.current;
    const task = saveChainRef.current.then(async () => {
      if (
        switchingAccountRef.current ||
        epoch !== accountEpochRef.current ||
        sSeq !== settingsSeqRef.current ||
        pSeq !== prefsSeqRef.current ||
        Object.keys(pendingPatchRef.current).length > 0 ||
        Object.keys(failedPatchRef.current).length > 0
      ) {
        return;
      }
      try {
        const fresh = await api.getBootstrap();
        if (
          epoch !== accountEpochRef.current ||
          sSeq !== settingsSeqRef.current ||
          pSeq !== prefsSeqRef.current
        ) {
          return;
        }
        lastCommittedSettingsRef.current = fresh.settings;
        lastCommittedAuthRevRef.current = fresh.e2ee_auth_rev;
        const nextUi = overlayUncommittedEdits(fresh.settings);
        settingsRef.current = nextUi;
        setBoot((prev) => (prev ? { ...prev, settings: nextUi, prefs: fresh.prefs } : prev));
      } catch {
        /* keep error toast visible */
      }
    });
    saveChainRef.current = task.catch(() => {});
  };

  const handleTestE2eeWebdav = async () => {
    const epoch = accountEpochRef.current;
    // R9-01: Capture user-confirmed UI target, credentials & consent BEFORE the first `await` so a queued
    // focus refresh that swaps A -> B while flushing can NEVER redirect this click to B!
    const clicked = settingsRef.current;
    if (!clicked) {
      throw new Error("当前配置未就绪，已取消检测");
    }
    const clickedUrl = (clicked.sync.e2ee_webdav_url ?? "").trim();
    const clickedUser = (clicked.sync.e2ee_webdav_username ?? "").trim();
    const clickedPass = clicked.sync.e2ee_webdav_password ?? "";
    const clickedAllowHttp = clicked.sync.allow_webdav_lan_http ?? false;
    if (!(await flushPendingForE2ee(epoch))) {
      throw new Error("保存 WebDAV 配置失败或账号已切换，已取消检测以防使用旧凭据");
    }
    const cur = lastCommittedSettingsRef.current ?? settingsRef.current;
    if (!cur) {
      throw new Error("当前配置未就绪，已取消检测");
    }
    if (
      (cur.sync.e2ee_webdav_url ?? "").trim() !== clickedUrl ||
      (cur.sync.e2ee_webdav_username ?? "").trim() !== clickedUser ||
      (cur.sync.e2ee_webdav_password ?? "") !== clickedPass ||
      (cur.sync.allow_webdav_lan_http ?? false) !== clickedAllowHttp
    ) {
      throw new Error("检测到点击后 WebDAV 配置已发生变更，已取消检测，请确认最新配置后重试");
    }
    try {
      return await api.testE2eeWebdav({
        url: clickedUrl,
        username: clickedUser,
        allow_webdav_lan_http: clickedAllowHttp,
        updated_at_ms: cur.updated_at_ms,
        auth_rev: lastCommittedAuthRevRef.current,
      });
    } catch (err) {
      if (epoch === accountEpochRef.current && String(err).includes("其他窗口")) {
        scheduleMismatchBootstrapRefresh(epoch);
      }
      throw err;
    }
  };

  const handleToggleLanE2eeRelay = async (currentlyRunning: boolean) => {
    if (currentlyRunning) {
      return api.stopLanE2eeRelay();
    }
    const epoch = accountEpochRef.current;
    if (!(await flushPendingForE2ee(epoch))) {
      throw new Error("保存局域网中继配置失败或账号已切换，已取消启动以防使用旧口令");
    }
    return api.startLanE2eeRelay();
  };

  const handleE2eeSyncNow = async (silent = false) => {
    const epoch = accountEpochRef.current;
    // R9-01: Capture user-confirmed UI mode, target, credentials, HTTP consent & scopes BEFORE the first `await`!
    const clicked = settingsRef.current;
    if (!clicked) return;
    const clickedMode = (clicked.sync.e2ee_mode ?? "off").trim().toLowerCase();
    const clickedTarget = (
      clickedMode === "folder"
        ? (clicked.sync.e2ee_folder_path ?? "")
        : clickedMode === "webdav"
          ? (clicked.sync.e2ee_webdav_url ?? "")
          : clickedMode === "lan"
            ? (clicked.sync.e2ee_lan_peer_url ?? "")
            : ""
    ).trim();
    const clickedAllowHttp =
      clickedMode === "webdav"
        ? (clicked.sync.allow_webdav_lan_http ?? false)
        : clickedMode === "lan"
          ? (clicked.sync.allow_lan_http ?? false)
          : false;
    const clickedUser = (clicked.sync.e2ee_webdav_username ?? "").trim();
    const clickedDavPass = clicked.sync.e2ee_webdav_password ?? "";
    const clickedPassphrase = clicked.sync.e2ee_passphrase ?? "";
    const clickedSyncSettings = clicked.sync.e2ee_sync_settings ?? true;
    const clickedSyncPrefs = clicked.sync.e2ee_sync_prefs ?? true;
    const clickedSyncUserdb = clicked.sync.e2ee_sync_userdb ?? true;

    if (!(await flushPendingForE2ee(epoch))) {
      if (!silent) {
        showToast("保存同步配置失败或账号已切换，已中止同步以防使用旧配置", true, 6000);
      }
      return;
    }
    // R8-03 + R9-01 + R9-02: Verify post-flush committed snapshot still matches the click-time UI snapshot
    // AND bind durable `auth_rev` so password-only cross-window rotations are rejected inside `settings.lock`!
    const cur = lastCommittedSettingsRef.current ?? settingsRef.current;
    if (!cur) return;
    const mode = (cur.sync.e2ee_mode ?? "off").trim().toLowerCase();
    const target = (
      mode === "folder"
        ? (cur.sync.e2ee_folder_path ?? "")
        : mode === "webdav"
          ? (cur.sync.e2ee_webdav_url ?? "")
          : mode === "lan"
            ? (cur.sync.e2ee_lan_peer_url ?? "")
            : ""
    ).trim();
    const allowHttp =
      mode === "webdav"
        ? (cur.sync.allow_webdav_lan_http ?? false)
        : mode === "lan"
          ? (cur.sync.allow_lan_http ?? false)
          : false;
    if (
      mode !== clickedMode ||
      target !== clickedTarget ||
      allowHttp !== clickedAllowHttp ||
      (cur.sync.e2ee_webdav_username ?? "").trim() !== clickedUser ||
      (cur.sync.e2ee_webdav_password ?? "") !== clickedDavPass ||
      (cur.sync.e2ee_passphrase ?? "") !== clickedPassphrase ||
      (cur.sync.e2ee_sync_settings ?? true) !== clickedSyncSettings ||
      (cur.sync.e2ee_sync_prefs ?? true) !== clickedSyncPrefs ||
      (cur.sync.e2ee_sync_userdb ?? true) !== clickedSyncUserdb
    ) {
      if (!silent) {
        showToast("检测到点击后同步目标、凭据或范围已变更，已取消本次同步，请确认页面后重试", true, 6000);
      }
      return;
    }
    // R5-09: Capture settings & prefs operation sequence numbers BEFORE sync so concurrent saves
    // completed while waiting for service reload are NEVER overwritten by an earlier sync response!
    const preSettingsSeq = settingsSeqRef.current;
    const prePrefsSeq = prefsSeqRef.current;
    try {
      const res = await api.e2eeSyncNow({
        mode,
        target,
        webdav_username: clickedUser,
        allow_http: allowHttp,
        sync_settings: clickedSyncSettings,
        sync_prefs: clickedSyncPrefs,
        sync_userdb: clickedSyncUserdb,
        updated_at_ms: cur.updated_at_ms,
        auth_rev: lastCommittedAuthRevRef.current,
      });
      const [rep, nextSettings, nextPrefs] = res.data;
      if (epoch === accountEpochRef.current) {
        const settingsMoved = settingsSeqRef.current !== preSettingsSeq;
        const prefsMoved = prefsSeqRef.current !== prePrefsSeq;
        // R6-10: Advance settings/prefs sequence numbers on sync commit so any in-flight focus refresh
        // that read pre-sync bootstrap is strictly discarded, AND serialize applying the result inside saveChainRef!
        ++settingsSeqRef.current;
        ++prefsSeqRef.current;
        const appliedSettingsSeq = settingsSeqRef.current;
        const appliedPrefsSeq = prefsSeqRef.current;
        const task = saveChainRef.current.then(async () => {
          if (epoch !== accountEpochRef.current) return;
          if (
            settingsMoved ||
            prefsMoved ||
            settingsSeqRef.current !== appliedSettingsSeq ||
            prefsSeqRef.current !== appliedPrefsSeq
          ) {
            try {
              const fresh = await api.getBootstrap();
              if (
                epoch !== accountEpochRef.current ||
                settingsSeqRef.current !== appliedSettingsSeq ||
                prefsSeqRef.current !== appliedPrefsSeq
              ) {
                return;
              }
              lastCommittedSettingsRef.current = fresh.settings;
              lastCommittedAuthRevRef.current = fresh.e2ee_auth_rev;
              const nextUi = overlayUncommittedEdits(fresh.settings);
              settingsRef.current = nextUi;
              setBoot((prev) =>
                prev
                  ? {
                      ...prev,
                      settings: nextUi,
                      prefs: fresh.prefs,
                      server_running: serverRunningFromReload(res.reload_status),
                    }
                  : prev
              );
            } catch {
              /* keep live UI state */
            }
          } else {
            // R3-28: Preserve any uncommitted/in-flight/failed UI edits made while E2EE sync was running!
            lastCommittedSettingsRef.current = nextSettings;
            if (typeof res.e2ee_auth_rev === "number") {
              lastCommittedAuthRevRef.current = res.e2ee_auth_rev;
            }
            const nextUi = overlayUncommittedEdits(nextSettings);
            settingsRef.current = nextUi;
            setBoot((prev) =>
              prev
                ? {
                    ...prev,
                    settings: nextUi,
                    prefs: nextPrefs,
                    server_running: serverRunningFromReload(res.reload_status),
                  }
                : prev
            );
          }
        });
        saveChainRef.current = task.catch(() => {});
        await task;
        if (!silent && epoch === accountEpochRef.current) {
          reportSaveToast(rep.message, res.reload_status);
        }
      }
    } catch (err) {
      if (!silent) {
        showToast(`E2EE 同步失败: ${err}`, true, 6000);
      }
      // R8-03 + R9-03: Serialize cross-window mismatch refresh through `saveChainRef` gated by seq!
      if (epoch === accountEpochRef.current && String(err).includes("其他窗口")) {
        scheduleMismatchBootstrapRefresh(epoch);
      }
    }
  };

  const patchAppearance = (patch: Partial<AppearanceSettings>) =>
    commitPatch({ appearance: patch }, (s) => ({ ...s, appearance: { ...s.appearance, ...patch } }));

  const patchFloatingBar = (patch: Partial<FloatingBarSettings>) =>
    commitPatch(
      { appearance: { floating_bar: patch } },
      (s) => ({
        ...s,
        appearance: {
          ...s.appearance,
          floating_bar: { ...s.appearance.floating_bar, ...patch },
        },
      }),
      true
    );

  const patchHotkeys = (patch: Partial<HotkeySettings>) =>
    commitPatch({ hotkeys: patch }, (s) => ({ ...s, hotkeys: { ...s.hotkeys, ...patch } }));

  const patchDict = (patch: Partial<DictSettings>) => {
    // R3-16 + R4-22: Capture the REAL pre-edit optimistic snapshot (not stale committed ref!) so rapid
    // Add-then-Delete before the first IPC returns sends `[P]` as delete baseline instead of `[]`!
    const wirePatch: Record<string, unknown> = { dict: patch };
    if ("custom_phrases" in patch) {
      wirePatch.__custom_phrases_baseline =
        settingsRef.current?.dict.custom_phrases ??
        lastCommittedSettingsRef.current?.dict.custom_phrases ??
        [];
    }
    commitPatch(wirePatch, (s) => ({ ...s, dict: { ...s.dict, ...patch } }), true);
  };

  const patchAdvanced = (patch: Partial<AdvancedSettings>) => {
    commitPatch({ advanced: patch }, (s) => ({ ...s, advanced: { ...s.advanced, ...patch } }), true);
    // WIN05: Turning off automatic app updates immediately cancels any pending auto-download countdown
    // and suppresses an unstarted auto-opened update prompt modal.
    if (patch.auto_update_app === false) {
      setUpdateAutoCountdown(null);
      if (updateModalOpenRef.current && !installingUpdateRef.current) {
        setUpdateModalOpen(false);
      }
    }
    if (
      "auto_update_app" in patch ||
      "app_update_interval_hours" in patch ||
      "auto_update_dicts" in patch ||
      "auto_update_models" in patch
    ) {
      setAutoUpdateStatus((prev) =>
        prev
          ? {
              ...prev,
              auto_update_app: patch.auto_update_app ?? prev.auto_update_app,
              app_update_interval_hours:
                patch.app_update_interval_hours ?? prev.app_update_interval_hours,
              auto_update_dicts: patch.auto_update_dicts ?? prev.auto_update_dicts,
              auto_update_models: patch.auto_update_models ?? prev.auto_update_models,
            }
          : prev
      );
    }
  };

  const patchAi = (patch: Partial<AiSettings>) => {
    // AI07: Block custom AI gateway edits while a one-click local AI deploy/stop/delete/uninstall is active,
    // and atomically bind `endpoint_url` + `api_token` by origin so a cross-origin URL change NEVER keeps
    // a stale `xy_local_*` or foreign Bearer token!
    if (localAiOpBusyRef.current) {
      showToast("本机 AI 部署或停服操作正在进行中，请等待完成后再修改网关配置", true);
      return;
    }
    const curAi = settingsRef.current?.ai;
    const effectivePatch: Partial<AiSettings> = { ...patch };
    if (
      "endpoint_url" in effectivePatch &&
      !("api_token" in effectivePatch) &&
      curAi &&
      extractUrlOriginKey(effectivePatch.endpoint_url ?? "") !==
        extractUrlOriginKey(curAi.endpoint_url ?? "")
    ) {
      effectivePatch.api_token = "";
    }
    const payload: Record<string, unknown> = { ai: effectivePatch };
    if ("endpoint_url" in effectivePatch || "api_token" in effectivePatch) {
      payload.__ai_cred_guard = {
        expected_url:
          ("endpoint_url" in effectivePatch ? effectivePatch.endpoint_url : curAi?.endpoint_url) ?? "",
        sets_url: "endpoint_url" in effectivePatch,
      };
    }
    const touchesEndpointOrToken = "endpoint_url" in effectivePatch || "api_token" in effectivePatch;
    commitPatch(
      payload,
      (s) => ({ ...s, ai: { ...s.ai, ...effectivePatch } }),
      touchesEndpointOrToken
    );
  };

  const patchVoice = (patch: Partial<VoiceSettings>) => {
    const curVoice = settingsRef.current?.voice;
    const effectivePatch: Partial<VoiceSettings> = { ...patch };
    // A14: Clear stale custom ASR Bearer token on origin change & attach __voice_cred_guard
    if (
      "custom_api_url" in effectivePatch &&
      !("custom_api_token" in effectivePatch) &&
      curVoice &&
      extractUrlOriginKey(effectivePatch.custom_api_url ?? "") !==
        extractUrlOriginKey(curVoice.custom_api_url ?? "")
    ) {
      effectivePatch.custom_api_token = "";
    }
    const payload: Record<string, unknown> = { voice: effectivePatch };
    if ("custom_api_url" in effectivePatch || "custom_api_token" in effectivePatch) {
      payload.__voice_cred_guard = {
        expected_url:
          ("custom_api_url" in effectivePatch
            ? effectivePatch.custom_api_url
            : curVoice?.custom_api_url) ?? "",
        sets_url: "custom_api_url" in effectivePatch,
      };
    }
    const immediate =
      "custom_api_url" in effectivePatch ||
      "custom_api_token" in effectivePatch ||
      "lan_relay_token" in effectivePatch ||
      "lan_relay_enabled" in effectivePatch ||
      "ai_model_id" in effectivePatch ||
      "gpu_mode" in effectivePatch ||
      "base_enabled" in effectivePatch ||
      "ai_mixed_enabled" in effectivePatch;
    commitPatch(
      payload,
      (s) => ({ ...s, voice: { ...(s.voice ?? ({} as VoiceSettings)), ...effectivePatch } }),
      immediate
    );
  };

  // AI07: Apply settings returned by local AI lifecycle actions strictly inside `saveChainRef`,
  // gated by `accountEpochRef` and `settingsSeqRef` (identical serialization to E2EE sync)!
  const applyLocalAiCommittedSettings = async (
    epoch: number,
    preSettingsSeq: number,
    nextSettings: XingYuSettings,
    reloadStatus: import("./types").ReloadStatus
  ) => {
    if (epoch !== accountEpochRef.current) return;
    const settingsMoved = settingsSeqRef.current !== preSettingsSeq;
    ++settingsSeqRef.current;
    const appliedSeq = settingsSeqRef.current;
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current) return;
      if (settingsMoved || settingsSeqRef.current !== appliedSeq) {
        try {
          const fresh = await api.getBootstrap();
          if (epoch !== accountEpochRef.current || settingsSeqRef.current !== appliedSeq) return;
          lastCommittedSettingsRef.current = fresh.settings;
          lastCommittedAuthRevRef.current = fresh.e2ee_auth_rev;
          const nextUi = overlayUncommittedEdits(fresh.settings);
          settingsRef.current = nextUi;
          setBoot((prev) =>
            prev
              ? { ...prev, settings: nextUi, server_running: serverRunningFromReload(reloadStatus) }
              : prev
          );
        } catch {
          /* keep live UI state */
        }
      } else {
        lastCommittedSettingsRef.current = nextSettings;
        const nextUi = overlayUncommittedEdits(nextSettings);
        settingsRef.current = nextUi;
        setBoot((prev) =>
          prev
            ? { ...prev, settings: nextUi, server_running: serverRunningFromReload(reloadStatus) }
            : prev
        );
      }
      updateLastReloadFailed(reloadStatus === "failed");
    });
    saveChainRef.current = task.catch(() => {});
    await task;
  };

  // AI07: Flush all pending AI edits and verify committed `(endpoint_url, api_token)` match the user's
  // click-time intent BEFORE transmitting any Bearer token in a health check!
  const handleTestAiHealth = async (
    clickedEndpoint: string,
    clickedToken: string
  ): Promise<import("./types").AiHealthReport> => {
    const epoch = accountEpochRef.current;
    if (switchingAccountRef.current || bootstrapStaleRef.current) {
      return {
        reachable: false,
        latency_ms: 0,
        detail: "账号切换后配置尚未刷新，已中止测速",
      };
    }
    if (!(await flushPendingForE2ee(epoch))) {
      return {
        reachable: false,
        latency_ms: 0,
        detail: "保存 AI 配置失败或检测到来源冲突，已中止测速以防错误发送令牌",
      };
    }
    const committed = lastCommittedSettingsRef.current?.ai;
    if (
      !committed ||
      committed.endpoint_url !== clickedEndpoint ||
      committed.api_token !== clickedToken
    ) {
      return {
        reachable: false,
        latency_ms: 0,
        detail: "检测到点击后 AI 网关地址或令牌已变更，已中止测速，请确认页面后重试",
      };
    }
    return api.testAiHealth(committed.endpoint_url, committed.api_token);
  };

  const handleLocalAiDeploy = async (
    modelId: string,
    mirrorMode: "auto" | "hf",
    gpuMode: "auto" | "cpu"
  ) => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) {
      throw new Error("账号切换后配置尚未刷新，请先点击顶部重试加载最新配置");
    }
    const epoch = accountEpochRef.current;
    // AI07: Drain ALL pending / in-flight / failed patches BEFORE launching deploy so a queued
    // remote `endpoint_url` patch can NEVER flush after deploy and merge onto the new `xy_local_*` token!
    if (!(await flushPendingForE2ee(epoch))) {
      throw new Error("部署前保存待提交配置失败或账号已切换，已中止部署以防配置错乱");
    }
    const preSettingsSeq = settingsSeqRef.current;
    localAiOpBusyRef.current = true;
    try {
      const res = await api.localAiDeploy(modelId, mirrorMode, gpuMode);
      await applyLocalAiCommittedSettings(epoch, preSettingsSeq, res.settings, res.reload_status);
      return res;
    } catch (err) {
      // Refresh settings if deploy stopped a prior managed server before failing (AI02)
      if (epoch === accountEpochRef.current) {
        scheduleMismatchBootstrapRefresh(epoch);
      }
      throw err;
    } finally {
      localAiOpBusyRef.current = false;
    }
  };

  const handleLocalAiStop = async () => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) {
      throw new Error("账号切换后配置尚未刷新，请先点击顶部重试");
    }
    const epoch = accountEpochRef.current;
    if (!(await flushPendingForE2ee(epoch))) {
      throw new Error("停服前保存待提交配置失败或账号已切换，已中止操作");
    }
    const preSettingsSeq = settingsSeqRef.current;
    localAiOpBusyRef.current = true;
    try {
      const res = await api.localAiStop();
      await applyLocalAiCommittedSettings(epoch, preSettingsSeq, res.settings, res.reload_status);
      return res;
    } finally {
      localAiOpBusyRef.current = false;
    }
  };

  const handleLocalAiDeleteModel = async (modelId: string) => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) {
      throw new Error("账号切换后配置尚未刷新，请先点击顶部重试");
    }
    const epoch = accountEpochRef.current;
    if (!(await flushPendingForE2ee(epoch))) {
      throw new Error("删除前保存待提交配置失败或账号已切换，已中止操作");
    }
    const preSettingsSeq = settingsSeqRef.current;
    localAiOpBusyRef.current = true;
    try {
      const res = await api.localAiDeleteModel(modelId);
      await applyLocalAiCommittedSettings(epoch, preSettingsSeq, res.settings, res.reload_status);
      return res;
    } finally {
      localAiOpBusyRef.current = false;
    }
  };

  const handleLocalAiUninstallRuntime = async () => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) {
      throw new Error("账号切换后配置尚未刷新，请先点击顶部重试");
    }
    const epoch = accountEpochRef.current;
    if (!(await flushPendingForE2ee(epoch))) {
      throw new Error("卸载前保存待提交配置失败或账号已切换，已中止操作");
    }
    const preSettingsSeq = settingsSeqRef.current;
    localAiOpBusyRef.current = true;
    try {
      const res = await api.localAiUninstallRuntime();
      await applyLocalAiCommittedSettings(epoch, preSettingsSeq, res.settings, res.reload_status);
      return res;
    } finally {
      localAiOpBusyRef.current = false;
    }
  };

  // BAR03-D / BAR03-H / APP01-D: Flush any accepted pending+failed patches (tracked in inFlightPatchesRef!)
  // BEFORE resetting defaults; freeze only at entry so accepted resets still drain cleanly before migration!
  const handleResetDefaults = async () => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) {
      showToast("账号切换后配置尚未刷新，请先点击重试加载最新配置", true);
      return;
    }
    const epoch = accountEpochRef.current;
    const errCountBeforeReset = activeSaveErrorCountRef.current;
    void enqueueFlushUncommitted(epoch, {
      errorPrefix: "重置前保存待写入配置失败",
      showErrorToast: true,
      updateUi: true,
      emitReloadToast: false,
    });
    ++settingsSeqRef.current;
    const task = saveChainRef.current.then(async () => {
      // APP01-D: Entry-only freeze — an already-accepted reset runs to completion even if migration started!
      if (epoch !== accountEpochRef.current || bootstrapStaleRef.current) {
        return;
      }
      if (Object.keys(failedPatchRef.current).length > 0 || activeSaveErrorCountRef.current > errCountBeforeReset) {
        const msg = "重置前个人数据保存未成功，已中止恢复默认以防数据丢失";
        unresolvedOpErrorRef.current = msg;
        setUnresolvedOpError(msg);
        showToast(msg, true, 6000);
        return;
      }
      try {
        const res = await api.resetDefaultSettings();
        if (epoch !== accountEpochRef.current) return;
        lastCommittedSettingsRef.current = res.data;
        if (typeof res.e2ee_auth_rev === "number") {
          lastCommittedAuthRevRef.current = res.e2ee_auth_rev;
        }
        // BAR03-H: Overlay ALL post-reset uncommitted edits (queued in-flight + debounced pending + failed)
        // on top of the freshly reset settings so neither queued edits nor reset defaults are ever lost!
        const nextUi = overlayUncommittedEdits(res.data);
        settingsRef.current = nextUi;
        setBoot((prev) =>
          prev
            ? { ...prev, settings: nextUi, server_running: serverRunningFromReload(res.reload_status) }
            : prev
        );
        reportSaveToast("已恢复默认设置（个人短语、扩展词库与 AI 地址已保留）", res.reload_status);
      } catch (err) {
        activeSaveErrorCountRef.current += 1;
        const msg = `恢复默认设置失败: ${err}`;
        unresolvedOpErrorRef.current = msg;
        setUnresolvedOpError(msg);
        if (epoch === accountEpochRef.current) {
          showToast(msg, true);
        }
      }
    });
    saveChainRef.current = task.catch(() => {});
    await task;
  };

  const handleLaunchDemo = async () => {
    try {
      const msg = await api.launchDirect2dDemo();
      showToast(msg);
      // BAR01 + APP01-E: Pure MsgType::Ping updates ONLY server liveness (never clearing lastReloadFailed without a real reload!)
      window.setTimeout(() => {
        api
          .pingImeServer()
          .then((ok) => {
            setBoot((prev) => (prev ? { ...prev, server_running: ok } : prev));
          })
          .catch(() => {});
      }, 600);
    } catch (err) {
      showToast(String(err), true);
    }
  };

  const handleHotReload = async () => {
    try {
      const ok = await api.notifyImeReload();
      if (ok) {
        updateLastReloadFailed(false);
        setBoot((prev) => (prev ? { ...prev, server_running: true } : prev));
      } else {
        const alive = await api.pingImeServer().catch(() => false);
        updateLastReloadFailed(alive);
        setBoot((prev) => (prev ? { ...prev, server_running: alive } : prev));
      }
      showToast(
        ok ? "已刷新悬浮候选窗外观" : "未能刷新外观（输入法服务当前未运行）",
        !ok
      );
    } catch (err) {
      showToast(String(err), true);
    }
  };

  const handleInstallExtraDict = async (id: string, name: string, approxSize: string) => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) {
      showToast("账号切换后配置尚未刷新，请先点击重试加载最新配置", true);
      return null;
    }
    const epoch = accountEpochRef.current;
    // BAR03-H: ALWAYS retry/flush BOTH failedPatchRef and pendingPatchRef BEFORE installing a dict;
    // if an earlier failed patch still fails to save, abort so stale failed dict settings NEVER later overwrite B!
    void enqueueFlushUncommitted(epoch, {
      errorPrefix: "安装词库前保存待提交配置失败",
      showErrorToast: true,
      updateUi: true,
      emitReloadToast: true,
    });
    // BAR03-G: Increment settingsSeqRef at start so any earlier focus refresh cannot overwrite the new dict list!
    ++settingsSeqRef.current;
    let resultList: import("./types").ExtraDictStatus[] | null = null;
    const task = saveChainRef.current.then(async () => {
      // APP01-D: Entry-only freeze — already-accepted dict installs complete during migration drain!
      if (epoch !== accountEpochRef.current || bootstrapStaleRef.current) {
        return;
      }
      if (Object.keys(failedPatchRef.current).length > 0) {
        const msg = `安装「${name}」已中止：存在未保存成功的本地配置，请先修复或重试后再操作`;
        unresolvedOpErrorRef.current = msg;
        setUnresolvedOpError(msg);
        showToast(msg, true, 6000);
        return;
      }
      showToast(`正在下载并安装「${name}」(${approxSize})…`);
      try {
        const res = await api.installExtraDict(id);
        const [list, saved] = res.data;
        if (epoch !== accountEpochRef.current) return;
        lastCommittedSettingsRef.current = saved;
        const nextUi = overlayUncommittedEdits(saved);
        settingsRef.current = nextUi;
        if (Object.keys(failedPatchRef.current).length === 0) {
          unresolvedOpErrorRef.current = null;
          setUnresolvedOpError(null);
        }
        setBoot((prev) =>
          prev ? { ...prev, settings: nextUi, server_running: serverRunningFromReload(res.reload_status) } : prev
        );
        resultList = list;
        reportSaveToast(`已安装并启用「${name}」`, res.reload_status);
      } catch (err) {
        activeSaveErrorCountRef.current += 1;
        const msg = `安装「${name}」失败: ${err}`;
        unresolvedOpErrorRef.current = msg;
        setUnresolvedOpError(msg);
        if (epoch === accountEpochRef.current) {
          if (lastCommittedSettingsRef.current) {
            const nextUi = overlayUncommittedEdits(lastCommittedSettingsRef.current);
            settingsRef.current = nextUi;
            setBoot((prev) => (prev ? { ...prev, settings: nextUi } : prev));
          }
          showToast(msg, true);
        }
      }
    });
    saveChainRef.current = task.catch(() => {});
    await task;
    return resultList;
  };

  const handleImportCustomDict = async () => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) {
      showToast("账号切换后配置尚未刷新，请先点击重试加载最新配置", true);
      return null;
    }
    const epoch = accountEpochRef.current;
    void enqueueFlushUncommitted(epoch, {
      errorPrefix: "导入自定义词库前保存待提交配置失败",
      showErrorToast: true,
      updateUi: true,
      emitReloadToast: true,
    });
    ++settingsSeqRef.current;
    let resultList: import("./types").ExtraDictStatus[] | null = null;
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || bootstrapStaleRef.current) {
        return;
      }
      if (Object.keys(failedPatchRef.current).length > 0) {
        const msg = "导入自定义词库已中止：存在未保存成功的本地配置，请先修复或重试后再操作";
        unresolvedOpErrorRef.current = msg;
        setUnresolvedOpError(msg);
        showToast(msg, true, 6000);
        return;
      }
      try {
        const res = await api.pickAndImportCustomDict();
        if (!res) return;
        const [imported, list, saved] = res.data;
        if (epoch !== accountEpochRef.current) return;
        lastCommittedSettingsRef.current = saved;
        const nextUi = overlayUncommittedEdits(saved);
        settingsRef.current = nextUi;
        if (Object.keys(failedPatchRef.current).length === 0) {
          unresolvedOpErrorRef.current = null;
          setUnresolvedOpError(null);
        }
        setBoot((prev) =>
          prev
            ? {
                ...prev,
                settings: nextUi,
                server_running: serverRunningFromReload(res.reload_status),
              }
            : prev
        );
        resultList = list;
        reportSaveToast(
          `已导入并启用「${imported.name}」（${imported.entry_count.toLocaleString()} 词）`,
          res.reload_status
        );
      } catch (err) {
        activeSaveErrorCountRef.current += 1;
        const msg = `导入自定义词库失败: ${err}`;
        unresolvedOpErrorRef.current = msg;
        setUnresolvedOpError(msg);
        if (epoch === accountEpochRef.current) {
          if (lastCommittedSettingsRef.current) {
            const nextUi = overlayUncommittedEdits(lastCommittedSettingsRef.current);
            settingsRef.current = nextUi;
            setBoot((prev) => (prev ? { ...prev, settings: nextUi } : prev));
          }
          showToast(msg, true);
        }
      }
    });
    saveChainRef.current = task.catch(() => {});
    await task;
    return resultList;
  };

  const handleRemoveExtraDict = async (id: string, name: string) => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) {
      showToast("账号切换后配置尚未刷新，请先点击重试加载最新配置", true);
      return null;
    }
    const epoch = accountEpochRef.current;
    // BAR03-H: ALWAYS retry/flush BOTH failedPatchRef and pendingPatchRef BEFORE removing a dict;
    // abort if failedPatchRef still cannot be persisted!
    void enqueueFlushUncommitted(epoch, {
      errorPrefix: "卸载词库前保存待提交配置失败",
      showErrorToast: true,
      updateUi: true,
      emitReloadToast: true,
    });
    // BAR03-G: Increment settingsSeqRef at start so any earlier focus refresh cannot restore the removed dict!
    ++settingsSeqRef.current;
    let resultList: import("./types").ExtraDictStatus[] | null = null;
    const task = saveChainRef.current.then(async () => {
      // APP01-D: Entry-only freeze — already-accepted dict removals complete during migration drain!
      if (epoch !== accountEpochRef.current || bootstrapStaleRef.current) {
        return;
      }
      if (Object.keys(failedPatchRef.current).length > 0) {
        const msg = `卸载「${name}」已中止：存在未保存成功的本地配置，请先修复或重试后再操作`;
        unresolvedOpErrorRef.current = msg;
        setUnresolvedOpError(msg);
        showToast(msg, true, 6000);
        return;
      }
      try {
        const res = await api.removeExtraDict(id);
        const [list, saved] = res.data;
        if (epoch !== accountEpochRef.current) return;
        lastCommittedSettingsRef.current = saved;
        const nextUi = overlayUncommittedEdits(saved);
        settingsRef.current = nextUi;
        if (Object.keys(failedPatchRef.current).length === 0) {
          unresolvedOpErrorRef.current = null;
          setUnresolvedOpError(null);
        }
        setBoot((prev) =>
          prev ? { ...prev, settings: nextUi, server_running: serverRunningFromReload(res.reload_status) } : prev
        );
        resultList = list;
        reportSaveToast(`已卸载「${name}」`, res.reload_status);
      } catch (err) {
        activeSaveErrorCountRef.current += 1;
        const msg = `卸载「${name}」失败: ${err}`;
        unresolvedOpErrorRef.current = msg;
        setUnresolvedOpError(msg);
        if (epoch === accountEpochRef.current) {
          if (lastCommittedSettingsRef.current) {
            const nextUi = overlayUncommittedEdits(lastCommittedSettingsRef.current);
            settingsRef.current = nextUi;
            setBoot((prev) => (prev ? { ...prev, settings: nextUi } : prev));
          }
          showToast(msg, true);
        }
      }
    });
    saveChainRef.current = task.catch(() => {});
    await task;
    return resultList;
  };

  const handlePinWord = async (schemaId: string, code: string, word: string) => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) return;
    const epoch = accountEpochRef.current;
    ++prefsSeqRef.current;
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || bootstrapStaleRef.current) return;
      try {
        const res = await api.pinWord(schemaId, code, word);
        if (epoch !== accountEpochRef.current) return;
        setBoot((prev) =>
          prev ? { ...prev, prefs: res.data, server_running: serverRunningFromReload(res.reload_status) } : prev
        );
        reportSaveToast(`已将「${word}」固定到 ${code} 首位`, res.reload_status);
      } catch (err) {
        activeSaveErrorCountRef.current += 1;
        const msg = `置顶「${word}」失败: ${err}`;
        unresolvedOpErrorRef.current = msg;
        setUnresolvedOpError(msg);
        if (epoch === accountEpochRef.current) showToast(msg, true);
      }
    });
    saveChainRef.current = task.catch(() => {});
    await task;
  };

  const handleDeleteWord = async (schemaId: string, code: string, word: string) => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) return;
    const epoch = accountEpochRef.current;
    ++prefsSeqRef.current;
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || bootstrapStaleRef.current) return;
      try {
        const res = await api.deleteWord(schemaId, code, word);
        if (epoch !== accountEpochRef.current) return;
        setBoot((prev) =>
          prev ? { ...prev, prefs: res.data, server_running: serverRunningFromReload(res.reload_status) } : prev
        );
        reportSaveToast(`已隐藏「${word}」（${code}）`, res.reload_status);
      } catch (err) {
        activeSaveErrorCountRef.current += 1;
        const msg = `隐藏「${word}」失败: ${err}`;
        unresolvedOpErrorRef.current = msg;
        setUnresolvedOpError(msg);
        if (epoch === accountEpochRef.current) showToast(msg, true);
      }
    });
    saveChainRef.current = task.catch(() => {});
    await task;
  };

  const handleClearPref = async (schemaId: string, code: string, word: string) => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) return;
    const epoch = accountEpochRef.current;
    ++prefsSeqRef.current;
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || bootstrapStaleRef.current) return;
      try {
        const res = await api.clearPref(schemaId, code, word);
        if (epoch !== accountEpochRef.current) return;
        setBoot((prev) =>
          prev ? { ...prev, prefs: res.data, server_running: serverRunningFromReload(res.reload_status) } : prev
        );
        reportSaveToast(`已还原「${word}」的默认排序`, res.reload_status);
      } catch (err) {
        activeSaveErrorCountRef.current += 1;
        const msg = `还原「${word}」失败: ${err}`;
        unresolvedOpErrorRef.current = msg;
        setUnresolvedOpError(msg);
        if (epoch === accountEpochRef.current) showToast(msg, true);
      }
    });
    saveChainRef.current = task.catch(() => {});
    await task;
  };

  const handleExportBackup = async () => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) return;
    const epoch = accountEpochRef.current;
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || bootstrapStaleRef.current) return;
      try {
        const savedPath = await api.exportPersonalBackupFile();
        if (epoch !== accountEpochRef.current) return;
        if (savedPath) {
          showToast(`已导出个人数据备份至 ${savedPath}（可直接导入 Mac / Android / iOS）`);
        }
      } catch (err) {
        if (epoch === accountEpochRef.current) showToast(`导出个人备份失败: ${err}`, true);
      }
    });
    saveChainRef.current = task.catch(() => {});
    await task;
  };

  const handleImportBackup = async (replaceSettings: boolean) => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) return;
    const epoch = accountEpochRef.current;
    ++settingsSeqRef.current;
    ++prefsSeqRef.current;
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || bootstrapStaleRef.current) return;
      try {
        const res = await api.importPersonalBackupFile(replaceSettings);
        if (!res) return;
        const [rep, nextSettings, nextPrefs] = res.data;
        if (epoch !== accountEpochRef.current) return;
        // R10-02: Synchronize ALL 3 refs (`lastCommittedSettingsRef`, `lastCommittedAuthRevRef`, `settingsRef`)
        // AND re-overlay any uncommitted edits so subsequent WebDAV/E2EE actions bind the freshly imported state!
        lastCommittedSettingsRef.current = nextSettings;
        if (typeof res.e2ee_auth_rev === "number") {
          lastCommittedAuthRevRef.current = res.e2ee_auth_rev;
        }
        const nextUi = overlayUncommittedEdits(nextSettings);
        settingsRef.current = nextUi;
        setBoot((prev) =>
          prev
            ? {
                ...prev,
                settings: nextUi,
                prefs: nextPrefs,
                server_running: serverRunningFromReload(res.reload_status),
              }
            : prev
        );
        const missingNote =
          rep.missing_extra_dicts.length > 0
            ? `（另有 ${rep.missing_extra_dicts.length} 套专业词库需在下方点击下载）`
            : "";
        showToast(
          `已导入个人备份：合并 ${rep.prefs_applied} 条偏好、${rep.freq_entries} 条词频、${rep.phrases_total} 条短语${missingNote}`
        );
      } catch (err) {
        if (epoch === accountEpochRef.current) showToast(`导入个人备份失败: ${err}`, true);
      }
    });
    saveChainRef.current = task.catch(() => {});
    await task;
  };

  const handleImportLegacy = async () => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) return;
    const epoch = accountEpochRef.current;
    ++prefsSeqRef.current;
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || bootstrapStaleRef.current) return;
      try {
        const res = await api.importLegacyRimePrefs();
        const [count, prefs] = res.data;
        if (epoch !== accountEpochRef.current) return;
        setBoot((prev) =>
          prev ? { ...prev, prefs, server_running: serverRunningFromReload(res.reload_status) } : prev
        );
        reportSaveToast(
          count > 0
            ? `已成功导入 ${count} 条外部置顶/删词记忆`
            : "未检测到新增可导入的外部记忆记录",
          res.reload_status
        );
      } catch (err) {
        activeSaveErrorCountRef.current += 1;
        const msg = `导入外部记忆失败: ${err}`;
        unresolvedOpErrorRef.current = msg;
        setUnresolvedOpError(msg);
        if (epoch === accountEpochRef.current) showToast(msg, true);
      }
    });
    saveChainRef.current = task.catch(() => {});
    await task;
  };

  // PRIV01-A + APP01-D + APP01-E: Drain saveChainRef and retry any pending/failed patch (registered in inFlightPatchesRef!)
  // BEFORE reloading bootstrap; preserve real reload_status === "failed" warning instead of overwriting with success toast!
  const refreshBootstrap = async () => {
    const run = accountOpChainRef.current.then(async () => {
      const myEpoch = accountEpochRef.current;
      switchingAccountRef.current = true;
      await enqueueFlushUncommitted(myEpoch, {
        updateUi: true,
        emitReloadToast: true,
        showErrorToast: false,
      });

      try {
        await saveChainRef.current.catch(() => {});
        if (Object.keys(failedPatchRef.current).length > 0) {
          showToast("仍有未保存的本地修改写入失败，已保留您的修改；请修复后重试，暂不丢弃覆盖", true, 6500);
          return;
        }
        const fresh = await api.getBootstrap();
        if (myEpoch !== accountEpochRef.current) return;
        ++settingsSeqRef.current;
        ++prefsSeqRef.current;
        unresolvedOpErrorRef.current = null;
        setUnresolvedOpError(null);
        lastCommittedSettingsRef.current = fresh.settings;
        lastCommittedAuthRevRef.current = fresh.e2ee_auth_rev;
        settingsRef.current = fresh.settings;
        setBoot(fresh);
        bootstrapStaleRef.current = false;
        setBootstrapStale(false);
        if (lastReloadFailedRef.current) {
          reportSaveToast(null, "failed");
        } else {
          showToast("已重新加载最新本地配置");
        }
      } catch (err) {
        if (myEpoch === accountEpochRef.current) {
          showToast(`重新加载本地配置失败: ${err}`, true);
        }
      } finally {
        if (myEpoch === accountEpochRef.current) {
          switchingAccountRef.current = bootstrapStaleRef.current;
        }
      }
    });
    accountOpChainRef.current = run.catch(() => {});
    await run;
  };

  const refreshAutoUpdateStatus = useCallback(async (): Promise<AutoUpdateStatusView | null> => {
    try {
      const st = await api.getAutoUpdateStatus();
      setAutoUpdateStatus(st);
      return st;
    } catch {
      // Non-Tauri browser preview or unavailable backend: ignore
      return null;
    }
  }, []);

  const handleUpdateExtraDicts = useCallback(
    async (
      dictIds?: string[],
      silent = false
    ): Promise<{
      report: AssetUpdateReport;
      dicts: ExtraDictStatus[];
      reload_failed: boolean;
      reload_error?: string;
    } | null> => {
      // UP07: Acquire busy guard atomically BEFORE the very first `await` so rapid double-clicks
      // during slow settings saves cannot launch duplicate dictionary updates.
      if (updatingDictsRef.current) {
        if (!silent) showToast("扩展词库更新正在进行中，请稍候");
        return null;
      }
      if (switchingAccountRef.current || bootstrapStaleRef.current) {
        if (!silent) showToast("配置正在同步，请先刷新后再试", true);
        return null;
      }
      updatingDictsRef.current = true;
      setUpdatingDicts(true);
      try {
        const epoch = accountEpochRef.current;
        const flushed = await enqueueFlushUncommitted(epoch, {
          errorPrefix: "更新词库前保存待提交配置失败",
          showErrorToast: !silent,
          updateUi: true,
          emitReloadToast: false,
        });
        if (!flushed.ok || Object.keys(failedPatchRef.current).length > 0) {
          if (!silent) {
            showToast("存在未保存的本地配置，已暂停词库更新，请重试后再操作", true, 6000);
          }
          return null;
        }
        const preSettingsSeq = settingsSeqRef.current;
        setDictUpdateProgress({
          kind: "dicts",
          current_index: 0,
          total: dictIds?.length ?? 0,
          current_name: "",
          percent: 0,
          stage: "checking",
          message: "正在检查已安装词库的更新…",
        });
        const res = await api.updateInstalledExtraDicts(dictIds);
        if (epoch === accountEpochRef.current) {
          const settingsMoved = settingsSeqRef.current !== preSettingsSeq;
          ++settingsSeqRef.current;
          const appliedSeq = settingsSeqRef.current;
          const task = saveChainRef.current.then(async () => {
            if (epoch !== accountEpochRef.current) return;
            if (settingsMoved || settingsSeqRef.current !== appliedSeq) {
              try {
                const fresh = await api.getBootstrap();
                if (epoch !== accountEpochRef.current || settingsSeqRef.current !== appliedSeq) return;
                lastCommittedSettingsRef.current = fresh.settings;
                lastCommittedAuthRevRef.current = fresh.e2ee_auth_rev;
                const nextUi = overlayUncommittedEdits(fresh.settings);
                settingsRef.current = nextUi;
                setBoot((prev) =>
                  prev
                    ? {
                        ...prev,
                        settings: nextUi,
                        server_running:
                          res.report.updated > 0
                            ? serverRunningFromReload(res.reload_status)
                            : fresh.server_running,
                      }
                    : prev
                );
              } catch {
                /* keep live UI state */
              }
            } else {
              lastCommittedSettingsRef.current = res.settings;
              const nextUi = overlayUncommittedEdits(res.settings);
              settingsRef.current = nextUi;
              setBoot((prev) =>
                prev
                  ? {
                      ...prev,
                      settings: nextUi,
                      ...(res.report.updated > 0
                        ? { server_running: serverRunningFromReload(res.reload_status) }
                        : {}),
                    }
                  : prev
              );
            }
          });
          saveChainRef.current = task.catch(() => {});
          await task;

          if (res.report.updated > 0 || res.reload_failed) {
            updateLastReloadFailed(res.reload_failed);
          }

          setExtraDictsSyncSnapshot((prev) => ({ seq: (prev?.seq ?? 0) + 1, dicts: res.dicts }));
          void refreshAutoUpdateStatus();
          const baseSummary =
            res.report.summary ||
            (res.report.updated > 0
              ? `已更新 ${res.report.updated} 套扩展词库`
              : `已检查 ${res.report.checked} 套扩展词库，均为最新`);
          const summaryMsg = res.reload_failed
            ? res.reload_error
              ? `${baseSummary}；${res.reload_error}，请点击顶部「重试刷新」或重启输入法`
              : `${baseSummary}；但未能通知输入法重载新词库，请点击顶部「重试刷新」或重启输入法`
            : baseSummary;
          setDictUpdateProgress({
            kind: "dicts",
            current_index: res.report.checked,
            total: res.report.checked,
            current_name: "",
            percent: 100,
            stage: res.reload_failed || (res.report.failed > 0 && res.report.updated === 0) ? "error" : "done",
            message: summaryMsg,
          });
          const hasWarning = res.reload_failed || res.report.failed > 0;
          if (silent) {
            if (res.reload_failed) {
              showToast(summaryMsg, true, 6500);
            } else if (res.report.updated > 0) {
              showToast(summaryMsg, false, 4500);
            }
          } else {
            showToast(summaryMsg, hasWarning, hasWarning ? 6500 : 4000);
          }
        }
        return {
          report: res.report,
          dicts: res.dicts,
          reload_failed: res.reload_failed,
          reload_error: res.reload_error,
        };
      } catch (err) {
        const errMsg = `更新扩展词库失败：${err}`;
        setDictUpdateProgress({
          kind: "dicts",
          current_index: 0,
          total: 0,
          current_name: "",
          percent: 0,
          stage: "error",
          message: errMsg,
        });
        if (!silent) {
          showToast(errMsg, true, 6000);
        }
        return null;
      } finally {
        updatingDictsRef.current = false;
        setUpdatingDicts(false);
      }
    },
    [enqueueFlushUncommitted, refreshAutoUpdateStatus, showToast, updateLastReloadFailed]
  );

  const handleUpdateModels = useCallback(
    async (silent = false): Promise<AssetUpdateReport | null> => {
      if (updatingModelsRef.current) {
        if (!silent) showToast("模型更新检查正在进行中，请稍候");
        return null;
      }
      if (localAiOpBusyRef.current) {
        if (!silent) showToast("本地 AI 正在部署或停止，请完成后再更新模型", true);
        return null;
      }
      updatingModelsRef.current = true;
      setUpdatingModels(true);
      setModelUpdateProgress({
        kind: "models",
        current_index: 0,
        total: 0,
        current_name: "",
        percent: 0,
        stage: "checking",
        message: "正在检查已安装模型的更新…",
      });
      try {
        const report = await api.updateInstalledModels();
        setModelsUpdatedVersion((v) => v + 1);
        void refreshAutoUpdateStatus();
        const summaryMsg =
          report.summary ||
          (report.updated > 0
            ? `已更新 ${report.updated} 项本地模型`
            : `已检查 ${report.checked} 项模型，均为最新`);
        setModelUpdateProgress({
          kind: "models",
          current_index: report.checked,
          total: report.checked,
          current_name: "",
          percent: 100,
          stage: report.failed > 0 && report.updated === 0 ? "error" : "done",
          message: summaryMsg,
        });
        if (silent) {
          if (report.updated > 0) {
            showToast(summaryMsg, false, 4500);
          }
        } else {
          showToast(summaryMsg, report.failed > 0, report.failed > 0 ? 6000 : 4000);
        }
        return report;
      } catch (err) {
        const errMsg = `更新模型失败：${err}`;
        setModelUpdateProgress({
          kind: "models",
          current_index: 0,
          total: 0,
          current_name: "",
          percent: 0,
          stage: "error",
          message: errMsg,
        });
        if (!silent) {
          showToast(errMsg, true, 6000);
        }
        return null;
      } finally {
        updatingModelsRef.current = false;
        setUpdatingModels(false);
      }
    },
    [refreshAutoUpdateStatus, showToast]
  );

  const handleCheckUpdate = useCallback(
    async (silent = false) => {
      if (bootPlatformRef.current && bootPlatformRef.current !== "windows") return;
      setCheckingUpdate(true);
      setUpdateProgress(null);
      try {
        const info = await api.checkAppUpdate();
        setUpdateInfo(info);
        const nextState = await api.recordAppUpdateChecked().catch(() => null);
        if (nextState) {
          setAutoUpdateStatus((prev) => (prev ? { ...prev, app_due: false, state: nextState } : prev));
        } else {
          void refreshAutoUpdateStatus();
        }
        if (info.has_update && !silent) {
          setDismissedUpdateVer("");
        }
        if (!silent) {
          showToast(
            info.has_update
              ? `发现新版本 v${info.latest_version}`
              : `当前已是最新版本 v${info.current_version}`
          );
        }
      } catch (err) {
        if (!silent) {
          showToast(`检查更新失败：${err}`, true);
        }
      } finally {
        setCheckingUpdate(false);
      }
    },
    [refreshAutoUpdateStatus, showToast]
  );

  useEffect(() => {
    let active = true;
    const unlisteners: (() => void)[] = [];
    listen<AppUpdateProgress>("app-update-progress", (event) => {
      if (active) {
        setUpdateProgress(event.payload);
      }
    })
      .then((fn) => {
        if (!active) fn();
        else unlisteners.push(fn);
      })
      .catch(() => {
        // Non-Tauri browser preview: ignore
      });

    // UP08: Route dict vs model asset progress to independent state slots so concurrent updates never overwrite each other.
    listen<AssetUpdateProgress>("asset-update-progress", (event) => {
      if (!active) return;
      if (event.payload.kind === "dicts") {
        setDictUpdateProgress(event.payload);
      } else if (event.payload.kind === "models") {
        setModelUpdateProgress(event.payload);
      }
    })
      .then((fn) => {
        if (!active) fn();
        else unlisteners.push(fn);
      })
      .catch(() => {
        // Non-Tauri browser preview: ignore
      });

    return () => {
      active = false;
      for (const fn of unlisteners) fn();
    };
  }, []);

  const handleInstallUpdate = useCallback(async () => {
    if (installingUpdateRef.current || installingUpdate || checkingUpdate || !updateInfo?.has_update) return;
    const targetVer = updateInfo.latest_version;
    setUpdateAutoCountdown(null);
    installingUpdateRef.current = true;
    setInstallingUpdate(true);
    setUpdateProgress({
      stage: "downloading",
      version: targetVer,
      downloaded_bytes: 0,
      total_bytes: updateInfo.installer_size,
      speed_bps: 0,
      percent: 0,
      message: `正在下载星语输入法 v${targetVer}…`,
    });
    try {
      const msg = await api.downloadAndLaunchUpdate(targetVer);
      setUpdateProgress((prev) =>
        prev && (prev.stage === "done" || prev.stage === "launching")
          ? prev
          : {
              stage: "done",
              version: targetVer,
              downloaded_bytes: updateInfo.installer_size,
              total_bytes: updateInfo.installer_size,
              speed_bps: 0,
              percent: 100,
              message: msg || `v${targetVer} 已准备就绪，正在启动安装程序…`,
            }
      );
      showToast(msg, false, 6000);
    } catch (err) {
      setUpdateProgress((prev) => ({
        stage: "error",
        version: targetVer,
        downloaded_bytes: prev?.downloaded_bytes ?? 0,
        total_bytes: prev?.total_bytes ?? updateInfo.installer_size,
        speed_bps: 0,
        percent: prev?.percent ?? 0,
        message: `更新失败：${err}`,
      }));
      showToast(`更新失败：${err}`, true, 6000);
    } finally {
      installingUpdateRef.current = false;
      setInstallingUpdate(false);
    }
  }, [checkingUpdate, installingUpdate, showToast, updateInfo]);

  const handleDismissUpdateModal = useCallback(() => {
    if (installingUpdateRef.current) return;
    setUpdateAutoCountdown(null);
    setUpdateModalOpen(false);
    if (updateInfo?.latest_version) {
      setDismissedUpdateVer(updateInfo.latest_version);
    }
  }, [updateInfo]);

  // 8-hour Windows automatic software update check (NEVER on iOS / non-Windows when !app_supported)
  const runScheduledAppCheck = useCallback(async () => {
    if (bootPlatformRef.current !== "windows") return;
    if (appCheckRunningRef.current || installingUpdateRef.current || updateModalOpenRef.current) return;
    appCheckRunningRef.current = true;
    try {
      const status = await api.getAutoUpdateStatus();
      setAutoUpdateStatus(status);
      if (!status.app_supported) return;
      const launchFlag = await api.consumeAutoUpdateLaunchFlag().catch(() => false);
      // WIN05: `--auto-update` launch flag ONLY bypasses the 8h interval wait (`status.app_due`).
      // It must NEVER bypass the user's live `auto_update_app` setting.
      const autoAppEnabled =
        settingsRef.current?.advanced.auto_update_app ?? status.auto_update_app ?? true;
      if (!autoAppEnabled) {
        return;
      }
      if (!launchFlag && !status.app_due) {
        return;
      }
      setCheckingUpdate(true);
      setUpdateProgress(null);
      try {
        const info = await api.checkAppUpdate();
        setUpdateInfo(info);
        const nextState = await api.recordAppUpdateChecked().catch(() => null);
        if (nextState) {
          setAutoUpdateStatus((prev) => (prev ? { ...prev, app_due: false, state: nextState } : prev));
        } else {
          void refreshAutoUpdateStatus();
        }
        // WIN05: Re-check live `settings.advanced.auto_update_app` AFTER the async network check
        // and BEFORE displaying the update modal or starting the auto-download countdown.
        const stillAutoAppEnabled =
          settingsRef.current?.advanced.auto_update_app ?? status.auto_update_app ?? true;
        if (
          stillAutoAppEnabled &&
          info.has_update &&
          (launchFlag || dismissedUpdateVerRef.current !== info.latest_version)
        ) {
          setDismissedUpdateVer("");
          setUpdateModalOpen(true);
          setUpdateAutoCountdown(5);
        }
      } finally {
        setCheckingUpdate(false);
      }
    } catch {
      // Silent background check: ignore transient network errors
    } finally {
      appCheckRunningRef.current = false;
    }
  }, [refreshAutoUpdateStatus]);

  // Daily (24h) automatic background update for installed extra dicts & optional models
  const runScheduledAssetUpdates = useCallback(async () => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) return;
    try {
      const status = await api.getAutoUpdateStatus();
      setAutoUpdateStatus(status);
      const autoDicts =
        settingsRef.current?.advanced.auto_update_dicts ?? status.auto_update_dicts ?? true;
      if (autoDicts && status.dicts_due && !updatingDictsRef.current) {
        await handleUpdateExtraDicts(undefined, true);
      }
      const autoModels =
        settingsRef.current?.advanced.auto_update_models ?? status.auto_update_models ?? true;
      if (
        autoModels &&
        status.models_due &&
        !updatingModelsRef.current &&
        !localAiOpBusyRef.current
      ) {
        await handleUpdateModels(true);
      }
    } catch {
      // Silent background check: ignore transient errors
    }
  }, [handleUpdateExtraDicts, handleUpdateModels]);

  // Schedule auto-update checks once after boot (3s app check, 8s dicts/models check, 30-min interval)
  const hasBooted = boot !== null;
  useEffect(() => {
    if (!hasBooted) return;
    void refreshAutoUpdateStatus();
    const assetBootTimer = window.setTimeout(() => {
      void runScheduledAssetUpdates();
    }, 8000);
    const appBootTimer = window.setTimeout(() => {
      void runScheduledAppCheck();
    }, 3000);
    const periodicTimer = window.setInterval(() => {
      void runScheduledAppCheck();
      void runScheduledAssetUpdates();
    }, 30 * 60 * 1000);
    return () => {
      window.clearTimeout(appBootTimer);
      window.clearTimeout(assetBootTimer);
      window.clearInterval(periodicTimer);
    };
  }, [hasBooted, refreshAutoUpdateStatus, runScheduledAppCheck, runScheduledAssetUpdates]);

  // 5-second auto-start countdown inside the Update Prompt Modal (WIN05: always honors live auto_update_app)
  const liveAutoUpdateApp = boot?.settings.advanced.auto_update_app ?? true;
  useEffect(() => {
    if (!updateModalOpen || updateAutoCountdown === null) return;
    const autoEnabledNow = settingsRef.current?.advanced.auto_update_app ?? liveAutoUpdateApp;
    if (!autoEnabledNow || installingUpdate || !updateInfo?.has_update) {
      setUpdateAutoCountdown(null);
      return;
    }
    if (updateAutoCountdown <= 0) {
      setUpdateAutoCountdown(null);
      if (settingsRef.current?.advanced.auto_update_app === false || !liveAutoUpdateApp) {
        return;
      }
      void handleInstallUpdate();
      return;
    }
    const timer = window.setTimeout(() => {
      if (settingsRef.current?.advanced.auto_update_app === false) {
        setUpdateAutoCountdown(null);
        return;
      }
      setUpdateAutoCountdown((prev) => (prev === null ? null : prev - 1));
    }, 1000);
    return () => window.clearTimeout(timer);
  }, [
    updateModalOpen,
    updateAutoCountdown,
    liveAutoUpdateApp,
    installingUpdate,
    updateInfo,
    handleInstallUpdate,
  ]);

  // Focus management & Escape/Tab handling for the accessible Update Prompt Modal
  useEffect(() => {
    if (!updateModalOpen) return;
    updateModalPrevFocusRef.current = document.activeElement as HTMLElement | null;
    const focusTimer = window.setTimeout(() => {
      if (updateModalPrimaryBtnRef.current && !updateModalPrimaryBtnRef.current.disabled) {
        updateModalPrimaryBtnRef.current.focus();
      } else {
        updateModalRef.current?.focus();
      }
    }, 0);
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (!installingUpdateRef.current) {
          e.preventDefault();
          handleDismissUpdateModal();
        }
        return;
      }
      if (e.key === "Tab" && updateModalRef.current) {
        const focusables = Array.from(
          updateModalRef.current.querySelectorAll<HTMLElement>(
            'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])'
          )
        );
        if (focusables.length === 0) return;
        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        if (e.shiftKey && document.activeElement === first) {
          e.preventDefault();
          last.focus();
        } else if (!e.shiftKey && document.activeElement === last) {
          e.preventDefault();
          first.focus();
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.clearTimeout(focusTimer);
      window.removeEventListener("keydown", onKeyDown);
      updateModalPrevFocusRef.current?.focus?.();
    };
  }, [updateModalOpen, handleDismissUpdateModal]);

  if (!boot) {
    return (
      <div
        style={{
          minBlockSize: "100dvh",
          display: "grid",
          placeItems: "center",
          padding: 24,
          color: "var(--text-secondary)",
        }}
      >
        {bootError ? (
          <div style={{ maxInlineSize: 480, textAlign: "center", display: "grid", gap: 14 }}>
            <div style={{ fontWeight: 600, color: "var(--danger, #dc2626)" }}>{bootError}</div>
            <div>
              <button type="button" className="btn btn-primary" onClick={loadInitialBootstrap}>
                重试
              </button>
            </div>
          </div>
        ) : (
          "正在启动设置中心…"
        )}
      </div>
    );
  }

  return (
    <div className="app-shell">
      <aside className="sidebar" aria-label="主导航">
        <div className="brand">
          <img
            src="/xingyu-logo.png"
            alt="星语输入法"
            className="brand-icon"
          />
          <div>
            <div className="brand-title">星语输入法</div>
            <div className="brand-sub">设置中心</div>
          </div>
        </div>

        <nav className="nav-list">
          {NAV_ITEMS.map((item) => (
            <button
              key={item.id}
              type="button"
              className="nav-item"
              aria-current={section === item.id ? "page" : undefined}
              onClick={() => setSection(item.id)}
            >
              {item.icon}
              <span>{item.label}</span>
            </button>
          ))}
        </nav>

        <div className="sidebar-footer">
          <div className="theme-segmented" role="group" aria-label="界面明暗模式">
            <button
              type="button"
              className="theme-btn"
              aria-pressed={colorMode === "system"}
              onClick={() => handleColorMode("system")}
              title="跟随系统"
            >
              <Monitor size={13} />
              自动
            </button>
            <button
              type="button"
              className="theme-btn"
              aria-pressed={colorMode === "light"}
              onClick={() => handleColorMode("light")}
              title="浅色"
            >
              <Sun size={13} />
              浅色
            </button>
            <button
              type="button"
              className="theme-btn"
              aria-pressed={colorMode === "dark"}
              onClick={() => handleColorMode("dark")}
              title="深色"
            >
              <Moon size={13} />
              深色
            </button>
          </div>

          <div className="status-mini">
            <div style={{ display: "flex", alignItems: "center", gap: 7 }}>
              <span className="dot ok" aria-hidden="true" />
              <span>本地离线</span>
            </div>
            {boot.platform === "windows" ? (
              <button
                type="button"
                className="btn"
                disabled={checkingUpdate || installingUpdate}
                onClick={() => handleCheckUpdate(false)}
                style={{ padding: "2px 8px", fontSize: 11 }}
              >
                {checkingUpdate ? "检查中" : `v${boot.app_version} · 检查更新`}
              </button>
            ) : (
              <span style={{ fontSize: 11, opacity: 0.7 }}>v{boot.app_version}</span>
            )}
          </div>
        </div>
      </aside>

      <main className="main-pane">
        {boot.session && (
          <div
            className="card"
            role="status"
            style={{
              marginBlockEnd: 14,
              padding: "12px 16px",
              borderColor: "color-mix(in srgb, #f59e0b 55%, transparent)",
              background: "color-mix(in srgb, #f59e0b 8%, var(--bg-surface))",
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 12,
              flexWrap: "wrap",
            }}
          >
            <div style={{ fontSize: 13 }}>
              <strong>检测到旧版账号会话（{boot.session.user.username}）：</strong>
              可将原个人词库合并至本机，或直接解除绑定以使用当前本地词库（原目录将保留）。
            </div>
            <div style={{ display: "flex", gap: 8 }}>
              <button
                type="button"
                className="btn primary"
                disabled={migratingLegacy}
                onClick={() => handleMigrateLegacySession(true)}
              >
                {migratingLegacy ? "处理中..." : "合并词库并解绑"}
              </button>
              <button
                type="button"
                className="btn"
                disabled={migratingLegacy}
                onClick={() => handleMigrateLegacySession(false)}
              >
                仅解绑
              </button>
            </div>
          </div>
        )}
        {updateInfo?.has_update &&
          boot.platform === "windows" &&
          !updateModalOpen &&
          dismissedUpdateVer !== updateInfo.latest_version && (
            <div
              className="card"
              role="status"
              style={{
                marginBlockEnd: 14,
                padding: "12px 16px",
                borderColor: "color-mix(in srgb, var(--accent) 45%, transparent)",
                background: "color-mix(in srgb, var(--accent) 7%, var(--bg-surface))",
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 12,
                flexWrap: "wrap",
              }}
            >
              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 12,
                  flexWrap: "wrap",
                  width: "100%",
                }}
              >
                <span style={{ fontSize: 13.5 }}>
                  <strong>发现新版本 v{updateInfo.latest_version}</strong>
                  <span style={{ color: "var(--text-secondary)", marginInlineStart: 8 }}>
                    {installingUpdate && updateProgress?.message
                      ? updateProgress.message
                      : `当前版本 v${updateInfo.current_version}`}
                  </span>
                </span>
                <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                  <button
                    type="button"
                    className="btn btn-primary"
                    disabled={checkingUpdate || installingUpdate}
                    onClick={handleInstallUpdate}
                  >
                    {installingUpdate
                      ? updateProgress && updateProgress.total_bytes > 0 && updateProgress.stage === "downloading"
                        ? `下载中 ${Math.round(updateProgress.percent)}%`
                        : updateProgress?.stage === "verifying"
                          ? "校验中…"
                          : updateProgress?.stage === "launching"
                            ? "启动中…"
                            : "下载中…"
                      : `立即更新`}
                  </button>
                  <button
                    type="button"
                    className="btn"
                    onClick={() => setSection("ecosystem")}
                  >
                    详情
                  </button>
                  <button
                    type="button"
                    className="btn"
                    onClick={() => setDismissedUpdateVer(updateInfo.latest_version)}
                  >
                    稍后
                  </button>
                </div>
              </div>
              {installingUpdate && updateProgress && (
                <div
                  role="progressbar"
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={Math.round(Math.max(0, Math.min(100, updateProgress.percent)))}
                  style={{
                    width: "100%",
                    height: 6,
                    borderRadius: 99,
                    background: "var(--border-subtle)",
                    overflow: "hidden",
                  }}
                >
                  <div
                    style={{
                      height: "100%",
                      width: `${
                        updateProgress.stage === "downloading" && updateProgress.total_bytes === 0
                          ? 35
                          : Math.max(2, Math.min(100, updateProgress.percent))
                      }%`,
                      background: "var(--accent)",
                      transition: "width 0.2s ease",
                    }}
                  />
                </div>
              )}
            </div>
          )}
        {lastReloadFailed && (
          <div
            className="card"
            role="status"
            style={{
              marginBlockEnd: 14,
              padding: "10px 16px",
              borderColor: "color-mix(in srgb, #f59e0b 55%, transparent)",
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              flexWrap: "wrap",
              gap: 12,
            }}
          >
            <span style={{ fontSize: 13, flex: "1 1 240px", minWidth: 0, overflowWrap: "anywhere" }}>
              最新配置已保存，但未能自动通知运行中的输入法服务生效。
            </span>
            <button type="button" className="btn" onClick={handleHotReload}>
              重试刷新
            </button>
          </div>
        )}
        {unresolvedOpError && (
          <div
            className="card"
            role="alert"
            style={{
              marginBlockEnd: 14,
              padding: "10px 16px",
              borderColor: "rgba(239, 68, 68, 0.45)",
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              flexWrap: "wrap",
              gap: 12,
            }}
          >
            <span style={{ fontSize: 13, flex: "1 1 240px", minWidth: 0, overflowWrap: "anywhere" }}>
              上次操作未完成（{unresolvedOpError}），可刷新配置后重试。
            </span>
            <div style={{ display: "inline-flex", alignItems: "center", gap: 8, flexShrink: 0 }}>
              <button
                type="button"
                className="btn"
                onClick={() => {
                  unresolvedOpErrorRef.current = null;
                  setUnresolvedOpError(null);
                }}
              >
                关闭
              </button>
              <button type="button" className="btn btn-primary" onClick={refreshBootstrap}>
                刷新配置
              </button>
            </div>
          </div>
        )}
        {bootstrapStale && (
          <div
            className="card"
            role="alert"
            style={{
              marginBlockEnd: 14,
              padding: "12px 16px",
              borderColor: "rgba(239, 68, 68, 0.45)",
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              flexWrap: "wrap",
              gap: 12,
            }}
          >
            <span style={{ fontSize: 13, flex: "1 1 240px", minWidth: 0, overflowWrap: "anywhere" }}>
              本地配置状态待同步，为避免覆盖数据，暂已锁定保存。
            </span>
            <button type="button" className="btn btn-primary" onClick={refreshBootstrap}>
              重新加载
            </button>
          </div>
        )}
        {section === "common" && (
          <CommonPage
            settings={boot.settings}
            onPatchInput={patchInput}
            onPatchFuzzy={patchFuzzy}
            onPatchCompat={patchCompat}
          />
        )}
        {section === "appearance" && (
          <AppearancePage
            settings={boot.settings}
            builtinSkins={boot.builtin_skins}
            hasWindowsServer={boot.has_windows_server}
            onPatchAppearance={patchAppearance}
            onPatchFloatingBar={patchFloatingBar}
            onPatchInput={patchInput}
            onLaunchDemo={handleLaunchDemo}
            onHotReload={handleHotReload}
            onNotify={showToast}
          />
        )}
        {section === "keys" && (
          <KeysPage
            settings={boot.settings}
            onPatchHotkeys={patchHotkeys}
            onPatchInput={patchInput}
          />
        )}
        {section === "dict" && (
          <DictPage
            settings={boot.settings}
            prefs={boot.prefs}
            syncSaveVersion={syncSaveVersion}
            autoUpdateStatus={autoUpdateStatus}
            dictUpdateProgress={dictUpdateProgress}
            updatingDicts={updatingDicts}
            extraDictsSyncSnapshot={extraDictsSyncSnapshot}
            onPatchDict={patchDict}
            onPatchAdvanced={patchAdvanced}
            onPatchSync={patchSync}
            onE2eeSyncNow={() => handleE2eeSyncNow(false)}
            onTestE2eeWebdav={handleTestE2eeWebdav}
            onToggleLanE2eeRelay={handleToggleLanE2eeRelay}
            onInstallExtraDict={handleInstallExtraDict}
            onImportCustomDict={handleImportCustomDict}
            onRemoveExtraDict={handleRemoveExtraDict}
            onUpdateExtraDicts={(dictIds) => handleUpdateExtraDicts(dictIds, false)}
            onPinWord={handlePinWord}
            onDeleteWord={handleDeleteWord}
            onClearPref={handleClearPref}
            onImportLegacy={handleImportLegacy}
            onExportBackup={handleExportBackup}
            onImportBackup={handleImportBackup}
          />
        )}
        {section === "advanced" && (
          <AdvancedPage
            settings={boot.settings}
            onPatchCompat={patchCompat}
            onResetDefaults={handleResetDefaults}
          />
        )}
        {section === "ai" && (
          <AiPage
            settings={boot.settings}
            autoUpdateStatus={autoUpdateStatus}
            modelUpdateProgress={modelUpdateProgress}
            updatingModels={updatingModels}
            modelsUpdatedVersion={modelsUpdatedVersion}
            onPatchAi={patchAi}
            onPatchAdvanced={patchAdvanced}
            onTestAi={handleTestAiHealth}
            onDeployLocalAi={handleLocalAiDeploy}
            onStopLocalAi={handleLocalAiStop}
            onDeleteLocalAiModel={handleLocalAiDeleteModel}
            onUninstallLocalAiRuntime={handleLocalAiUninstallRuntime}
            onUpdateModels={() => handleUpdateModels(false)}
          />
        )}
        {section === "voice" && (
          <VoicePage
            settings={boot.settings}
            autoUpdateStatus={autoUpdateStatus}
            modelUpdateProgress={modelUpdateProgress}
            updatingModels={updatingModels}
            modelsUpdatedVersion={modelsUpdatedVersion}
            onPatchVoice={patchVoice}
            onPatchAdvanced={patchAdvanced}
            onFlushSettings={() => flushPendingForE2ee(accountEpochRef.current)}
            onUpdateModels={() => handleUpdateModels(false)}
          />
        )}
        {section === "ecosystem" && (
          <EcosystemPage
            platform={boot.platform}
            appVersion={boot.app_version}
            dataDir={boot.data_dir}
            deviceId={boot.device_id}
            serverRunning={boot.server_running}
            settings={boot.settings}
            updateInfo={updateInfo}
            updateProgress={updateProgress}
            checkingUpdate={checkingUpdate}
            installingUpdate={installingUpdate}
            autoUpdateStatus={autoUpdateStatus}
            dictUpdateProgress={dictUpdateProgress}
            modelUpdateProgress={modelUpdateProgress}
            updatingDicts={updatingDicts}
            updatingModels={updatingModels}
            onCheckUpdate={() => handleCheckUpdate(false)}
            onInstallUpdate={handleInstallUpdate}
            onPatchAdvanced={patchAdvanced}
            onUpdateExtraDicts={(dictIds) => handleUpdateExtraDicts(dictIds, false)}
            onUpdateModels={() => handleUpdateModels(false)}
          />
        )}
      </main>

      {updateModalOpen && updateInfo?.has_update && boot.platform === "windows" && (
        <div
          className="modal-backdrop"
          onClick={(e) => {
            if (e.target === e.currentTarget && !installingUpdate) {
              handleDismissUpdateModal();
            }
          }}
        >
          <div
            ref={updateModalRef}
            className="modal-dialog"
            role="dialog"
            aria-modal="true"
            aria-labelledby="update-modal-title"
            aria-describedby="update-modal-desc"
            tabIndex={-1}
          >
            <div className="modal-head">
              <div>
                <h2 id="update-modal-title" className="modal-title">
                  发现新版本 v{updateInfo.latest_version}
                </h2>
                <p id="update-modal-desc" className="modal-subtitle">
                  当前版本 v{updateInfo.current_version}
                  {updateInfo.installer_size > 0
                    ? ` · ${fmtAppUpdateBytes(updateInfo.installer_size)}`
                    : ""}
                </p>
              </div>
              {!installingUpdate && (
                <button
                  type="button"
                  className="btn btn-sm"
                  aria-label="稍后提醒并关闭弹窗"
                  onClick={handleDismissUpdateModal}
                >
                  <X size={15} />
                </button>
              )}
            </div>

            <div className="modal-info-box">
              <div style={{ display: "flex", alignItems: "center", gap: 6, color: "var(--text-primary)", fontWeight: 600 }}>
                <ShieldCheck size={15} style={{ color: "var(--ok)", flexShrink: 0 }} />
                保留个人词库与设置
              </div>
              <div>
                更新将保留您的个人词库、自定义短语与偏好设置，并在启动安装前自动校验安装包完整性。
              </div>
            </div>

            {updateInfo.release_notes && updateInfo.release_notes.trim().length > 0 && (
              <pre className="modal-notes">{updateInfo.release_notes.trim()}</pre>
            )}

            {updateAutoCountdown !== null && !installingUpdate && updateProgress?.stage !== "done" && (
              <div className="countdown-pill" role="status" aria-live="polite">
                <span>{updateAutoCountdown} 秒后自动开始下载并安装…</span>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => setUpdateAutoCountdown(null)}
                >
                  暂停倒计时
                </button>
              </div>
            )}

            {updateProgress &&
              (installingUpdate ||
                updateProgress.stage === "done" ||
                updateProgress.stage === "error") && (
                <div
                  role="status"
                  aria-live="polite"
                  className={`progress-panel ${updateProgress.stage === "error" ? "is-error" : ""}`}
                  style={{ marginTop: 0 }}
                >
                  <div className="progress-head">
                    <span style={{ fontWeight: 600 }}>{updateProgress.message}</span>
                    {updateProgress.stage === "downloading" && (
                      <span className="progress-meta">
                        {updateProgress.total_bytes > 0
                          ? `${Math.round(updateProgress.percent)}% · ${fmtAppUpdateBytes(updateProgress.downloaded_bytes)} / ${fmtAppUpdateBytes(updateProgress.total_bytes)}`
                          : fmtAppUpdateBytes(updateProgress.downloaded_bytes)}
                        {updateProgress.speed_bps > 0
                          ? ` · ${fmtAppUpdateSpeed(updateProgress.speed_bps)}`
                          : ""}
                      </span>
                    )}
                    {(updateProgress.stage === "verifying" ||
                      updateProgress.stage === "launching" ||
                      updateProgress.stage === "done") && (
                      <span style={{ color: "var(--accent)", fontWeight: 600, fontVariantNumeric: "tabular-nums" }}>
                        100%
                      </span>
                    )}
                  </div>
                  {updateProgress.stage !== "error" && (
                    <div
                      className="progress-track"
                      role="progressbar"
                      aria-valuemin={0}
                      aria-valuemax={100}
                      aria-valuenow={Math.round(Math.max(0, Math.min(100, updateProgress.percent)))}
                    >
                      <div
                        className="progress-fill"
                        style={{
                          width: `${
                            updateProgress.stage === "downloading" && updateProgress.total_bytes === 0
                              ? 35
                              : Math.max(2, Math.min(100, updateProgress.percent))
                          }%`,
                        }}
                      />
                    </div>
                  )}
                </div>
              )}

            <div className="modal-actions">
              {installingUpdate ? (
                <>
                  <button
                    type="button"
                    className="btn"
                    onClick={() => setUpdateModalOpen(false)}
                  >
                    后台继续下载
                  </button>
                  <button type="button" className="btn btn-primary" disabled>
                    <Download size={14} />
                    {updateProgress && updateProgress.total_bytes > 0 && updateProgress.stage === "downloading"
                      ? `下载中 ${Math.round(updateProgress.percent)}%`
                      : updateProgress?.stage === "verifying"
                        ? "校验中…"
                        : updateProgress?.stage === "launching"
                          ? "正在启动安装…"
                          : "正在下载…"}
                  </button>
                </>
              ) : updateProgress?.stage === "done" ? (
                <button
                  ref={updateModalPrimaryBtnRef}
                  type="button"
                  className="btn btn-primary"
                  onClick={() => setUpdateModalOpen(false)}
                >
                  关闭窗口
                </button>
              ) : (
                <>
                  <button
                    type="button"
                    className="btn"
                    onClick={handleDismissUpdateModal}
                  >
                    稍后提醒
                  </button>
                  <button
                    ref={updateModalPrimaryBtnRef}
                    type="button"
                    className="btn btn-primary"
                    disabled={checkingUpdate || installingUpdate}
                    onClick={() => {
                      setUpdateAutoCountdown(null);
                      void handleInstallUpdate();
                    }}
                  >
                    <Download size={14} />
                    {updateProgress?.stage === "error" ? "重试下载安装" : "立即下载安装"}
                  </button>
                </>
              )}
            </div>
          </div>
        </div>
      )}

      <nav className="mobile-nav" aria-label="底部导航">
        {NAV_ITEMS.map((item) => (
          <button
            key={item.id}
            type="button"
            className="mobile-tab"
            aria-current={section === item.id ? "page" : undefined}
            onClick={() => setSection(item.id)}
          >
            {item.icon}
            <span>{item.short}</span>
          </button>
        ))}
      </nav>

      {toast && (
        <div
          className={`toast ${toast.isError ? "error" : ""}`}
          role="status"
          aria-live="polite"
        >
          {toast.text}
        </div>
      )}
    </div>
  );
}
