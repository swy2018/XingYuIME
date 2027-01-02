#pragma once
#include <windows.h>
#include <d2d1_1.h>
#include <dwrite_3.h>
#include <dcomp.h>
#include <dxgi1_2.h>
#include <d3d11.h>
#include <wrl/client.h>
#include <array>
#include <functional>
#include <string>
#include <vector>

namespace xingyu::ui {

struct CandidateView {
    std::wstring text;
    std::wstring comment;
    std::string raw_text_utf8;
    bool is_ai = false;
    bool is_pinned = false;
    bool is_radical = false;
    bool is_native = true;
    bool is_ja_convert = false;
    int native_rank = 0;
    std::string prev_word_utf8;
    std::string next_word_utf8;
};

struct VisualTheme {
    D2D1_COLOR_F panel_bg = D2D1::ColorF(0xF8FBFF, 0.98f);
    D2D1_COLOR_F panel_bg2 = D2D1::ColorF(0xEEF5FF, 0.98f);
    D2D1_COLOR_F panel_border = D2D1::ColorF(0xD5E2F2, 1.0f);
    D2D1_COLOR_F divider_color = D2D1::ColorF(0xDCE6F4, 1.0f);
    D2D1_COLOR_F preedit_text = D2D1::ColorF(0x182233, 1.0f);
    D2D1_COLOR_F text_color = D2D1::ColorF(0x182233, 1.0f);
    D2D1_COLOR_F label_color = D2D1::ColorF(0x5B6E8C, 1.0f);
    D2D1_COLOR_F comment_color = D2D1::ColorF(0x64748B, 1.0f);
    D2D1_COLOR_F hilite_bg = D2D1::ColorF(0xEAF2FF, 1.0f);
    D2D1_COLOR_F hilite_border = D2D1::ColorF(0xBFD7FA, 1.0f);
    D2D1_COLOR_F hilite_text = D2D1::ColorF(0x0F3D8A, 1.0f);
    D2D1_COLOR_F hilite_label = D2D1::ColorF(0x2563EB, 1.0f);
    D2D1_COLOR_F accent_color = D2D1::ColorF(0x2563EB, 1.0f);
    D2D1_COLOR_F pill_bg = D2D1::ColorF(0xFFFFFF, 0.98f);
    D2D1_COLOR_F pill_border = D2D1::ColorF(0x93C5FD, 1.0f);
    D2D1_COLOR_F pill_hover_bg = D2D1::ColorF(0xE0F2FE, 1.0f);
};

struct RenderSettings {
    std::wstring font_family = L"Microsoft YaHei UI";
    float font_size = 13.5f;
    DWRITE_FONT_WEIGHT font_weight = DWRITE_FONT_WEIGHT_NORMAL;
    float font_contrast = 1.45f; // DirectWrite enhanced contrast so DengXian is crisp on light bg
    bool label_same_size = true;
    float label_spacing = 2.0f;
    float candidate_spacing = 14.0f;
    float corner_radius = 10.0f;
    float highlight_radius = 7.0f;
    float padding_x = 12.0f;
    float padding_y = 9.0f;
    float border_width = 1.0f;
    float panel_opacity = 0.98f;
    float shadow_strength = 0.16f;
    float gradient_angle = 135.0f;
    bool divider_visible = false;
    bool orientation_vertical = false;
    bool hover_toolbar_enabled = true;
    UINT hover_delay_ms = 140;
    bool show_comment_badges = false;
    bool ai_enabled = false;
    bool voice_base_enabled = true;
    bool voice_ai_enabled = false;
    std::string voice_default_track = "base"; // "base" | "ai"
    std::string fill_style = "solid";        // "solid" | "linear"
    std::string highlight_style = "bar";     // "bar" | "pill" | "underline" | "outline" | "block"
    std::string theme_name = "porcelain_slate_light";
    VisualTheme theme;
};

struct RenderState {
    uint32_t revision = 0;
    std::string schema_id = "wanxiang_pro";
    std::string raw_input;
    std::wstring preedit;
    std::wstring mode_badge = L"中";
    int highlighted_index = 0;
    bool is_composing = false;
    bool chaifen_active = false;
    bool ai_loading = false;
    std::wstring ai_status;
    std::vector<std::wstring> ja_clauses;
    int ja_active_clause = -1;
    std::vector<CandidateView> candidates;
};

struct VoiceInlineState {
    bool visible = false;
    bool listening = false;
    bool processing = false;
    bool is_error = false;
    bool both_tracks_enabled = false;
    std::string track = "base"; // "base" | "ai"
    std::wstring track_badge;
    std::wstring variant_badge;
    std::wstring status_text;
    std::wstring subtitle_text;
    std::wstring hotkey_hint;
    std::array<uint8_t, 12> bars{};
    uint64_t duration_ms = 0;
};

struct HoverActionEvent {
    std::string action; // "pin" | "clear_word" | "delete" | "up" | "down" | "reset"
    int candidate_index = 0;
    int native_rank = 0;
    uint32_t rendered_revision = 0;
    std::string schema_id;
    std::string raw_input;
    std::string word_utf8;
    std::string neighbor_utf8;
};

class CandidateWindow {
public:
    CandidateWindow() = default;
    ~CandidateWindow();

