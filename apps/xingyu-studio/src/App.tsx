import React, { useCallback, useEffect, useRef, useState } from "react";
import {
  BookMarked,
  Cloud,
  Globe,
  Keyboard,
  Monitor,
  Moon,
  Palette,
  SlidersHorizontal,
  Sparkles,
  Sun,
  Wrench,
} from "lucide-react";
import { api } from "./api";
import { AccountPage } from "./pages/AccountPage";
import { AdvancedPage } from "./pages/AdvancedPage";
import { AiPage } from "./pages/AiPage";
import { AppearancePage } from "./pages/AppearancePage";
import { CommonPage } from "./pages/CommonPage";
import { DictPage } from "./pages/DictPage";
import { EcosystemPage } from "./pages/EcosystemPage";
import { KeysPage } from "./pages/KeysPage";
import type {
  AdvancedSettings,
  AiSettings,
  AppCompatSettings,
  AppUpdateInfo,
  AppearanceSettings,
  BootstrapState,
  DictSettings,
  FloatingBarSettings,
  FuzzyPinyinSettings,
  HotkeySettings,
  InputSettings,
  NavSection,
  SyncSettings,
  XingYuSettings,
} from "./types";

type ColorMode = "system" | "light" | "dark";

const NAV_ITEMS: { id: NavSection; label: string; short: string; icon: React.ReactNode }[] = [
  { id: "common", label: "常用", short: "常用", icon: <SlidersHorizontal /> },
  { id: "appearance", label: "外观与悬浮栏", short: "外观", icon: <Palette /> },
  { id: "keys", label: "按键与快捷键", short: "按键", icon: <Keyboard /> },
  { id: "dict", label: "词库与短语", short: "词库", icon: <BookMarked /> },
  { id: "advanced", label: "高级", short: "高级", icon: <Wrench /> },
  { id: "ai", label: "AI 混输", short: "AI", icon: <Sparkles /> },
  { id: "account", label: "账号与同步", short: "同步", icon: <Cloud /> },
  { id: "ecosystem", label: "五端与关于", short: "关于", icon: <Globe /> },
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
  const saveTimerRef = useRef<number | null>(null);
  const saveSeqRef = useRef<number>(0);
  const saveChainRef = useRef<Promise<void>>(Promise.resolve());
  const accountOpChainRef = useRef<Promise<void>>(Promise.resolve());
  const accountEpochRef = useRef<number>(0);
  const switchingAccountRef = useRef<boolean>(false);
  const bootstrapStaleRef = useRef<boolean>(false);
  const [bootstrapStale, setBootstrapStale] = useState<boolean>(false);
  const [updateInfo, setUpdateInfo] = useState<AppUpdateInfo | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState<boolean>(false);
  const [installingUpdate, setInstallingUpdate] = useState<boolean>(false);
  const [dismissedUpdateVer, setDismissedUpdateVer] = useState<string>("");
  const toastTimerRef = useRef<number | null>(null);

  const showToast = useCallback((text: string, isError = false, durationMs = 3200) => {
    setToast({ text, isError });
    if (toastTimerRef.current) window.clearTimeout(toastTimerRef.current);
    toastTimerRef.current = window.setTimeout(() => setToast(null), durationMs);
  }, []);

  useEffect(() => {
    const epoch = accountEpochRef.current;
    const seq = saveSeqRef.current;
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || seq !== saveSeqRef.current) return;
      try {
        const data = await api.getBootstrap();
        if (epoch !== accountEpochRef.current || seq !== saveSeqRef.current) return;
        settingsRef.current = data.settings;
        setBoot(data);
      } catch (err) {
        if (epoch === accountEpochRef.current) {
          showToast(`加载星语内核失败: ${err}`, true);
        }
      }
    });
    saveChainRef.current = task.catch(() => {});
  }, [showToast]);

  const handleColorMode = (mode: ColorMode) => {
    setColorMode(mode);
    applyColorScheme(mode);
  };

  const commitSettings = useCallback(
    (
      updater: (prev: XingYuSettings) => XingYuSettings,
      immediate = false,
      progressMsg?: { start: string; done: string }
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
      if (saveTimerRef.current) {
        window.clearTimeout(saveTimerRef.current);
        saveTimerRef.current = null;
      }
      const seq = ++saveSeqRef.current;
      const epoch = accountEpochRef.current;
      const runSave = () => {
        const payload = nextSnapshot;
        if (epoch !== accountEpochRef.current || switchingAccountRef.current || bootstrapStaleRef.current) {
          return;
        }
        if (progressMsg) {
          showToast(progressMsg.start, false, 20000);
        }
        saveChainRef.current = saveChainRef.current.then(async () => {
          if (epoch !== accountEpochRef.current || switchingAccountRef.current || bootstrapStaleRef.current) {
            return;
          }
          try {
            const saved = await api.saveSettings(payload);
            if (seq === saveSeqRef.current && epoch === accountEpochRef.current) {
              settingsRef.current = saved;
              setBoot((prev) => (prev ? { ...prev, settings: saved } : prev));
              if (progressMsg) {
                showToast(progressMsg.done, false, 3200);
              }
            }
          } catch (err) {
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
    [showToast]
  );

  const patchInput = (patch: Partial<InputSettings>) => {
    const needsRedeploy =
      "input_mode" in patch ||
      "shuangpin_scheme" in patch ||
      "super_jianpin" in patch ||
      "last_initial_enabled" in patch ||
      "xiaohe_aux_enabled" in patch;
    commitSettings(
      (s) => ({ ...s, input: { ...s.input, ...patch } }),
      true,
      needsRedeploy
        ? {
            start: "正在切换拼音方案（首次编译约 8 秒，后续毫秒级秒切）...",
            done: "拼音方案已切换并实时生效",
          }
        : undefined
    );
  };

  const patchFuzzy = (patch: Partial<FuzzyPinyinSettings>) =>
    commitSettings(
      (s) => ({ ...s, input: { ...s.input, fuzzy: { ...s.input.fuzzy, ...patch } } }),
      true,
      {
        start: "正在更新模糊音规则并热编译词库...",
        done: "模糊音配置已生效",
      }
    );

  const patchCompat = (patch: Partial<AppCompatSettings>) =>
    commitSettings((s) => ({ ...s, app_compat: { ...s.app_compat, ...patch } }), true);

  const patchAppearance = (patch: Partial<AppearanceSettings>) =>
    commitSettings((s) => ({ ...s, appearance: { ...s.appearance, ...patch } }));

  const patchFloatingBar = (patch: Partial<FloatingBarSettings>) =>
    commitSettings(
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
    commitSettings((s) => ({ ...s, hotkeys: { ...s.hotkeys, ...patch } }));

  const patchDict = (patch: Partial<DictSettings>) =>
    commitSettings((s) => ({ ...s, dict: { ...s.dict, ...patch } }), true);

  const patchAdvanced = (patch: Partial<AdvancedSettings>) =>
    commitSettings((s) => ({ ...s, advanced: { ...s.advanced, ...patch } }), true);

  const patchAi = (patch: Partial<AiSettings>) =>
    commitSettings((s) => ({ ...s, ai: { ...s.ai, ...patch } }));

  const patchSync = (patch: Partial<SyncSettings>) =>
    commitSettings((s) => ({ ...s, sync: { ...s.sync, ...patch } }), true);

  const handleResetDefaults = async () => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) {
      showToast("账号切换后配置尚未刷新，请先点击重试加载最新配置", true);
      return;
    }
    const epoch = accountEpochRef.current;
    if (saveTimerRef.current) {
      window.clearTimeout(saveTimerRef.current);
      saveTimerRef.current = null;
    }
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || switchingAccountRef.current || bootstrapStaleRef.current) {
        return;
      }
      try {
        const saved = await api.resetDefaultSettings();
        if (epoch !== accountEpochRef.current) return;
        ++saveSeqRef.current;
        settingsRef.current = saved;
        setBoot((prev) => (prev ? { ...prev, settings: saved } : prev));
        showToast("已恢复默认设置（同步与 AI 地址已保留）");
      } catch (err) {
        if (epoch === accountEpochRef.current) {
          showToast(String(err), true);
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
      window.setTimeout(() => {
        api
          .notifyImeReload()
          .then((ok) =>
            setBoot((prev) => (prev ? { ...prev, server_running: ok } : prev))
          )
          .catch(() => {});
      }, 600);
    } catch (err) {
      showToast(String(err), true);
    }
  };

  const handleHotReload = async () => {
    try {
      const ok = await api.notifyImeReload();
      setBoot((prev) => (prev ? { ...prev, server_running: ok } : prev));
      showToast(
        ok ? "已实时热刷新悬浮候选窗样式" : "未检测到运行中的悬浮窗，点击左侧即可拉起演示"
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
    showToast(`正在下载并热部署「${name}」(${approxSize})...`);
    let resultList: import("./types").ExtraDictStatus[] | null = null;
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || switchingAccountRef.current || bootstrapStaleRef.current) {
        return;
      }
      try {
        const [list, saved] = await api.installExtraDict(id);
        if (epoch !== accountEpochRef.current) return;
        ++saveSeqRef.current;
        settingsRef.current = saved;
        setBoot((prev) => (prev ? { ...prev, settings: saved } : prev));
        resultList = list;
        showToast(`已安装并启用「${name}」`);
      } catch (err) {
        if (epoch === accountEpochRef.current) {
          showToast(`安装「${name}」失败: ${err}`, true);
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
    let resultList: import("./types").ExtraDictStatus[] | null = null;
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || switchingAccountRef.current || bootstrapStaleRef.current) {
        return;
      }
      try {
        const [list, saved] = await api.removeExtraDict(id);
        if (epoch !== accountEpochRef.current) return;
        ++saveSeqRef.current;
        settingsRef.current = saved;
        setBoot((prev) => (prev ? { ...prev, settings: saved } : prev));
        resultList = list;
        showToast(`已卸载「${name}」`);
      } catch (err) {
        if (epoch === accountEpochRef.current) {
          showToast(`卸载失败: ${err}`, true);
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
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || switchingAccountRef.current || bootstrapStaleRef.current) return;
      try {
        const prefs = await api.pinWord(schemaId, code, word);
        if (epoch !== accountEpochRef.current) return;
        setBoot((prev) => (prev ? { ...prev, prefs } : prev));
        showToast(`已将「${word}」固定到 ${code} 首位`);
      } catch (err) {
        if (epoch === accountEpochRef.current) showToast(String(err), true);
      }
    });
    saveChainRef.current = task.catch(() => {});
    await task;
  };

  const handleDeleteWord = async (schemaId: string, code: string, word: string) => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) return;
    const epoch = accountEpochRef.current;
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || switchingAccountRef.current || bootstrapStaleRef.current) return;
      try {
        const prefs = await api.deleteWord(schemaId, code, word);
        if (epoch !== accountEpochRef.current) return;
        setBoot((prev) => (prev ? { ...prev, prefs } : prev));
        showToast(`已隐藏「${word}」（${code}）`);
      } catch (err) {
        if (epoch === accountEpochRef.current) showToast(String(err), true);
      }
    });
    saveChainRef.current = task.catch(() => {});
    await task;
  };

  const handleClearPref = async (schemaId: string, code: string, word: string) => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) return;
    const epoch = accountEpochRef.current;
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || switchingAccountRef.current || bootstrapStaleRef.current) return;
      try {
        const prefs = await api.clearPref(schemaId, code, word);
        if (epoch !== accountEpochRef.current) return;
        setBoot((prev) => (prev ? { ...prev, prefs } : prev));
        showToast(`已还原「${word}」的默认排序`);
      } catch (err) {
        if (epoch === accountEpochRef.current) showToast(String(err), true);
      }
    });
    saveChainRef.current = task.catch(() => {});
    await task;
  };

  const handleImportLegacy = async () => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) return;
    const epoch = accountEpochRef.current;
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || switchingAccountRef.current || bootstrapStaleRef.current) return;
      try {
        const [count, prefs] = await api.importLegacyRimePrefs();
        if (epoch !== accountEpochRef.current) return;
        setBoot((prev) => (prev ? { ...prev, prefs } : prev));
        showToast(
          count > 0
            ? `已成功导入 ${count} 条外部置顶/删词记忆`
            : "未检测到新增可导入的外部记忆记录"
        );
      } catch (err) {
        if (epoch === accountEpochRef.current) showToast(String(err), true);
      }
    });
    saveChainRef.current = task.catch(() => {});
    await task;
  };

  // PRIV01-A: Serialize account switches & bootstrap retries on `accountOpChainRef`, bump `accountEpochRef`
  // immediately on any switch, and drain `saveChainRef` (including pending saves/sync/reset) BEFORE auth IPC
  // so stale responses from a previous account epoch can NEVER clear the stale lock or overwrite `settingsRef`.
  const refreshBootstrap = async () => {
    const run = accountOpChainRef.current.then(async () => {
      const myEpoch = accountEpochRef.current;
      switchingAccountRef.current = true;
      try {
        const fresh = await api.getBootstrap();
        if (myEpoch !== accountEpochRef.current) return;
        ++saveSeqRef.current;
        settingsRef.current = fresh.settings;
        setBoot(fresh);
        bootstrapStaleRef.current = false;
        setBootstrapStale(false);
        showToast("账号与个人配置已重新同步");
      } catch (err) {
        if (myEpoch === accountEpochRef.current) {
          showToast(`重新加载账号配置失败: ${err}`, true);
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

  const withAccountSwitch = async (op: () => Promise<string>) => {
    // Immediately invalidate any in-flight saves/syncs/resets/refreshes before even entering queue!
    const myEpoch = ++accountEpochRef.current;
    switchingAccountRef.current = true;
    if (saveTimerRef.current) {
      window.clearTimeout(saveTimerRef.current);
      saveTimerRef.current = null;
    }
    ++saveSeqRef.current;

    const run = accountOpChainRef.current.then(async () => {
      if (myEpoch !== accountEpochRef.current) return;
      switchingAccountRef.current = true;
      let authChanged = false;
      try {
        if (saveTimerRef.current) {
          window.clearTimeout(saveTimerRef.current);
          saveTimerRef.current = null;
        }
        ++saveSeqRef.current;
        await saveChainRef.current;
        const msg = await op();
        authChanged = true;
        bootstrapStaleRef.current = true;
        void authChanged;
        const fresh = await api.getBootstrap();
        if (myEpoch !== accountEpochRef.current) return;
        ++saveSeqRef.current;
        settingsRef.current = fresh.settings;
        setBoot(fresh);
        bootstrapStaleRef.current = false;
        setBootstrapStale(false);
        showToast(msg);
      } finally {
        if (myEpoch === accountEpochRef.current) {
          switchingAccountRef.current = bootstrapStaleRef.current;
          setBootstrapStale(bootstrapStaleRef.current);
        }
      }
    });
    accountOpChainRef.current = run.catch(() => {});
    await run;
  };

  const handleRegister = async (
    url: string,
    username: string,
    email: string,
    password: string,
    deviceName: string
  ) => {
    try {
      await withAccountSwitch(async () => {
        const session = await api.authRegister(url, username, email, password, deviceName);
        return `欢迎加入星语，${session.user.username}`;
      });
    } catch (err) {
      showToast(`注册失败: ${err}`, true);
    }
  };

  const handleLogin = async (
    url: string,
    identifier: string,
    password: string,
    deviceName: string
  ) => {
    try {
      await withAccountSwitch(async () => {
        const session = await api.authLogin(url, identifier, password, deviceName);
        return `已登录 ${session.user.username}`;
      });
    } catch (err) {
      showToast(`登录失败: ${err}`, true);
    }
  };

  const handleLogout = async () => {
    try {
      await withAccountSwitch(async () => {
        await api.authLogout();
        return "已退出当前账号（已切回本机个人词库）";
      });
    } catch (err) {
      showToast(String(err), true);
    }
  };

  const handleDeleteAccount = async () => {
    try {
      await withAccountSwitch(async () => {
        await api.authDeleteAccount();
        return "账号及云端同步数据已永久注销删除";
      });
    } catch (err) {
      showToast(`注销账号失败: ${err}`, true);
    }
  };

  const handleSyncNow = async () => {
    if (switchingAccountRef.current || bootstrapStaleRef.current) {
      showToast("账号切换后配置尚未刷新，请先点击重试加载最新配置", true);
      return;
    }
    const epoch = accountEpochRef.current;
    const pendingSnapshot = saveTimerRef.current ? settingsRef.current : null;
    if (saveTimerRef.current) {
      window.clearTimeout(saveTimerRef.current);
      saveTimerRef.current = null;
      ++saveSeqRef.current;
    }
    const task = saveChainRef.current.then(async () => {
      if (epoch !== accountEpochRef.current || switchingAccountRef.current || bootstrapStaleRef.current) {
        return;
      }
      try {
        if (pendingSnapshot) {
          await api.saveSettings(pendingSnapshot);
          if (epoch !== accountEpochRef.current) return;
        }
        const view = await api.syncNow();
        if (epoch !== accountEpochRef.current) return;
        ++saveSeqRef.current;
        settingsRef.current = view.settings;
        setBoot((prev) =>
          prev
            ? {
                ...prev,
                settings: view.settings,
                prefs: view.prefs,
                sync_rev: view.sync_rev,
              }
            : prev
        );
        showToast(
          `同步完成 (Rev.${view.sync_rev}) · 合并 ${view.outcome.prefs_merged.applied} 条偏好`
        );
      } catch (err) {
        if (epoch === accountEpochRef.current) {
          showToast(`同步失败: ${err}`, true);
        }
      }
    });
    saveChainRef.current = task.catch(() => {});
    await task;
  };

  const handleLoadSummary = useCallback(async () => {
    try {
      return await api.getAccountSummary();
    } catch {
      return null;
    }
  }, []);

  const handleCheckUpdate = useCallback(
    async (silent = false) => {
      setCheckingUpdate(true);
      try {
        const info = await api.checkAppUpdate();
        setUpdateInfo(info);
        if (!silent) {
          showToast(
            info.has_update
              ? `发现新版本 v${info.latest_version}（已获取官方 SHA-256 摘要，安装前自动校验）`
              : `当前已是最新版本 v${info.current_version}`
          );
        }
      } catch (err) {
        if (!silent) {
          showToast(`检查更新失败: ${err}`, true);
        }
      } finally {
        setCheckingUpdate(false);
      }
    },
    [showToast]
  );

  const handleInstallUpdate = useCallback(async () => {
    if (installingUpdate || checkingUpdate || !updateInfo?.has_update) return;
    const targetVer = updateInfo.latest_version;
    setInstallingUpdate(true);
    showToast(`正在从 GitHub Releases 下载 v${targetVer} 并在安装前校验 SHA-256，请稍候...`, false, 30000);
    try {
      const msg = await api.downloadAndLaunchUpdate(targetVer);
      showToast(msg, false, 6000);
    } catch (err) {
      showToast(`更新失败: ${err}`, true, 6000);
    } finally {
      setInstallingUpdate(false);
    }
  }, [checkingUpdate, installingUpdate, showToast, updateInfo]);

  // WEB01: Strictly honor zero unsolicited network calls on startup — update checks run ONLY when user clicks.

  if (!boot) {
    return (
      <div
        style={{
          minBlockSize: "100dvh",
          display: "grid",
          placeItems: "center",
          color: "var(--text-secondary)",
        }}
      >
        正在连接星语 Rust 内核...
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
            <div className="brand-sub">属性设置 · XingYu Studio</div>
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
              <span
                className={`dot ${boot.session ? "ok" : "muted"}`}
                aria-hidden="true"
              />
              <span>
                {boot.session
                  ? `${boot.session.user.username} · Rev.${boot.sync_rev}`
                  : "未登录同步账号"}
              </span>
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
              <span style={{ fontSize: 11, opacity: 0.7 }}>v{boot.app_version} · {boot.platform}</span>
            )}
          </div>
        </div>
      </aside>

      <main className="main-pane">
        {updateInfo?.has_update &&
          boot.platform === "windows" &&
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
              <span style={{ fontSize: 13.5 }}>
                <strong>发现星语输入法 v{updateInfo.latest_version}</strong>
                <span style={{ color: "var(--text-secondary)", marginInlineStart: 8 }}>
                  当前 v{updateInfo.current_version} · 安装前自动校验官方 SHA-256 哈希
                </span>
              </span>
              <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                <button
                  type="button"
                  className="btn btn-primary"
                  disabled={checkingUpdate || installingUpdate}
                  onClick={handleInstallUpdate}
                >
                  {installingUpdate ? "校验下载中..." : `立即更新 v${updateInfo.latest_version}`}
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
                  暂不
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
              gap: 12,
            }}
          >
            <span style={{ fontSize: 13 }}>
              账号已切换，但最新配置尚未刷新完成；为防止跨账号串写，设置保存已暂时锁定。
            </span>
            <button type="button" className="btn btn-primary" onClick={refreshBootstrap}>
              重试加载配置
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
            onPatchDict={patchDict}
            onInstallExtraDict={handleInstallExtraDict}
            onRemoveExtraDict={handleRemoveExtraDict}
            onPinWord={handlePinWord}
            onDeleteWord={handleDeleteWord}
            onClearPref={handleClearPref}
            onImportLegacy={handleImportLegacy}
          />
        )}
        {section === "advanced" && (
          <AdvancedPage
            settings={boot.settings}
            onPatchInput={patchInput}
            onPatchAdvanced={patchAdvanced}
            onResetDefaults={handleResetDefaults}
          />
        )}
        {section === "ai" && (
          <AiPage
            settings={boot.settings}
            onPatchAi={patchAi}
            onTestAi={api.testAiHealth}
          />
        )}
        {section === "account" && (
          <AccountPage
            settings={boot.settings}
            session={boot.session}
            syncRev={boot.sync_rev}
            hostname={boot.hostname}
            onPatchSync={patchSync}
            onTestServer={api.testSyncHealth}
            onRegister={handleRegister}
            onLogin={handleLogin}
            onLogout={handleLogout}
            onDeleteAccount={handleDeleteAccount}
            onSyncNow={handleSyncNow}
            onLoadSummary={handleLoadSummary}
          />
        )}
        {section === "ecosystem" && (
          <EcosystemPage
            platform={boot.platform}
            appVersion={boot.app_version}
            dataDir={boot.data_dir}
            deviceId={boot.device_id}
            serverRunning={boot.server_running}
            updateInfo={updateInfo}
            checkingUpdate={checkingUpdate}
            installingUpdate={installingUpdate}
            onCheckUpdate={() => handleCheckUpdate(false)}
            onInstallUpdate={handleInstallUpdate}
          />
        )}
      </main>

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
