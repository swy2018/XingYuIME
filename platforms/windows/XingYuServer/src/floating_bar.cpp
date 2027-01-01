#include "floating_bar.h"
#include <windowsx.h>
#include <algorithm>
#include <cmath>

using Microsoft::WRL::ComPtr;

namespace xingyu::ui {

namespace {
constexpr const wchar_t* kBarClass = L"XingYuFloatingBarV1";
constexpr float kBarOuterPad = 6.0f;
constexpr float kBarHeight = 36.0f;

D2D1_COLOR_F ScaleAlpha(D2D1_COLOR_F c, float a) {
    c.a = std::clamp(c.a * a, 0.0f, 1.0f);
    return c;
}

bool PtInF(const D2D1_RECT_F& r, float x, float y) {
    return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
}
} // namespace

FloatingBarWindow::~FloatingBarWindow() {
    if (hwnd_) {
        DestroyWindow(hwnd_);
        hwnd_ = nullptr;
    }
}

bool FloatingBarWindow::Create(HINSTANCE hinst) {
    hinst_ = hinst;
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = WndProc;
    wc.hInstance = hinst;
    wc.hCursor = LoadCursor(nullptr, IDC_ARROW);
    wc.lpszClassName = kBarClass;
    RegisterClassExW(&wc);

    hwnd_ = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
        kBarClass, L"XingYu Status Bar",
        WS_POPUP,
        0, 0, 120, 48,
        nullptr, nullptr, hinst, this);
    if (!hwnd_) return false;

    dpi_ = GetDpiForWindow(hwnd_);
    if (dpi_ == 0) dpi_ = 96;
    ready_ = InitDeviceResources();
    if (!ready_) {
        ShowWindow(hwnd_, SW_HIDE);
    }
    return ready_;
}

void FloatingBarWindow::ReleaseDeviceResources() {
    if (d2d_ctx_) d2d_ctx_->SetTarget(nullptr);
    brush_.Reset();
    swap_chain_.Reset();
    dcomp_visual_.Reset();
    dcomp_target_.Reset();
    dcomp_dev_.Reset();
    d2d_ctx_.Reset();
    d2d_dev_.Reset();
    d2d_factory_.Reset();
    dxgi_dev_.Reset();
    d3d_dev_.Reset();
    win_w_ = 0;
    win_h_ = 0;
    last_draw_x_ = INT_MIN;
    last_draw_y_ = INT_MIN;
    last_swp_w_ = 0;
    last_swp_h_ = 0;
    ready_ = false;
}

bool FloatingBarWindow::InitDeviceResources() {
    // W09: Roll back all COM resources cleanly on any partial initialization failure!
    ReleaseDeviceResources();
    UINT flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    D3D_FEATURE_LEVEL levels[] = { D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0 };
    if (FAILED(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, flags, levels, ARRAYSIZE(levels), D3D11_SDK_VERSION, &d3d_dev_, nullptr, nullptr))) {
        if (FAILED(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_WARP, nullptr, flags, levels, ARRAYSIZE(levels), D3D11_SDK_VERSION, &d3d_dev_, nullptr, nullptr))) {
            ReleaseDeviceResources();
            return false;
        }
    }
    if (FAILED(d3d_dev_.As(&dxgi_dev_)) ||
        FAILED(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, __uuidof(ID2D1Factory1), &d2d_factory_)) ||
        FAILED(d2d_factory_->CreateDevice(dxgi_dev_.Get(), &d2d_dev_)) ||
        FAILED(d2d_dev_->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, &d2d_ctx_)) ||
        FAILED(DCompositionCreateDevice(dxgi_dev_.Get(), __uuidof(IDCompositionDevice), &dcomp_dev_)) ||
        FAILED(dcomp_dev_->CreateTargetForHwnd(hwnd_, TRUE, &dcomp_target_)) ||
        FAILED(dcomp_dev_->CreateVisual(&dcomp_visual_)) ||
        FAILED(dcomp_target_->SetRoot(dcomp_visual_.Get()))) {
        ReleaseDeviceResources();
        return false;
    }
    if (!dwrite_) {
        if (FAILED(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory3),
                reinterpret_cast<IUnknown**>(dwrite_.ReleaseAndGetAddressOf())))) {
            ReleaseDeviceResources();
            return false;
        }
    }

    d2d_ctx_->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
    dwrite_->CreateTextFormat(L"Microsoft YaHei UI", nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 13.0f, L"zh-CN", &fmt_btn_);
    if (fmt_btn_) {
        fmt_btn_->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        fmt_btn_->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        fmt_btn_->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    }
    dwrite_->CreateTextFormat(L"Segoe UI Symbol", nullptr, DWRITE_FONT_WEIGHT_BOLD,
        DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 13.5f, L"en-US", &fmt_brand_);
    if (fmt_brand_) {
        fmt_brand_->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        fmt_brand_->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    }
    ready_ = true;
    return true;
}

