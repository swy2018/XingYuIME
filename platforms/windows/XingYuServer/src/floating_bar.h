#pragma once
#include "candidate_window.h"
#include <windows.h>
#include <d2d1_1.h>
#include <dwrite_3.h>
#include <dcomp.h>
#include <dxgi1_2.h>
#include <d3d11.h>
#include <wrl/client.h>
#include <functional>
#include <string>
#include <vector>

namespace xingyu::ui {

struct FloatingBarConfig {
    bool show_floating_bar = false;
    bool auto_hide_edge = false;
    bool show_cn_en_btn = true;
    bool show_trad_ja_btn = true;
    bool show_punct_btn = true;
    bool show_shape_btn = true;
    bool show_ai_badge_btn = true;
    bool show_voice_btn = true;
    bool show_symbol_btn = true;
    bool show_settings_btn = true;
};

struct FloatingBarStatus {
    bool is_ascii = false;
    bool is_traditional = false;
    bool is_ja = false;
    bool is_ascii_punct = false;
    bool is_full_shape = false;
    bool ai_loading = false;
    bool voice_listening = false;

    bool operator==(const FloatingBarStatus& o) const {
        return is_ascii == o.is_ascii &&
               is_traditional == o.is_traditional &&
               is_ja == o.is_ja &&
               is_ascii_punct == o.is_ascii_punct &&
               is_full_shape == o.is_full_shape &&
               ai_loading == o.ai_loading &&
               voice_listening == o.voice_listening;
    }
    bool operator!=(const FloatingBarStatus& o) const { return !(*this == o); }
};

class FloatingBarWindow {
public:
    FloatingBarWindow() = default;
    ~FloatingBarWindow();

    bool Create(HINSTANCE hinst);
    void ApplyStyle(const FloatingBarConfig& cfg, const VisualTheme& theme, float opacity);
    void UpdateStatus(const FloatingBarStatus& st);
    void SetSuppressed(bool suppressed);
    HWND hwnd() const { return hwnd_; }

    // action: "toggle_cn_en" | "cycle_lang" | "toggle_punct" | "toggle_shape" | "ai" | "accent" | "settings" | "hide_bar"
    std::function<void(const std::string&)> on_action;

private:
    static LRESULT CALLBACK WndProc(HWND, UINT, WPARAM, LPARAM);
    LRESULT HandleMessage(UINT msg, WPARAM wp, LPARAM lp);

    bool InitDeviceResources();
    void ReleaseDeviceResources();
    bool RebuildSwapChain(int w, int h);
    void ComputeLayout(int& out_w, int& out_h);
    bool Render();
    void HideAndScheduleRecovery();
    void RenderOrRecover();
    void RefreshVisibility();
    void SnapAndClampPosition(bool force_pos = false);

    HWND hwnd_ = nullptr;
    HINSTANCE hinst_ = nullptr;
    bool ready_ = false;
    bool visible_ = false;
    bool status_initialized_ = false;
    bool in_dpi_change_ = false;
    UINT dpi_ = 96;
    int win_w_ = 0;
    int win_h_ = 0;
    int pos_x_ = 0;
    int pos_y_ = 0;
    int last_draw_x_ = INT_MIN;
    int last_draw_y_ = INT_MIN;
    int last_swp_w_ = 0;
    int last_swp_h_ = 0;
    bool has_pos_ = false;
    bool suppressed_ = true;
    bool dragging_ = false;
    bool dragged_moved_ = false;
    int pressed_btn_ = -1;
    POINT drag_start_screen_{};
    POINT drag_start_win_{};

    FloatingBarConfig cfg_;
    FloatingBarStatus status_;
    VisualTheme theme_;
    float opacity_ = 0.96f;

    struct BarBtn {
        std::string id;
        std::wstring label;
        bool accent = false;
        D2D1_RECT_F rect{};
    };
    std::vector<BarBtn> buttons_;
    D2D1_RECT_F pill_rect_{};
    int hovered_btn_ = -1;
    bool tracking_mouse_ = false;
    bool edge_tucked_ = false;
    bool recover_armed_ = false;
    int recover_attempts_ = 0;
    static constexpr UINT_PTR kEdgeHideTimerId = 201;
    static constexpr UINT_PTR kRecoverTimerId = 202;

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
    Microsoft::WRL::ComPtr<IDWriteTextFormat> fmt_btn_;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> fmt_brand_;
};

} // namespace xingyu::ui
