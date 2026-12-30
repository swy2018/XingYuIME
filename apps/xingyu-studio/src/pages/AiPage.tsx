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
                兼容星语转换协议（POST /v1/convert）、OpenAI（/v1/chat/completions）与本地 Ollama（/api/generate、/api/chat），一次返回 3–5 个 N-best 候选并自动脱敏密钥/手机号/身份证号，全异步非阻塞请求。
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
          <SwitchRow
            title="显式触发时附带本机最近上屏上下文（可选）"
            description="默认关闭；开启后仅在您手动按 Tab 触发 AI 改写时附带最多 32 字本机已上屏前文，并经本地脱敏过滤器清洗"
            checked={Boolean(ai.send_context)}
            onChange={(v) => onPatchAi({ send_context: v })}
          />
        </div>

        <div className="grid-2">
          <label className="field">
            <span className="field-label">推理接口地址（星语 /v1/convert · OpenAI · Ollama）</span>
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
            <span className="field-label">模型名称（OpenAI / Ollama 接口必填，星语网关可留空）</span>
            <input
              className="input"
              placeholder="如 qwen3:4b / gpt-4o-mini（星语网关可留空）"
              value={ai.model_name ?? ""}
              onChange={(e) => onPatchAi({ model_name: e.target.value })}
            />
          </label>

          <label className="field">
            <span className="field-label">触发策略</span>
            <select
              className="select"
              value="on_demand_tab"
              onChange={(e) => onPatchAi({ trigger_mode: e.target.value })}
            >
              <option value="on_demand_tab">按需 Tab / AI 显式触发（零后台打扰）</option>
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