bool FloatingBarWindow::RebuildSwapChain(int w, int h) {
    if (!ready_ || !dxgi_dev_ || !d2d_ctx_ || !dcomp_visual_ || !dcomp_dev_ || w <= 0 || h <= 0) return false;
    if (d3d_dev_ && d3d_dev_->GetDeviceRemovedReason() != S_OK) {
        ReleaseDeviceResources();
        return false;
    }
    if (swap_chain_ && win_w_ == w && win_h_ == h) {
        d2d_ctx_->SetDpi(static_cast<float>(dpi_), static_cast<float>(dpi_));
        return true;
    }

    d2d_ctx_->SetTarget(nullptr);
    swap_chain_.Reset();

    ComPtr<IDXGIAdapter> adapter;
    ComPtr<IDXGIFactory2> factory;
    if (FAILED(dxgi_dev_->GetAdapter(&adapter)) ||
        FAILED(adapter->GetParent(__uuidof(IDXGIFactory2), &factory))) {
        ReleaseDeviceResources();
        return false;
    }

    DXGI_SWAP_CHAIN_DESC1 desc{};
    desc.Width = static_cast<UINT>(w);
    desc.Height = static_cast<UINT>(h);
    desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    desc.SampleDesc.Count = 1;
    desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    desc.BufferCount = 2;
    desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
    desc.AlphaMode = DXGI_ALPHA_MODE_PREMULTIPLIED;

    if (FAILED(factory->CreateSwapChainForComposition(dxgi_dev_.Get(), &desc, nullptr, &swap_chain_))) {
        ReleaseDeviceResources();
        return false;
    }
    ComPtr<IDXGISurface> surface;
    if (FAILED(swap_chain_->GetBuffer(0, __uuidof(IDXGISurface), &surface))) {
        ReleaseDeviceResources();
        return false;
    }

    D2D1_BITMAP_PROPERTIES1 bp = D2D1::BitmapProperties1(
        D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
        static_cast<float>(dpi_), static_cast<float>(dpi_));
    ComPtr<ID2D1Bitmap1> bmp;
    if (FAILED(d2d_ctx_->CreateBitmapFromDxgiSurface(surface.Get(), &bp, &bmp))) {
        ReleaseDeviceResources();
        return false;
    }
    d2d_ctx_->SetTarget(bmp.Get());
    d2d_ctx_->SetDpi(static_cast<float>(dpi_), static_cast<float>(dpi_));

    if (FAILED(dcomp_visual_->SetContent(swap_chain_.Get())) || FAILED(dcomp_dev_->Commit())) {
        ReleaseDeviceResources();
        return false;
    }
    win_w_ = w;
    win_h_ = h;
    return true;
}

