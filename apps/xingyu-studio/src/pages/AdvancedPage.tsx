import React, { useState } from "react";
import { RotateCcw, ShieldCheck } from "lucide-react";
import { SwitchRow } from "../components/SwitchRow";
import type { AdvancedSettings, InputSettings, XingYuSettings } from "../types";

interface AdvancedPageProps {
  settings: XingYuSettings;
  onPatchInput: (patch: Partial<InputSettings>) => void;
  onPatchAdvanced: (patch: Partial<AdvancedSettings>) => void;
  onResetDefaults: () => Promise<void>;
}

export const AdvancedPage: React.FC<AdvancedPageProps> = ({
  settings,
  onPatchInput,
  onPatchAdvanced,
  onResetDefaults,
}) => {
  const inp = settings.input;
  const adv = settings.advanced;
  const [confirmingReset, setConfirmingReset] = useState(false);

  const handleReset = async () => {
    if (!confirmingReset) {
      setConfirmingReset(true);
      window.setTimeout(() => setConfirmingReset(false), 4000);
      return;
    }
    setConfirmingReset(false);
    await onResetDefaults();
  };

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">高级设置</h1>
          <p className="page-desc">
            自由配置符号策略、效率扩展与系统启动项，永久坚持纯净无广告、无弹窗体验。
          </p>
        </div>
      </div>

      {/* 1. Emoji、国旗与颜文字策略 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">Emoji、国旗与颜文字</h2>
          </div>
        </div>
        <div className="switch-list">
          <SwitchRow
            title="候选中直接显示 Emoji 与各国国旗"
            description="输入相关词汇时在候选中原生呈现彩色 Emoji 与旗帜符号"
            checked={inp.emoji_enabled}
            onChange={(v) => onPatchInput({ emoji_enabled: v })}
          />
          <SwitchRow
            title="颜文字仅在按快捷键时呼出"
            description="日常打字绝不弹出颜文字占候选位，按 Ctrl+Shift+E 才呼出"
            checked={inp.kaomoji_shortcut_only}
            onChange={(v) => onPatchInput({ kaomoji_shortcut_only: v })}
          />
          <SwitchRow
            title="永久禁用图片表情包与任何弹窗推荐"
            description="星语纯净承诺：零广告、零弹窗新闻、零云端热搜打扰"
            checked={adv.block_image_stickers}
            onChange={(v) => onPatchAdvanced({ block_image_stickers: v })}
          />
        </div>
      </section>

      {/* 2. 效率辅助与系统集成 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">效率扩展与系统启动</h2>
          </div>
        </div>
        <div className="switch-list">
          <SwitchRow
            title="开机自动启动星语服务"
            description="后台静默驻留，内存占用极低，确保开机即打字流畅"
            checked={adv.start_on_boot}
            onChange={(v) => onPatchAdvanced({ start_on_boot: v })}
          />
          <SwitchRow
            title="剪贴板快捷上屏助手"
            description="支持快捷调用剪贴板常用片段，提升高频文本复用效率"
            checked={adv.clipboard_quick_paste}
            onChange={(v) => onPatchAdvanced({ clipboard_quick_paste: v })}
          />
          <SwitchRow
            title="本机私有打字字数与速度统计"
            description="仅保存在你本机数据库，绝不向任何第三方遥测上报"
            checked={adv.local_typing_stats}
            onChange={(v) => onPatchAdvanced({ local_typing_stats: v })}
          />
        </div>
      </section>

      {/* 3. 纯净承诺与恢复默认 */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <ShieldCheck size={17} style={{ color: "var(--ok)" }} />
            <div>
              <h2 className="card-title">配置重置</h2>
              <p className="card-subtitle">
                恢复全部输入、外观与按键选项为星语默认推荐值（保留你的同步服务器地址与 AI 接口配置）。
              </p>
            </div>
          </div>
          <button
            type="button"
            className={`btn ${confirmingReset ? "btn-danger" : ""}`}
            onClick={handleReset}
          >
            <RotateCcw size={15} />
            {confirmingReset ? "再次点击确认恢复默认" : "恢复默认设置"}
          </button>
        </div>
      </section>
    </div>
  );
};