    bool Create(HINSTANCE hinst);
    void SetSettings(const RenderSettings& s);
    void UpdateState(const RenderState& state);
    void SetVoiceInline(const VoiceInlineState& voice);
    bool IsVoiceInlineVisible() const { return voice_inline_.visible; }
    void MoveNearCaret(const RECT& caret_rect);
    void Hide();
    void HideAll();
    bool IsVisible() const { return visible_; }
    HWND hwnd() const { return hwnd_; }

    std::function<void(int, uint32_t)> on_select_candidate;
    std::function<void(const HoverActionEvent&)> on_hover_action;
    std::function<void()> on_open_settings;
    std::function<void(int)> on_scroll_page;
    std::function<void()> on_render_failed;
    std::function<void()> on_voice_render_failed;
    std::function<void(const std::string&)> on_voice_start;
    std::function<void()> on_voice_cycle_track;
    std::function<void()> on_voice_cycle_variant;
    std::function<void()> on_voice_commit;
    std::function<void()> on_voice_cancel;

private:
    static LRESULT CALLBACK WndProc(HWND, UINT, WPARAM, LPARAM);
    LRESULT HandleMessage(UINT msg, WPARAM wp, LPARAM lp);

    bool InitDeviceResources();
    void ReleaseDeviceResources();
    void RebuildFonts();
    bool RebuildSwapChain(int w, int h);
    void ComputeLayout(int& out_w, int& out_h);
    bool Render();
    void HandleRenderFailure();
    Microsoft::WRL::ComPtr<IDWriteTextLayout> CreateStyledLayout(
        const std::wstring& text, IDWriteTextFormat* base_fmt, float max_w, float max_h) const;

    HWND hwnd_ = nullptr;
    HINSTANCE hinst_ = nullptr;
    UINT dpi_ = 96;
    UINT rendered_dpi_ = 0;
    RECT caret_rect_ = { 300, 300, 302, 324 };
    int win_w_ = 0;
    int win_h_ = 0;
    int cap_w_ = 0;
    int cap_h_ = 0;
    bool dcomp_dirty_ = false;
    bool visible_ = false;
    bool in_dpi_change_ = false;
    bool in_set_voice_inline_ = false;
    bool last_render_ok_ = true;
    bool render_failed_notified_ = false;
    bool has_twemoji_ = false;
    int last_pos_x_ = INT_MIN;
    int last_pos_y_ = INT_MIN;
    int last_pos_w_ = 0;
    int last_pos_h_ = 0;

    RenderSettings settings_;
    RenderState state_;
    VoiceInlineState voice_inline_;

