import React, { useState } from "react";
import { Activity, CheckCircle2, Sparkles, XCircle } from "lucide-react";
import { SwitchRow } from "../components/SwitchRow";
import type { AiHealthReport, AiSettings, XingYuSettings } from "../types";

interface AiPageProps {
  settings: XingYuSettings;
  onPatchAi: (patch: Partial<AiSettings>) => void;
  onTestAi: (endpoint: string, token: string) => Promise<AiHealthReport>;
}

export const AiPage: React.FC<AiPageProps> = ({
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
          <h1 className="page-title">AI 混输引擎</h1>
          <p className="page-desc">
            星语专属超能力：全程不切输入法，一句中英日混写（如「我明天在ゼミ有个presentation要做」）按 Tab 毫秒级精准转换。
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

      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <Sparkles size={17} style={{ color: "var(--accent)" }} />
            <div>
              <h2 className="card-title">中英日 AI 混输网关</h2>
              <p className="card-subtitle">
                支持连接兼容星语转换协议（POST /v1/convert）的本机或私有 NAS 推理网关（如本地 Ollama / UnimeType 3.0 2B 网关），全异步非阻塞请求，打字绝不卡顿。
              </p>
            </div>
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
            description="平时正常中文打字零触发、零延迟；遇到中英日混写长句时按 Tab 一键改写"
            checked={ai.enabled}
            onChange={(v) => onPatchAi({ enabled: v })}
          />
        </div>

        <div className="grid-2">
          <label className="field">
            <span className="field-label">星语转换网关地址（POST JSON raw_code → text）</span>
            <input
              className="input"
              placeholder="http://127.0.0.1:18790/v1/convert"
              value={ai.endpoint_url}
              onChange={(e) => onPatchAi({ endpoint_url: e.target.value })}
            />
          </label>

          <label className="field">
            <span className="field-label">访问令牌 (Bearer Token，仅存本地绝不同步)</span>
            <input
              type="password"
              className="input"
              placeholder="留空则不发送鉴权头（公网地址携带令牌强制 HTTPS）"
              value={ai.api_token}
              onChange={(e) => onPatchAi({ api_token: e.target.value })}
            />
          </label>

          <label className="field">
            <span className="field-label">触发策略</span>
            <select
              className="select"
              value="on_demand_tab"
              onChange={(e) => onPatchAi({ trigger_mode: e.target.value })}
            >
              <option value="on_demand_tab">按需 Tab / ✨AI 显式触发（零后台打扰）</option>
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
    </div>
  );
};