void FloatingBarWindow::ComputeLayout(int& out_w, int& out_h) {
    buttons_.clear();
    float x = kBarOuterPad + 28.0f; // left brand emblem / drag grip
    const float btn_top = kBarOuterPad + 4.0f;
    const float btn_bot = kBarOuterPad + kBarHeight - 4.0f;

    auto add_btn = [&](const char* id, const std::wstring& label, float w, bool accent) {
        buttons_.push_back({ id, label, accent, D2D1::RectF(x, btn_top, x + w, btn_bot) });
        x += w + 4.0f;
    };

    if (cfg_.show_cn_en_btn) {
        add_btn("toggle_cn_en", status_.is_ascii ? L"英" : L"中", 28.0f, true);
    }
    if (cfg_.show_trad_ja_btn) {
        std::wstring lbl = status_.is_ja ? L"あ" : (status_.is_traditional ? L"繁" : L"简");
        add_btn("cycle_lang", lbl, 28.0f, status_.is_ja || status_.is_traditional);
    }
    if (cfg_.show_punct_btn) {
        add_btn("toggle_punct", status_.is_ascii_punct ? L".," : L"。，", 30.0f, false);
    }
    if (cfg_.show_shape_btn) {
        add_btn("toggle_shape", status_.is_full_shape ? L"全" : L"半", 28.0f, status_.is_full_shape);
    }
    if (cfg_.show_ai_badge_btn) {
        add_btn("ai", status_.ai_loading ? L"✦…" : L"✦AI", 40.0f, status_.ai_loading);
    }
    if (cfg_.show_voice_btn) {
        add_btn("voice", status_.voice_listening ? L"●停" : L"语", 28.0f, status_.voice_listening);
    }
    if (cfg_.show_symbol_btn) {
        add_btn("accent", L"éΩ", 30.0f, false);
    }
    if (cfg_.show_settings_btn) {
        add_btn("settings", L"⚙", 28.0f, false);
    }

    float total_w = std::max(72.0f, x + 4.0f);
    pill_rect_ = D2D1::RectF(kBarOuterPad, kBarOuterPad, total_w, kBarOuterPad + kBarHeight);

    float scale = static_cast<float>(dpi_) / 96.0f;
    out_w = static_cast<int>(std::ceil((total_w + kBarOuterPad) * scale));
    out_h = static_cast<int>(std::ceil((kBarHeight + kBarOuterPad * 2.0f) * scale));
}

bool FloatingBarWindow::Render() {
    if (!d2d_ctx_ || !swap_chain_) return false;
    d2d_ctx_->BeginDraw();
    d2d_ctx_->Clear(D2D1::ColorF(0, 0, 0, 0));

    if (!brush_) {
        if (FAILED(d2d_ctx_->CreateSolidColorBrush(theme_.panel_bg, &brush_)) || !brush_) {
            d2d_ctx_->EndDraw();
            return false;
        }
    }
    ID2D1SolidColorBrush* brush = brush_.Get();

    float radius = kBarHeight * 0.5f;
    float vis_alpha = edge_tucked_ ? 0.52f : opacity_;

    // Soft shadow
    D2D1_ROUNDED_RECT sh_rr = D2D1::RoundedRect(
        D2D1::RectF(pill_rect_.left, pill_rect_.top + 2.0f, pill_rect_.right, pill_rect_.bottom + 3.5f),
        radius, radius);
    brush->SetColor(D2D1::ColorF(0.04f, 0.08f, 0.16f, edge_tucked_ ? 0.08f : 0.18f));
    d2d_ctx_->FillRoundedRectangle(sh_rr, brush);

    // Capsule surface
    D2D1_ROUNDED_RECT main_rr = D2D1::RoundedRect(pill_rect_, radius, radius);
    brush->SetColor(ScaleAlpha(theme_.panel_bg, vis_alpha));
    d2d_ctx_->FillRoundedRectangle(main_rr, brush);
    brush->SetColor(ScaleAlpha(theme_.panel_border, vis_alpha));
    d2d_ctx_->DrawRoundedRectangle(main_rr, brush, 1.0f);

    // Brand star drag handle on left
    D2D1_RECT_F star_rc = D2D1::RectF(pill_rect_.left + 5.0f, pill_rect_.top + 4.0f, pill_rect_.left + 25.0f, pill_rect_.bottom - 4.0f);
    brush->SetColor(ScaleAlpha(theme_.accent_color, vis_alpha));
    if (fmt_brand_) {
        d2d_ctx_->DrawText(L"✦", 1, fmt_brand_.Get(), star_rc, brush);
    }

    for (size_t i = 0; i < buttons_.size(); ++i) {
        const auto& b = buttons_[i];
        bool hov = (static_cast<int>(i) == hovered_btn_);
        D2D1_ROUNDED_RECT brr = D2D1::RoundedRect(b.rect, 12.0f, 12.0f);
        if (hov) {
            brush->SetColor(ScaleAlpha(theme_.pill_hover_bg, vis_alpha));
            d2d_ctx_->FillRoundedRectangle(brr, brush);
        } else if (b.accent) {
            brush->SetColor(ScaleAlpha(theme_.accent_color, 0.15f * vis_alpha));
            d2d_ctx_->FillRoundedRectangle(brr, brush);
        }
        brush->SetColor(ScaleAlpha(b.accent ? theme_.accent_color : theme_.text_color, vis_alpha));
        if (fmt_btn_) {
            d2d_ctx_->DrawText(b.label.c_str(), static_cast<UINT32>(b.label.size()), fmt_btn_.Get(), b.rect, brush);
        }
    }

    HRESULT hr_end = d2d_ctx_->EndDraw();
    HRESULT hr_pres = SUCCEEDED(hr_end) ? swap_chain_->Present(0, 0) : hr_end;
    if (hr_end == D2DERR_RECREATE_TARGET ||
        hr_end == DXGI_ERROR_DEVICE_REMOVED ||
        hr_end == DXGI_ERROR_DEVICE_RESET ||
        hr_pres == DXGI_ERROR_DEVICE_REMOVED ||
        hr_pres == DXGI_ERROR_DEVICE_RESET ||
        hr_pres == DXGI_ERROR_DEVICE_HUNG) {
        static thread_local bool recovering = false;
        if (!recovering) {
            recovering = true;
            ReleaseDeviceResources();
            bool ok = false;
            if (InitDeviceResources() && cfg_.show_floating_bar && !suppressed_) {
                int w = 0, h = 0;
                ComputeLayout(w, h);
                if (RebuildSwapChain(w, h) && Render()) {
                    SnapAndClampPosition(true);
                    ok = true;
                }
            }
            recovering = false;
            return ok;
        }
    }
    return SUCCEEDED(hr_end) && SUCCEEDED(hr_pres);
}

