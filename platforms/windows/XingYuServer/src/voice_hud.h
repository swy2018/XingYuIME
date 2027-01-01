#pragma once
#include <windows.h>
#include <algorithm>
#include <array>
#include <cmath>
#include <string>

namespace xingyu::ui {

struct VoiceHudView {
    bool visible = false;
    bool listening = false;
    bool processing = false;
    bool is_error = false;
    std::wstring badge;
    std::wstring variant;
    std::wstring text;
    std::array<uint8_t, 12> bars{};
    uint64_t duration_ms = 0;
};

/// Non-activating, topmost floating Voice Capsule HUD for Windows XingYuServer.
/// Uses WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST so it never steals focus from apps or games.
class VoiceHudWindow {
public:
    VoiceHudWindow() = default;
    ~VoiceHudWindow() { Destroy(); }

    bool Create(HINSTANCE hinst) {
        if (hwnd_) return true;
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = WndProc;
        wc.hInstance = hinst;
        wc.lpszClassName = L"XingYuVoiceHudWndV1";
        RegisterClassExW(&wc);

        hwnd_ = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            wc.lpszClassName,
            L"",
            WS_POPUP,
            0, 0, 320, 48,
            nullptr, nullptr, hinst, this);
        if (!hwnd_) return false;
        SetLayeredWindowAttributes(hwnd_, RGB(1, 2, 3), 244, LWA_COLORKEY | LWA_ALPHA);
        return true;
    }

    void Destroy() {
        if (hwnd_) {
            DestroyWindow(hwnd_);
            hwnd_ = nullptr;
        }
    }

    void Update(const VoiceHudView& next, bool dark_theme) {
        if (!hwnd_) return;
        view_ = next;
        dark_ = dark_theme;
        if (!view_.visible) {
            ShowWindow(hwnd_, SW_HIDE);
            return;
        }
        const int w = 344;
        const int h = 50;
        POINT pt{};
        GetCursorPos(&pt);
        HMONITOR mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        MONITORINFO mi{};
        mi.cbSize = sizeof(mi);
        int x = pt.x - w / 2;
        int y = pt.y + 28;
        if (GetMonitorInfoW(mon, &mi)) {
            x = (mi.rcWork.left + mi.rcWork.right - w) / 2;
            y = mi.rcWork.bottom - h - 56;
        }
        SetWindowPos(hwnd_, HWND_TOPMOST, x, y, w, h,
                     SWP_NOACTIVATE | SWP_SHOWWINDOW);
        InvalidateRect(hwnd_, nullptr, FALSE);
    }