    // Layout rects in DIPs
    std::vector<D2D1_RECT_F> cand_rects_;
    D2D1_RECT_F panel_rect_{};
    D2D1_RECT_F settings_btn_rect_{};
    D2D1_RECT_F mic_btn_rect_{};
    D2D1_RECT_F voice_track_btn_rect_{};
    D2D1_RECT_F voice_variant_btn_rect_{};
    D2D1_RECT_F voice_commit_btn_rect_{};
    D2D1_RECT_F voice_cancel_btn_rect_{};
    float divider_y_ = 0.0f;
    D2D1_RECT_F hover_pill_rect_{};
    struct PillBtn {
        std::string action;
        std::wstring label;
        D2D1_RECT_F rect;
    };
    std::vector<PillBtn> pill_buttons_;

    int hovered_cand_ = -1;
    int hover_toolbar_cand_ = -1;
    int hovered_pill_btn_ = -1;
    bool hovered_settings_btn_ = false;
    bool hovered_mic_btn_ = false;
    int hovered_voice_btn_ = 0; // 0=none, 1=track, 2=variant, 3=commit, 4=cancel
    bool tracking_mouse_ = false;
    int wheel_accum_ = 0;

    // W13: Pressed pointer identity captured on WM_LBUTTONDOWN and verified on WM_LBUTTONUP
    enum class PressKind {
        None,
        Candidate,
        Pill,
        SettingsBtn,
        MicBtn,
        VoiceTrackBtn,
        VoiceVariantBtn,
        VoiceCommitBtn,
        VoiceCancelBtn
    };
    PressKind press_kind_ = PressKind::None;
    int press_cand_idx_ = -1;
    int press_native_rank_ = 0;
    uint32_t press_rev_ = 0;
    std::string press_action_;
    std::string press_schema_id_;
    std::string press_raw_input_;
    std::string press_word_utf8_;
    std::string press_neighbor_utf8_;

    static constexpr UINT_PTR kHoverTimerId = 101;
    static constexpr UINT_PTR kHidePillTimerId = 102;

    // Direct3D / Direct2D / DirectWrite / DirectComposition
    Microsoft::WRL::ComPtr<ID3D11Device> d3d_dev_;
    Microsoft::WRL::ComPtr<IDXGIDevice> dxgi_dev_;
    Microsoft::WRL::ComPtr<ID2D1Factory1> d2d_factory_;
    Microsoft::WRL::ComPtr<ID2D1Device> d2d_dev_;
    Microsoft::WRL::ComPtr<ID2D1DeviceContext> d2d_ctx_;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> brush_;
    Microsoft::WRL::ComPtr<IDXGISwapChain1> swap_chain_;
    Microsoft::WRL::ComPtr<IDCompositionDevice> dcomp_dev_;
    Microsoft::WRL::ComPtr<IDCompositionTarget> dcomp_target_;
    Microsoft::WRL::ComPtr<IDCompositionVisual> dcomp_visual_;
    Microsoft::WRL::ComPtr<IDWriteFactory3> dwrite_;
    Microsoft::WRL::ComPtr<IDWriteFontCollection1> font_collection_;
    Microsoft::WRL::ComPtr<IDWriteRenderingParams> render_params_;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> fmt_text_;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> fmt_emoji_;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> fmt_flag_;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> fmt_label_;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> fmt_comment_;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> fmt_pill_;

    // Cached DirectWrite layouts populated once in ComputeLayout() and reused in Render()
    struct CachedCandLayout {
        Microsoft::WRL::ComPtr<IDWriteTextLayout> label;
        float label_w = 0.0f;
        Microsoft::WRL::ComPtr<IDWriteTextLayout> text;
        float text_w = 0.0f;
        Microsoft::WRL::ComPtr<IDWriteTextLayout> comment;
    };
    struct CachedLabelLayout {
        Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
        float width = 0.0f;
        float height = 0.0f;
    };
    std::array<CachedLabelLayout, 9> label_cache_;
    Microsoft::WRL::ComPtr<IDWriteTextLayout> preedit_layout_;
    std::vector<CachedCandLayout> cand_layouts_;
};

} // namespace xingyu::ui