void FloatingBarWindow::SnapAndClampPosition(bool force_pos) {
    if (!hwnd_ || win_w_ <= 0 || win_h_ <= 0) return;
    RECT work{};
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
    if (!has_pos_) {
        pos_x_ = work.right - win_w_ - 36;
        pos_y_ = work.bottom - win_h_ - 20;
        has_pos_ = true;
    }
    POINT pt{ pos_x_ + win_w_ / 2, pos_y_ + win_h_ / 2 };
    HMONITOR mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{ sizeof(mi) };
    if (GetMonitorInfoW(mon, &mi)) {
        work = mi.rcWork;
    }
    int max_x = std::max<int>(static_cast<int>(work.left), static_cast<int>(work.right) - win_w_);
    int max_y = std::max<int>(static_cast<int>(work.top), static_cast<int>(work.bottom) - win_h_);
    pos_x_ = std::clamp(pos_x_, static_cast<int>(work.left), max_x);
    pos_y_ = std::clamp(pos_y_, static_cast<int>(work.top), max_y);

    int draw_x = pos_x_;
    if (cfg_.auto_hide_edge && edge_tucked_) {
        if (pos_x_ <= work.left + 12) draw_x = work.left - win_w_ + 28;
        else if (pos_x_ + win_w_ >= work.right - 12) draw_x = work.right - 28;
    }
    if (force_pos || draw_x != last_draw_x_ || pos_y_ != last_draw_y_ || win_w_ != last_swp_w_ || win_h_ != last_swp_h_) {
        SetWindowPos(hwnd_, HWND_TOPMOST, draw_x, pos_y_, win_w_, win_h_, SWP_NOACTIVATE | SWP_NOREDRAW);
        last_draw_x_ = draw_x;
        last_draw_y_ = pos_y_;
        last_swp_w_ = win_w_;
        last_swp_h_ = win_h_;
    }
}

void FloatingBarWindow::HideAndScheduleRecovery() {
    if (visible_ && hwnd_) {
        ShowWindow(hwnd_, SW_HIDE);
        visible_ = false;
    }
    if (hwnd_ && !recover_armed_ && recover_attempts_ < 6) {
        if (SetTimer(hwnd_, kRecoverTimerId, 500, nullptr) != 0) {
            recover_armed_ = true;
            ++recover_attempts_;
        }
    }
}

void FloatingBarWindow::RenderOrRecover() {
    if (!Render()) {
        HideAndScheduleRecovery();
    }
}

