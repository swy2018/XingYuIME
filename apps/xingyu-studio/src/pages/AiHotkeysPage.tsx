import React, { useState } from "react";
import { Activity, CheckCircle2, Sparkles, XCircle } from "lucide-react";
import { SwitchRow } from "../components/SwitchRow";
import type { AiHealthReport, AiSettings, XingYuSettings } from "../types";

interface AiHotkeysPageProps {
  settings: XingYuSettings;
  onPatchAi: (patch: Partial<AiSettings>) => void;
  onTestAi: (endpoint: string, token: string) => Promise<AiHealthReport>;
}

const SHORTCUTS = [
  { key: "Tab", title: "触发中英日 AI 混输改写", note: "按需触发，平时零干扰" },
  { key: "Ctrl + Shift + F", title: "切换台湾繁体中文", note: "完整正体词库 + 台湾习惯用语" },
  { key: "Ctrl + Shift + J", title: "切换完整日语输入模式", note: "独立罗马音/假名/汉字引擎" },
  { key: "Ctrl + Shift + '", title: "呼出戴帽字母面板", note: "é / ü / ñ / ç / ō 等拉丁变音符号" },
  { key: "Ctrl + Shift + E", title: "呼出颜文字面板", note: "日常打字隐藏，按快捷键随时呼出" },
  { key: "Ctrl + C", title: "临时展开/收起小鹤拆字提示", note: "默认关闭，不拉长输入框" },
  { key: "[  /  ]", title: "以词定字（取首字 / 取末字）", note: "bwjk → [ 得「北」、] 得「京」" },
  { key: "F2", title: "键盘候选词管理菜单", note: "纯键盘置顶 / 删词 / 调序 / 还原" },
];

export const AiHotkeysPage: React.FC<AiHotkeysPageProps> = ({
  settings,
  onPatchAi,
  onTestAi,
}) => {
  const ai = settings.ai;
  const [testing, setTesting] = useState(false);
  const [report, setReport] = useState<AiHealthReport | null>(null);

  const runHealthTest = async () => {
    setTesting(true);
    try {
      const res = await onTestAi(ai.endpoint_url, ai.api_token);
      setReport(res);
    } finally {
      setTesting(false);
    }
  };

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">AI 混输与快捷键</h1>
          <p className="page-desc">
            对接局域网 NAS / 本机异步中英日混输网关，支持全异步防卡顿与新击键毫秒级取消。
          </p>
        </div>
        <div className="page-actions">
          <button
            type="button"
            className="btn btn-primary"
            disabled={testing}
            onClick={runHealthTest}
          >
            <Activity size={15} />
            {testing ? "测速中..." : "AI 网关实时测速"}
          </button>
        </div>
      </div>

      {/* AI Mixed Input Settings */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">中英日 AI 混输网关</h2>
            <p className="card-subtitle">
              推荐连接到自托管 NAS、本机 Ollama 或 OpenAI 兼容推理服务（例如 http://127.0.0.1:18790/v1/convert），五端共用。
            </p>
          </div>
          {report && (
            <span
              className={`badge ${report.reachable ? "badge-ok" : "badge-danger"}`}
            >
              {report.reachable ? (
                <CheckCircle2 size={13} />
              ) : (
                <XCircle size={13} />
              )}
              {report.detail}
            </span>
          )}
        </div>

        <div className="switch-list" style={{ marginBottom: 14 }}>
          <SwitchRow
            title="启用 AI 混输能力"
            description="平时普通中文打字不触发请求；遇到中英日混写长句时按 Tab 一键转换"
            checked={ai.enabled}
            onChange={(v) => onPatchAi({ enabled: v })}
          />
        </div>

        <div className="grid-2">
          <label className="field">
            <span className="field-label">推理网关地址</span>
            <input
              className="input"
              placeholder="http://127.0.0.1:18790/v1/convert"
              value={ai.endpoint_url}
              onChange={(e) => onPatchAi({ endpoint_url: e.target.value })}
            />
          </label>

          <label className="field">
            <span className="field-label">访问令牌 (Bearer Token，仅保存在本地)</span>
            <input
              type="password"
              className="input"
              placeholder="留空则不发送鉴权头"
              value={ai.api_token}
              onChange={(e) => onPatchAi({ api_token: e.target.value })}
            />
          </label>

          <label className="field">
            <span className="field-label">触发策略</span>
            <select
              className="select"
              value={ai.trigger_mode}
              onChange={(e) => onPatchAi({ trigger_mode: e.target.value })}
            >
              <option value="on_demand_tab">按需 Tab 触发（推荐 · 零打扰）</option>
              <option value="hybrid">混合模式（Tab + 长混写句自动提示）</option>
            </select>
          </label>

          <label className="field">
            <span className="field-label">请求超时上限 (ms)</span>
            <input
              type="number"
              className="input"
              min={1500}
              max={20000}
              step={500}
              value={ai.timeout_ms}
              onChange={(e) =>
                onPatchAi({ timeout_ms: Number(e.target.value) || 8000 })
              }
            />
          </label>
        </div>
      </section>

      {/* Shortcut Reference Map */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">核心快捷键一览</h2>
            <p className="card-subtitle">
              无需切换系统输入法，全程在星语内部完成繁简、日语、戴帽字母与 AI 混输切换。
            </p>
          </div>
          <span className="badge badge-muted">
            <Sparkles size={12} /> 全端一致键位
          </span>
        </div>

        <div className="grid-2">
          {SHORTCUTS.map((sc) => (
            <div
              key={sc.key}
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 12,
                padding: "11px 13px",
                borderRadius: 11,
                border: "1px solid var(--border-subtle)",
                background: "var(--bg-surface-subtle)",
              }}
            >
              <div>
                <div style={{ fontSize: 13.5, fontWeight: 600 }}>{sc.title}</div>
                <div style={{ fontSize: 12, color: "var(--text-secondary)" }}>
                  {sc.note}
                </div>
              </div>
              <kbd className="kbd">{sc.key}</kbd>
            </div>
          ))}
        </div>
      </section>
    </div>
  );
};
