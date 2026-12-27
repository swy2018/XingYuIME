import React from "react";
import { Cpu, Globe, ShieldCheck, Smartphone, Terminal } from "lucide-react";

interface EcosystemPageProps {
  platform: string;
  dataDir: string;
  deviceId: string;
  serverRunning: boolean;
}

const PLATFORMS = [
  {
    name: "Windows 11 / 10",
    stack: "C++20 COM TSF (28 KB) + Direct2D 候选窗 (98 KB) + Tauri 2 Studio",
    status: "Phase 1 已编通",
    ready: true,
  },
  {
    name: "云端与私有同步服务",
    stack: "Rust Axum + SQLite WAL + Argon2id + JWT（支持官方云端 SaaS 与 Docker 私有部署）",
    status: "协议就绪",
    ready: true,
  },
  {
    name: "Android",
    stack: "libxingyu_ffi.so (arm64) + Kotlin InputMethodService + Tauri 2 Mobile",
    status: "Phase 2 架构就绪",
    ready: false,
  },
  {
    name: "macOS",
    stack: "XingYuCore.xcframework + Swift IMKInputController + Tauri 2 macOS",
    status: "Phase 3 架构就绪",
    ready: false,
  },
  {
    name: "iOS / iPadOS",
    stack: "XingYuCore.xcframework + UIInputViewController + Tauri 2 iOS",
    status: "Phase 3 架构就绪",
    ready: false,
  },
];

export const EcosystemPage: React.FC<EcosystemPageProps> = ({
  platform,
  dataDir,
  deviceId,
  serverRunning,
}) => {
  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">五端架构与闭源合规</h1>
          <p className="page-desc">
            一套 Rust 核心驱动全平台，一套 Tauri 2 高质感设置与用户中心覆盖桌面与移动端。
          </p>
        </div>
      </div>

      {/* Platform Matrix */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <Globe size={17} style={{ color: "var(--accent)" }} />
            <h2 className="card-title">全平台矩阵</h2>
          </div>
          <span className="badge badge-accent">共享 xingyu-core</span>
        </div>

        <div>
          {PLATFORMS.map((p) => (
            <div key={p.name} className="item-row">
              <div>
                <div style={{ fontWeight: 650 }}>{p.name}</div>
                <div style={{ fontSize: 12.5, color: "var(--text-secondary)" }}>
                  {p.stack}
                </div>
              </div>
              <span className={`badge ${p.ready ? "badge-ok" : "badge-muted"}`}>
                {p.status}
              </span>
            </div>
          ))}
        </div>
      </section>

      {/* Clean-Room License Compliance */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <ShieldCheck size={17} style={{ color: "var(--ok)" }} />
            <h2 className="card-title">100% 净室闭源路线 A 合规声明</h2>
          </div>
          <span className="badge badge-ok">零 GPL 传染</span>
        </div>

        <div className="grid-2">
          <div
            style={{
              padding: 14,
              borderRadius: 11,
              background: "var(--bg-surface-subtle)",
              border: "1px solid var(--border-subtle)",
            }}
          >
            <div style={{ display: "flex", alignItems: "center", gap: 7, fontWeight: 650 }}>
              <Cpu size={15} style={{ color: "var(--accent)" }} />
              完全原创自研部分（闭源专有）
            </div>
            <p style={{ fontSize: 12.5, color: "var(--text-secondary)", marginTop: 6 }}>
              XingYuTSF.dll、XingYuServer.exe（Direct2D/DirectWrite）、xingyu-core（CRDT / AI / 同步引擎）、xingyu-sync-server 与本跨端 XingYu Studio 均为零拷贝原创代码。
            </p>
          </div>
          <div
            style={{
              padding: 14,
              borderRadius: 11,
              background: "var(--bg-surface-subtle)",
              border: "1px solid var(--border-subtle)",
            }}
          >
            <div style={{ display: "flex", alignItems: "center", gap: 7, fontWeight: 650 }}>
              <Smartphone size={15} style={{ color: "var(--accent)" }} />
              宽松许可第三方组件（保留署名）
            </div>
            <p style={{ fontSize: 12.5, color: "var(--text-secondary)", marginTop: 6 }}>
              严格遵循各宽松许可第三方组件协议（BSD-3-Clause / CC-BY-4.0 / MIT / Apache-2.0），未包含任何 GPL / AGPL 传染性源码。
            </p>
          </div>
        </div>
      </section>

      {/* Local Diagnostics */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <Terminal size={17} style={{ color: "var(--text-secondary)" }} />
            <h2 className="card-title">本机运行环境</h2>
          </div>
        </div>
        <div className="item-row">
          <span style={{ color: "var(--text-secondary)" }}>当前运行平台</span>
          <span className="code-chip">{platform}</span>
        </div>
        <div className="item-row">
          <span style={{ color: "var(--text-secondary)" }}>Windows 悬浮窗服务 (Named Pipe)</span>
          <span className={`badge ${serverRunning ? "badge-ok" : "badge-muted"}`}>
            {serverRunning ? "正在运行" : "待机（按需启动或体验演示）"}
          </span>
        </div>
        <div className="item-row">
          <span style={{ color: "var(--text-secondary)" }}>设备唯一标识</span>
          <span className="code-chip">{deviceId}</span>
        </div>
        <div className="item-row">
          <span style={{ color: "var(--text-secondary)" }}>本地配置目录</span>
          <span className="code-chip">{dataDir}</span>
        </div>
      </section>
    </div>
  );
};