void FloatingBarWindow::RefreshVisibility() {
    if (!hwnd_) return;
    if (!cfg_.show_floating_bar || suppressed_) {
        if (visible_) {
            ShowWindow(hwnd_, SW_HIDE);
            visible_ = false;
        }
        return;
    }
    if (!ready_ && !InitDeviceResources()) {
        HideAndScheduleRecovery();
        return;
    }
    int w = 0, h = 0;
    ComputeLayout(w, h);
    if (!RebuildSwapChain(w, h) || !Render()) {
        HideAndScheduleRecovery();
        return;
    }
    if (recover_armed_ && hwnd_) {
        KillTimer(hwnd_, kRecoverTimerId);
    }
    recover_armed_ = false;
    recover_attempts_ = 0;
    SnapAndClampPosition(!visible_);
    if (!visible_) {
        ShowWindow(hwnd_, SW_SHOWNOACTIVATE);
        visible_ = true;
    }
}

void FloatingBarWindow::ApplyStyle(const FloatingBarConfig& cfg, const VisualTheme& theme, float opacity) {
    cfg_ = cfg;
    theme_ = theme;
    opacity_ = std::clamp(opacity, 0.55f, 1.0f);
    if (!cfg_.auto_hide_edge) edge_tucked_ = false;
    recover_attempts_ = 0;
    RefreshVisibility();
}

void FloatingBarWindow::UpdateStatus(const FloatingBarStatus& st) {
    // WIN13: Only skip refresh when device is healthy and visibility matches expected state!
    bool want_visible = cfg_.show_floating_bar && !suppressed_;
    if (status_initialized_ && status_ == st && ready_ && visible_ == want_visible) return;
    status_ = st;
    status_initialized_ = true;
    RefreshVisibility();
}

void FloatingBarWindow::SetSuppressed(bool suppressed) {
    bool want_visible = cfg_.show_floating_bar && !suppressed;
    bool changed = (suppressed_ != suppressed);
    // R3-19: Only reset recovery retry budget when suppression state actually changes (never bypass 6-retry cap!)
    if (!changed && (!want_visible || (ready_ && visible_) || recover_armed_)) return;
    suppressed_ = suppressed;
    if (changed) {
        recover_attempts_ = 0;
    }
    RefreshVisibility();
}

LRESULT CALLBACK FloatingBarWindow::WndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    FloatingBarWindow* self = nullptr;
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
        self = reinterpret_cast<FloatingBarWindow*>(cs->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
        self->hwnd_ = hwnd;
    } else {
        self = reinterpret_cast<FloatingBarWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    }
    return self ? self->HandleMessage(msg, wp, lp) : DefWindowProcW(hwnd, msg, wp, lp);
}