    void Hide() {
        if (hwnd_) ShowWindow(hwnd_, SW_HIDE);
        view_.visible = false;
    }

private:
    static LRESULT CALLBACK WndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
        if (msg == WM_NCCREATE) {
            auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(cs->lpCreateParams));
            return TRUE;
        }
        auto* self = reinterpret_cast<VoiceHudWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        if (!self) return DefWindowProcW(hwnd, msg, wp, lp);
        if (msg == WM_MOUSEACTIVATE) return MA_NOACTIVATE;
        if (msg == WM_PAINT) {
            self->OnPaint(hwnd);
            return 0;
        }
        return DefWindowProcW(hwnd, msg, wp, lp);
    }

    void OnPaint(HWND hwnd) {
        PAINTSTRUCT ps{};
        HDC hdc = BeginPaint(hwnd, &ps);
        RECT rc{};
        GetClientRect(hwnd, &rc);
        int w = rc.right - rc.left;
        int h = rc.bottom - rc.top;

        HDC mem = CreateCompatibleDC(hdc);
        HBITMAP bmp = CreateCompatibleBitmap(hdc, w, h);
        HGDIOBJ old_bmp = SelectObject(mem, bmp);

        // Transparent color key background
        HBRUSH key_br = CreateSolidBrush(RGB(1, 2, 3));
        FillRect(mem, &rc, key_br);
        DeleteObject(key_br);

        COLORREF bg_col = dark_ ? RGB(20, 27, 42) : RGB(248, 251, 255);
        COLORREF border_col = view_.is_error
            ? RGB(220, 38, 38)
            : (view_.listening ? RGB(37, 99, 235) : RGB(100, 116, 139));
        COLORREF text_col = dark_ ? RGB(241, 245, 249) : RGB(15, 23, 42);
        COLORREF accent_col = view_.is_error ? RGB(220, 38, 38) : RGB(37, 99, 235);

        HBRUSH bg_br = CreateSolidBrush(bg_col);
        HPEN pen = CreatePen(PS_SOLID, 2, border_col);
        HGDIOBJ old_br = SelectObject(mem, bg_br);
        HGDIOBJ old_pen = SelectObject(mem, pen);
        RoundRect(mem, 2, 2, w - 2, h - 2, 24, 24);
        SelectObject(mem, old_br);
        SelectObject(mem, old_pen);
        DeleteObject(bg_br);
        DeleteObject(pen);

        // Badge pill on left (B22: restore previous GDI brush/pen BEFORE DeleteObject!)
        RECT badge_rc{ 10, 10, 82, h - 10 };
        HBRUSH badge_br = CreateSolidBrush(accent_col);
        HPEN null_pen = static_cast<HPEN>(GetStockObject(NULL_PEN));
        HGDIOBJ old_badge_br = SelectObject(mem, badge_br);
        HGDIOBJ old_badge_pen = SelectObject(mem, null_pen);
        RoundRect(mem, badge_rc.left, badge_rc.top, badge_rc.right, badge_rc.bottom, 14, 14);
        SelectObject(mem, old_badge_br);
        SelectObject(mem, old_badge_pen);
        DeleteObject(badge_br);

        SetBkMode(mem, TRANSPARENT);
        HFONT font_badge = CreateFontW(-12, 0, 0, 0, FW_SEMIBOLD, FALSE, FALSE, FALSE,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
            DEFAULT_PITCH | FF_SWISS, L"Segoe UI");
        HFONT font_body = CreateFontW(-13, 0, 0, 0, FW_MEDIUM, FALSE, FALSE, FALSE,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
            DEFAULT_PITCH | FF_SWISS, L"Microsoft YaHei UI");

        HGDIOBJ old_font = SelectObject(mem, font_badge);
        SetTextColor(mem, RGB(255, 255, 255));
        std::wstring btxt = view_.badge.empty() ? L"语音" : view_.badge;
        DrawTextW(mem, btxt.c_str(), -1, &badge_rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

        int content_x = 92;
        if (view_.listening) {
            // 12-bar live animated waveform
            HBRUSH bar_br = CreateSolidBrush(accent_col);
            for (int i = 0; i < 12; ++i) {
                int bh = std::max(4, static_cast<int>(view_.bars[i]) * 24 / 100);
                int bx = content_x + i * 7;
                int by = (h - bh) / 2;
                RECT brc{ bx, by, bx + 4, by + bh };
                FillRect(mem, &brc, bar_br);
            }
            DeleteObject(bar_br);
            content_x += 92;
        }

        SelectObject(mem, font_body);
        SetTextColor(mem, text_col);
        std::wstring msg = view_.text;
        if (view_.listening) {
            wchar_t secbuf[32]{};
            swprintf_s(secbuf, L"%.1fs · 再按热键上屏", static_cast<double>(view_.duration_ms) / 1000.0);
            msg = secbuf;
        }
        RECT txt_rc{ content_x, 6, w - 12, h - 6 };
        DrawTextW(mem, msg.c_str(), -1, &txt_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

        SelectObject(mem, old_font);
        DeleteObject(font_badge);
        DeleteObject(font_body);

        BitBlt(hdc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old_bmp);
        DeleteObject(bmp);
        DeleteDC(mem);
        EndPaint(hwnd, &ps);
    }

    HWND hwnd_ = nullptr;
    VoiceHudView view_{};
    bool dark_ = false;
};

} // namespace xingyu::ui
