import React, { useEffect, useState } from "react";
import {
  CheckCircle2,
  Cloud,
  Laptop,
  LogOut,
  RefreshCw,
  Server,
  Smartphone,
  Tablet,
  UserPlus,
  XCircle,
} from "lucide-react";
import { SwitchRow } from "../components/SwitchRow";
import type {
  AccountSummary,
  AiHealthReport,
  SessionView,
  SyncSettings,
  XingYuSettings,
} from "../types";

interface AccountPageProps {
  settings: XingYuSettings;
  session: SessionView | null;
  syncRev: number;
  hostname: string;
  onPatchSync: (patch: Partial<SyncSettings>) => void;
  onTestServer: (url: string) => Promise<AiHealthReport>;
  onRegister: (
    url: string,
    username: string,
    email: string,
    password: string,
    deviceName: string
  ) => Promise<void>;
  onLogin: (
    url: string,
    identifier: string,
    password: string,
    deviceName: string
  ) => Promise<void>;
  onLogout: () => Promise<void>;
  onDeleteAccount: () => Promise<void>;
  onSyncNow: () => Promise<void>;
  onLoadSummary: () => Promise<AccountSummary | null>;
}

const DEFAULT_SYNC_PLACEHOLDER = "https://sync.xingyu-ime.com";

function platformIcon(platform: string) {
  const p = platform.toLowerCase();
  if (p.includes("android") || p === "ios") return <Smartphone size={16} />;
  if (p.includes("ipad")) return <Tablet size={16} />;
  return <Laptop size={16} />;
}