LRESULT FloatingBarWindow::HandleMessage(UINT msg, WPARAM wp, LPARAM lp) {
    float scale = static_cast<float>(dpi_) / 96.0f;
    switch (msg) {
    case WM_MOUSEACTIVATE:
        return MA_NOACTIVATE;

    case WM_DPICHANGED: {
        UINT new_dpi = HIWORD(wp);
        if (new_dpi == 0) new_dpi = 96;
        dpi_ = new_dpi;
        if (auto* suggested = reinterpret_cast<const RECT*>(lp)) {
            pos_x_ = suggested->left;
            pos_y_ = suggested->top;
            has_pos_ = true;
        }
        if (in_dpi_change_ || !cfg_.show_floating_bar || suppressed_) {
            return 0;
        }
        in_dpi_change_ = true;
        last_draw_x_ = INT_MIN;
        RefreshVisibility();
        in_dpi_change_ = false;
        return 0;
    }

    case WM_CAPTURECHANGED:
    case WM_CANCELMODE:
        dragging_ = false;
        dragged_moved_ = false;
        pressed_btn_ = -1;
        return 0;

    case WM_MOUSEMOVE: {
        if (!tracking_mouse_) {
            TRACKMOUSEEVENT tme{ sizeof(tme), TME_LEAVE, hwnd_, 0 };
            TrackMouseEvent(&tme);
            tracking_mouse_ = true;
        }
        KillTimer(hwnd_, kEdgeHideTimerId);
        if (edge_tucked_) {
            edge_tucked_ = false;
            SnapAndClampPosition();
            RenderOrRecover();
        }
        if (dragging_) {
            POINT cur{};
            GetCursorPos(&cur);
            int dx = cur.x - drag_start_screen_.x;
            int dy = cur.y - drag_start_screen_.y;
            if (std::abs(dx) > 3 || std::abs(dy) > 3) dragged_moved_ = true;
            pos_x_ = drag_start_win_.x + dx;
            pos_y_ = drag_start_win_.y + dy;
            SnapAndClampPosition();
            return 0;
        }
        float x = GET_X_LPARAM(lp) / scale;
        float y = GET_Y_LPARAM(lp) / scale;
        int nh = -1;
        for (size_t i = 0; i < buttons_.size(); ++i) {
            if (PtInF(buttons_[i].rect, x, y)) { nh = static_cast<int>(i); break; }
        }
        if (nh != hovered_btn_) {
            hovered_btn_ = nh;
            RenderOrRecover();
        }
        return 0;
    }

    case WM_MOUSELEAVE:
        tracking_mouse_ = false;
        if (hovered_btn_ != -1) {
            hovered_btn_ = -1;
            RenderOrRecover();
        }
        if (cfg_.auto_hide_edge && !dragging_) {
            SetTimer(hwnd_, kEdgeHideTimerId, 450, nullptr);
        }
        return 0;

    case WM_TIMER:
        if (wp == kEdgeHideTimerId) {
            KillTimer(hwnd_, kEdgeHideTimerId);
            if (!tracking_mouse_ && cfg_.auto_hide_edge) {
                edge_tucked_ = true;
                SnapAndClampPosition();
                RenderOrRecover();
            }
        } else if (wp == kRecoverTimerId) {
            KillTimer(hwnd_, kRecoverTimerId);
            recover_armed_ = false;
            RefreshVisibility();
        }
        return 0;

    case WM_LBUTTONDOWN: {
        float x = GET_X_LPARAM(lp) / scale;
        float y = GET_Y_LPARAM(lp) / scale;
        pressed_btn_ = -1;
        for (size_t i = 0; i < buttons_.size(); ++i) {
            if (PtInF(buttons_[i].rect, x, y)) { pressed_btn_ = static_cast<int>(i); break; }
        }
        dragging_ = true;
        dragged_moved_ = false;
        GetCursorPos(&drag_start_screen_);
        drag_start_win_ = { pos_x_, pos_y_ };
        SetCapture(hwnd_);
        return 0;
    }

    case WM_LBUTTONUP: {
        bool was_drag = dragged_moved_;
        int down_btn = pressed_btn_;
        pressed_btn_ = -1;
        if (dragging_) {
            dragging_ = false;
            ReleaseCapture();
        }
        if (!was_drag && down_btn >= 0) {
            float x = GET_X_LPARAM(lp) / scale;
            float y = GET_Y_LPARAM(lp) / scale;
            if (down_btn < static_cast<int>(buttons_.size()) && PtInF(buttons_[down_btn].rect, x, y)) {
                if (on_action) on_action(buttons_[down_btn].id);
            }
        }
        return 0;
    }

    case WM_RBUTTONUP: {
        POINT pt{};
        GetCursorPos(&pt);
        HMENU menu = CreatePopupMenu();
        if (menu) {
            AppendMenuW(menu, MF_STRING, 1001, L"打开星语设置中心 (XingYu Studio)");
            AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
            AppendMenuW(menu, MF_STRING, 1002, L"隐藏悬浮状态栏");
            // TrackPopupMenu requires foreground message routing so clicking outside dismisses cleanly.
            SetForegroundWindow(hwnd_);
            UINT cmd = TrackPopupMenuEx(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                pt.x, pt.y, hwnd_, nullptr);
            PostMessageW(hwnd_, WM_NULL, 0, 0);
            DestroyMenu(menu);
            if (cmd == 1001 && on_action) {
                on_action("settings");
            } else if (cmd == 1002 && on_action) {
                on_action("hide_bar");
            }
        }
        return 0;
    }
    }
    return DefWindowProcW(hwnd_, msg, wp, lp);
}

} // namespace xingyu::ui