export const AccountPage: React.FC<AccountPageProps> = ({
  settings,
  session,
  syncRev,
  hostname,
  onPatchSync,
  onTestServer,
  onRegister,
  onLogin,
  onLogout,
  onDeleteAccount,
  onSyncNow,
  onLoadSummary,
}) => {
  const [serverUrl, setServerUrl] = useState(
    session?.server_url || settings.sync.server_url || ""
  );
  const [mode, setMode] = useState<"login" | "register">("login");
  const [username, setUsername] = useState("");
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [deviceName, setDeviceName] = useState(hostname || "My-PC");
  const [busy, setBusy] = useState(false);
  const [serverHealth, setServerHealth] = useState<AiHealthReport | null>(null);
  const [summary, setSummary] = useState<AccountSummary | null>(null);

  useEffect(() => {
    if (!serverUrl.trim()) {
      setServerHealth(null);
      return;
    }
    let active = true;
    const timer = window.setTimeout(() => {
      onTestServer(serverUrl)
        .then((res) => {
          if (active) setServerHealth(res);
        })
        .catch(() => {});
    }, 450);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [serverUrl, onTestServer]);

  useEffect(() => {
    if (!session) {
      setSummary(null);
      return;
    }
    let active = true;
    onLoadSummary().then((s) => {
      if (active && s) setSummary(s);
    });
    return () => {
      active = false;
    };
  }, [session, syncRev, onLoadSummary]);

  const handleAuthSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      if (mode === "register") {
        await onRegister(serverUrl, username, email, password, deviceName);
      } else {
        await onLogin(serverUrl, username, password, deviceName);
      }
      setPassword("");
    } finally {
      setBusy(false);
    }
  };

  const handleSync = async () => {
    setBusy(true);
    try {
      await onSyncNow();
      const s = await onLoadSummary();
      if (s) setSummary(s);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">用户中心与全端同步</h1>
          <p className="page-desc">
            自托管 NAS 与云端 SaaS 同源协议，一次登录即可在 Windows / macOS / Android / iOS / iPadOS 间实时漫游设置与词库偏好。
          </p>
        </div>
        {session && (
          <div className="page-actions">
            <button
              type="button"
              className="btn btn-primary"
              disabled={busy}
              onClick={handleSync}
            >
              <RefreshCw size={15} />
              {busy ? "同步中..." : "立即全端同步"}
            </button>
            <button
              type="button"
              className="btn"
              disabled={busy}
              onClick={onLogout}
            >
              <LogOut size={15} />
              退出登录
            </button>
            <button
              type="button"
              className="btn"
              style={{ color: "var(--danger, #dc2626)" }}
              disabled={busy}
              onClick={async () => {
                if (
                  !window.confirm(
                    "确认永久注销并删除此星语同步账号及云端所有配置与偏好吗？此操作不可撤销。"
                  )
                ) {
                  return;
                }
                setBusy(true);
                try {
                  await onDeleteAccount();
                } finally {
                  setBusy(false);
                }
              }}
            >
              注销账号
            </button>
          </div>
        )}
      </div>

      {/* Sync Server Status Card */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
            <Server size={18} style={{ color: "var(--accent)" }} />
            <div>
              <h2 className="card-title">同步服务器节点</h2>
              <p className="card-subtitle">
                同时支持官方云端 SaaS 与自托管私有同步节点，切换服务器地址即可无缝漫游。
              </p>
            </div>
          </div>

          {serverHealth && (
            <span
              className={`badge ${
                serverHealth.reachable ? "badge-ok" : "badge-danger"
              }`}
            >
              {serverHealth.reachable ? (
                <CheckCircle2 size={13} />
              ) : (
                <XCircle size={13} />
              )}
              {serverHealth.reachable
                ? `节点在线 · ${serverHealth.latency_ms} ms`
                : "节点未连通"}
            </span>
          )}
        </div>

        <div style={{ display: "flex", gap: 10, flexWrap: "wrap" }}>
          <input
            className="input"
            style={{ flex: "1 1 280px" }}
            value={serverUrl}
            onChange={(e) => setServerUrl(e.target.value)}
            placeholder={DEFAULT_SYNC_PLACEHOLDER}
          />
          <button
            type="button"
            className="btn"
            onClick={async () => {
              const res = await onTestServer(serverUrl);
              setServerHealth(res);
            }}
          >
            检测连通
          </button>
        </div>
      </section>

      {/* Signed-in Dashboard OR Auth Form */}
      {session ? (
        <>
          <section className="card">
            <div className="card-head">
              <div style={{ display: "flex", alignItems: "center", gap: 12 }}>
                <div
                  style={{
                    inlineSize: 44,
                    blockSize: 44,
                    borderRadius: 12,
                    background: "var(--accent-soft)",
                    color: "var(--accent)",
                    display: "grid",
                    placeItems: "center",
                    fontSize: 18,
                    fontWeight: 700,
                  }}
                >
                  {session.user.username.slice(0, 1).toUpperCase()}
                </div>
                <div>
                  <h2 className="card-title">{session.user.username}</h2>
                  <p className="card-subtitle">{session.user.email}</p>
                </div>
              </div>
              <span className="badge badge-ok">
                <Cloud size={13} /> 云端版本 Rev.{summary?.server_rev ?? syncRev}
              </span>
            </div>

            <div className="grid-3">
              <div
                style={{
                  padding: 13,
                  borderRadius: 11,
                  background: "var(--bg-surface-subtle)",
                  border: "1px solid var(--border-subtle)",
                }}
              >
                <div className="field-label">已绑定设备</div>
                <div style={{ fontSize: 22, fontWeight: 700, marginTop: 4 }}>
                  {summary?.devices.length ?? 1} 台
                </div>
              </div>
              <div
                style={{
                  padding: 13,
                  borderRadius: 11,
                  background: "var(--bg-surface-subtle)",
                  border: "1px solid var(--border-subtle)",
                }}
              >
                <div className="field-label">云端置顶 / 删词条数</div>
                <div style={{ fontSize: 22, fontWeight: 700, marginTop: 4 }}>
                  {summary?.active_pref_count ?? 0} 条
                </div>
              </div>
              <div
                style={{
                  padding: 13,
                  borderRadius: 11,
                  background: "var(--bg-surface-subtle)",
                  border: "1px solid var(--border-subtle)",
                }}
              >
                <div className="field-label">同步服务器</div>
                <div
                  style={{
                    fontSize: 13,
                    fontWeight: 600,
                    marginTop: 9,
                    fontFamily: "var(--font-mono)",
                  }}
                >
                  {session.server_url}
                </div>
              </div>
            </div>

            {summary && summary.devices.length > 0 && (
              <div style={{ marginTop: 18 }}>
                <div className="field-label" style={{ marginBottom: 8 }}>
                  账号下的同步设备
                </div>
                {summary.devices.map((d) => (
                  <div key={d.device_id} className="item-row">
                    <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
                      <span style={{ color: "var(--accent)" }}>
                        {platformIcon(d.platform)}
                      </span>
                      <div>
                        <div style={{ fontWeight: 600 }}>
                          {d.device_name}
                          {d.device_id === session.device_id && (
                            <span
                              className="badge badge-accent"
                              style={{ marginInlineStart: 8 }}
                            >
                              当前设备
                            </span>
                          )}
                        </div>
                        <div style={{ fontSize: 12, color: "var(--text-secondary)" }}>
                          {d.platform}
                        </div>
                      </div>
                    </div>
                    <span style={{ fontSize: 12, color: "var(--text-muted)" }}>
                      {d.last_sync_at ? `上次同步 ${d.last_sync_at}` : "已连接"}
                    </span>
                  </div>
                ))}
              </div>
            )}
          </section>
        </>
      ) : (
        <section className="card">
          <div className="card-head">
            <div>
              <h2 className="card-title">
                {mode === "login" ? "登录星语账号" : "注册新的星语账号"}
              </h2>
              <p className="card-subtitle">
                密码采用 Argon2id 强哈希保护，鉴权令牌仅驻留于本地 Rust 安全内核，不向前端脚本暴露。
              </p>
            </div>
            <div className="segmented" role="group" aria-label="登录或注册">
              <button
                type="button"
                className="seg-opt"
                aria-pressed={mode === "login"}
                onClick={() => setMode("login")}
              >
                登录
              </button>
              <button
                type="button"
                className="seg-opt"
                aria-pressed={mode === "register"}
                onClick={() => setMode("register")}
              >
                注册
              </button>
            </div>
          </div>

          <form className="stack" onSubmit={handleAuthSubmit}>
            <div className="grid-2">
              <label className="field">
                <span className="field-label">
                  {mode === "login" ? "用户名或邮箱" : "用户名"}
                </span>
                <input
                  className="input"
                  required
                  value={username}
                  onChange={(e) => setUsername(e.target.value)}
                  placeholder="请输入用户名"
                />
              </label>

              {mode === "register" ? (
                <label className="field">
                  <span className="field-label">邮箱</span>
                  <input
                    type="email"
                    className="input"
                    required
                    value={email}
                    onChange={(e) => setEmail(e.target.value)}
                    placeholder="name@example.com"
                  />
                </label>
              ) : (
                <label className="field">
                  <span className="field-label">本机设备名称</span>
                  <input
                    className="input"
                    value={deviceName}
                    onChange={(e) => setDeviceName(e.target.value)}
                    placeholder="我的电脑"
                  />
                </label>
              )}

              <label className="field">
                <span className="field-label">密码（至少 8 位）</span>
                <input
                  type="password"
                  className="input"
                  required
                  minLength={8}
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                  placeholder="••••••••"
                />
              </label>

              {mode === "register" && (
                <label className="field">
                  <span className="field-label">本机设备名称</span>
                  <input
                    className="input"
                    value={deviceName}
                    onChange={(e) => setDeviceName(e.target.value)}
                    placeholder="我的电脑"
                  />
                </label>
              )}
            </div>

            <div style={{ display: "flex", justifyContent: "flex-end" }}>
              <button
                type="submit"
                className="btn btn-primary"
                disabled={busy}
              >
                <UserPlus size={15} />
                {busy
                  ? "处理中..."
                  : mode === "login"
                  ? "登录并绑定此设备"
                  : "创建账号并登录"}
              </button>
            </div>
          </form>
        </section>
      )}

      {/* Sync Scope Toggles */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">同步范围策略</h2>
          </div>
        </div>
        <div className="switch-list">
          <SwitchRow
            title="同步方案、外观皮肤与快捷键配置"
            description="基于时间戳 LWW 合并，且本地私密 AI Token 不会泄露覆盖"
            checked={settings.sync.sync_settings}
            onChange={(v) => onPatchSync({ sync_settings: v })}
          />
          <SwitchRow
            title="同步置顶与删词 CRDT 偏好"
            description="带墓碑标记的无冲突合并，手机删词后电脑同样同步隐藏"
            checked={settings.sync.sync_prefs}
            onChange={(v) => onPatchSync({ sync_prefs: v })}
          />
          <SwitchRow
            title="同步个人常用词频快照（仅本人账号私有）"
            description="未登录时仅存本机；登录后仅按您本人账号 ID 私有隔离同步，绝不共享给其他用户"
            checked={settings.sync.sync_userdb}
            onChange={(v) => onPatchSync({ sync_userdb: v })}
          />
          <SwitchRow
            title="允许局域网自托管节点使用 HTTP 明文连接（高阶）"
            description="默认强制 HTTPS/TLS 加密；仅当您使用内网自托管 NAS（如 10.x / 192.168.x / .local）且未配 TLS 时显式开启"
            checked={Boolean(settings.sync.allow_lan_http)}
            onChange={(v) => onPatchSync({ allow_lan_http: v })}
          />
        </div>
      </section>
    </div>
  );
};
