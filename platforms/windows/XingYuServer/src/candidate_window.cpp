#include "candidate_window.h"
#include <windowsx.h>
#include <shlobj.h>
#include <algorithm>
#include <cmath>
#include <filesystem>

using Microsoft::WRL::ComPtr;

namespace xingyu::ui {

namespace {
constexpr const wchar_t* kWndClass = L"XingYuCandidateWindowV1";
constexpr float kPillHeight = 28.0f;
constexpr float kPillGap = 5.0f;
constexpr float kOuterPad = 10.0f;
constexpr float kPi = 3.14159265358979323846f;

D2D1_COLOR_F WithAlpha(D2D1_COLOR_F c, float alpha_scale) {
    c.a = std::clamp(c.a * alpha_scale, 0.0f, 1.0f);
    return c;
}

bool PtInRectF(const D2D1_RECT_F& r, float x, float y) {
    return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
}

uint32_t NextCodePoint(const std::wstring& s, size_t idx, size_t& out_units) {
    if (idx >= s.size()) { out_units = 0; return 0; }
    wchar_t w1 = s[idx];
    if (w1 >= 0xD800 && w1 <= 0xDBFF && idx + 1 < s.size()) {
        wchar_t w2 = s[idx + 1];
        if (w2 >= 0xDC00 && w2 <= 0xDFFF) {
            out_units = 2;
            return 0x10000u + ((static_cast<uint32_t>(w1 - 0xD800) << 10) | static_cast<uint32_t>(w2 - 0xDC00));
        }
    }
    out_units = 1;
    return static_cast<uint32_t>(w1);
}

bool IsRegionalIndicator(uint32_t cp) {
    return cp >= 0x1F1E6u && cp <= 0x1F1FFu;
}

bool IsEmojiExtend(uint32_t cp) {
    return cp == 0xFE0Fu || cp == 0xFE0Eu || cp == 0x20E3u ||
        (cp >= 0x1F3FBu && cp <= 0x1F3FFu) ||
        (cp >= 0xE0020u && cp <= 0xE007Fu);
}

bool IsEmojiBase(uint32_t cp) {
    return (cp >= 0x1F000u && cp <= 0x1FAFFu) ||
        (cp >= 0x2600u && cp <= 0x27BFu) ||
        (cp >= 0x2B00u && cp <= 0x2BFFu) ||
        (cp >= 0x2300u && cp <= 0x23FFu);
}

std::wstring FindTwemojiFontFile() {
    namespace fs = std::filesystem;
    const wchar_t* names[] = { L"Twemoji.Mozilla.ttf", L"TwemojiMozilla.ttf" };
    std::vector<fs::path> dirs;
    wchar_t exe_buf[MAX_PATH]{};
    DWORD n = GetModuleFileNameW(nullptr, exe_buf, MAX_PATH);
    if (n > 0 && n < MAX_PATH) {
        fs::path base = fs::path(std::wstring(exe_buf, n)).parent_path();
        dirs.push_back(base / L"assets" / L"fonts");
        dirs.push_back(base / L"fonts");
        dirs.push_back(base);
    }
    PWSTR appdata = nullptr;
    if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_LocalAppData, 0, nullptr, &appdata)) && appdata) {
        fs::path lad(appdata);
        dirs.push_back(lad / L"XingYuIME" / L"runtime" / L"fonts");
        dirs.push_back(lad / L"Microsoft" / L"Windows" / L"Fonts");
        CoTaskMemFree(appdata);
    }
    wchar_t windir[MAX_PATH]{};
    if (GetWindowsDirectoryW(windir, MAX_PATH) > 0) {
        dirs.push_back(fs::path(windir) / L"Fonts");
    }
    for (const auto& dir : dirs) {
        for (const wchar_t* fname : names) {
            fs::path p = dir / fname;
            std::error_code ec;
            if (fs::is_regular_file(p, ec)) return p.wstring();
        }
    }
    return {};
}
} // namespace

CandidateWindow::~CandidateWindow() {
    if (hwnd_) {
        DestroyWindow(hwnd_);
        hwnd_ = nullptr;
    }
}

bool CandidateWindow::Create(HINSTANCE hinst) {
    hinst_ = hinst;
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = WndProc;
    wc.hInstance = hinst;
    wc.hCursor = LoadCursor(nullptr, IDC_ARROW);
    wc.lpszClassName = kWndClass;
    RegisterClassExW(&wc);

    hwnd_ = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
        kWndClass, L"XingYu Candidate",
        WS_POPUP,
        0, 0, 100, 100,
        nullptr, nullptr, hinst, this);
    if (!hwnd_) return false;

    dpi_ = GetDpiForWindow(hwnd_);
    if (dpi_ == 0) dpi_ = 96;
    return InitDeviceResources();
}

void CandidateWindow::ReleaseDeviceResources() {
    if (d2d_ctx_) d2d_ctx_->SetTarget(nullptr);
    brush_.Reset();
    preedit_layout_.Reset();
    cand_layouts_.clear();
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
    cap_w_ = 0;
    cap_h_ = 0;
    dcomp_dirty_ = false;
}

bool CandidateWindow::InitDeviceResources() {
    // W09: Roll back ALL partially created COM resources on any failure so no half-initialized state survives!
    ReleaseDeviceResources();
    UINT flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    D3D_FEATURE_LEVEL levels[] = { D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0 };
    if (FAILED(D3D11CreateDevice(
            nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, flags,
            levels, ARRAYSIZE(levels), D3D11_SDK_VERSION,
            &d3d_dev_, nullptr, nullptr))) {
        if (FAILED(D3D11CreateDevice(
                nullptr, D3D_DRIVER_TYPE_WARP, nullptr, flags,
                levels, ARRAYSIZE(levels), D3D11_SDK_VERSION,
                &d3d_dev_, nullptr, nullptr))) {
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

    RebuildFonts();
    return true;
}

void CandidateWindow::RebuildFonts() {
    preedit_layout_.Reset();
    cand_layouts_.clear();
    if (!dwrite_ || !d2d_ctx_) return;

    // Build custom DirectWrite RenderingParams with enhanced contrast so DengXian looks crisp & full on light themes!
    ComPtr<IDWriteRenderingParams> base_params;
    if (SUCCEEDED(dwrite_->CreateRenderingParams(&base_params))) {
        float contrast = std::clamp(settings_.font_contrast, 0.5f, 3.0f);
        dwrite_->CreateCustomRenderingParams(
            base_params->GetGamma(),
            contrast,
            base_params->GetClearTypeLevel(),
            base_params->GetPixelGeometry(),
            DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
            &render_params_);
        if (render_params_) {
            d2d_ctx_->SetTextRenderingParams(render_params_.Get());
        }
    }
    d2d_ctx_->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

    // W21: Build app-private font collection merging System FontSet + local TwemojiMozilla.ttf so color flags work even in restricted processes!
    font_collection_.Reset();
    has_twemoji_ = false;
    ComPtr<IDWriteFontCollection> sys_coll;
    if (SUCCEEDED(dwrite_->GetSystemFontCollection(&sys_coll, FALSE)) && sys_coll) {
        UINT32 idx = 0;
        BOOL exists = FALSE;
        if (SUCCEEDED(sys_coll->FindFamilyName(L"Twemoji Mozilla", &idx, &exists)) && exists) {
            has_twemoji_ = true;
        }
    }
    std::wstring twemoji_path = FindTwemojiFontFile();
    if (!twemoji_path.empty()) {
        ComPtr<IDWriteFactory5> dw5;
        if (SUCCEEDED(dwrite_.As(&dw5)) && dw5) {
            ComPtr<IDWriteFontSet> sys_set;
            ComPtr<IDWriteFontSetBuilder1> fs_builder;
            ComPtr<IDWriteFontFile> font_file;
            if (SUCCEEDED(dw5->GetSystemFontSet(&sys_set)) &&
                SUCCEEDED(dw5->CreateFontSetBuilder(&fs_builder)) &&
                SUCCEEDED(dw5->CreateFontFileReference(twemoji_path.c_str(), nullptr, &font_file))) {
                fs_builder->AddFontSet(sys_set.Get());
                fs_builder->AddFontFile(font_file.Get());
                ComPtr<IDWriteFontSet> merged_set;
                if (SUCCEEDED(fs_builder->CreateFontSet(&merged_set)) && merged_set) {
                    if (SUCCEEDED(dw5->CreateFontCollectionFromFontSet(merged_set.Get(), &font_collection_)) && font_collection_) {
                        UINT32 idx = 0;
                        BOOL exists = FALSE;
                        if (SUCCEEDED(font_collection_->FindFamilyName(L"Twemoji Mozilla", &idx, &exists)) && exists) {
                            has_twemoji_ = true;
                        }
                    }
                }
            }
        }
    }

    // Build explicit FontFallback bound to app-private font collection when present
    ComPtr<IDWriteFontFallback> sys_fallback;
    ComPtr<IDWriteFontFallbackBuilder> fb_builder;
    ComPtr<IDWriteFontFallback> custom_fallback;
    if (SUCCEEDED(dwrite_->GetSystemFontFallback(&sys_fallback)) &&
        SUCCEEDED(dwrite_->CreateFontFallbackBuilder(&fb_builder))) {
        DWRITE_UNICODE_RANGE flag_ranges[2] = {
            { 0x1F1E6, 0x1F1FF },
            { 0x1F3F4, 0x1F3F4 },
        };
        const wchar_t* flag_fonts[2] = { L"Twemoji Mozilla", L"Segoe UI Emoji" };
        fb_builder->AddMapping(flag_ranges, 2, flag_fonts, 2, font_collection_.Get());

        DWRITE_UNICODE_RANGE emoji_ranges[6] = {
            { 0x1F000, 0x1FAFF },
            { 0x20E3, 0x20E3 },
            { 0x2300, 0x27BF },
            { 0x2B00, 0x2BFF },
            { 0xFE0F, 0xFE0F },
            { 0x200D, 0x200D },
        };
        const wchar_t* emoji_fonts[2] = { L"Segoe UI Emoji", L"Twemoji Mozilla" };
        fb_builder->AddMapping(emoji_ranges, 6, emoji_fonts, 2, font_collection_.Get());

        fb_builder->AddMappings(sys_fallback.Get());
        fb_builder->CreateFontFallback(&custom_fallback);
    }

    auto make_fmt_family = [&](const wchar_t* family, float pt, DWRITE_FONT_WEIGHT w) -> ComPtr<IDWriteTextFormat> {
        ComPtr<IDWriteTextFormat> fmt;
        float dip_size = pt * (96.0f / 72.0f);
        if (SUCCEEDED(dwrite_->CreateTextFormat(
                family, font_collection_.Get(), w,
                DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
                dip_size, L"zh-CN", &fmt))) {
            fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            fmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            ComPtr<IDWriteTextFormat1> fmt1;
            if (custom_fallback && SUCCEEDED(fmt.As(&fmt1))) {
                fmt1->SetFontFallback(custom_fallback.Get());
            }
        }
        return fmt;
    };
    auto make_fmt = [&](float pt, DWRITE_FONT_WEIGHT w) -> ComPtr<IDWriteTextFormat> {
        return make_fmt_family(settings_.font_family.c_str(), pt, w);
    };

    fmt_text_ = make_fmt(settings_.font_size, settings_.font_weight);
    fmt_emoji_ = make_fmt_family(L"Segoe UI Emoji", settings_.font_size, DWRITE_FONT_WEIGHT_NORMAL);
    fmt_flag_ = make_fmt_family(has_twemoji_ ? L"Twemoji Mozilla" : L"Segoe UI Emoji", settings_.font_size, DWRITE_FONT_WEIGHT_NORMAL);
    float lbl_pt = settings_.label_same_size ? settings_.font_size : std::max(10.0f, settings_.font_size - 2.0f);
    fmt_label_ = make_fmt(lbl_pt, settings_.font_weight);
    fmt_comment_ = make_fmt(std::max(10.0f, settings_.font_size - 2.5f), DWRITE_FONT_WEIGHT_NORMAL);
    fmt_pill_ = make_fmt(10.5f, DWRITE_FONT_WEIGHT_MEDIUM);
}

// W20: Per-grapheme-cluster font assignment so mixed strings like "中3️⃣" and "中🇹🇼" render full-color emoji/flags cleanly!
ComPtr<IDWriteTextLayout> CandidateWindow::CreateStyledLayout(
    const std::wstring& text, IDWriteTextFormat* base_fmt, float max_w, float max_h) const {
    ComPtr<IDWriteTextLayout> layout;
    if (!dwrite_ || !base_fmt || text.empty()) return layout;
    if (FAILED(dwrite_->CreateTextLayout(
            text.c_str(), static_cast<UINT32>(text.size()), base_fmt, max_w, max_h, &layout)) || !layout) {
        return nullptr;
    }
    size_t i = 0;
    while (i < text.size()) {
        size_t cluster_start = i;
        size_t u = 0;
        uint32_t first = NextCodePoint(text, i, u);
        if (u == 0) break;
        i += u;

        bool is_flag = false;
        bool is_emoji = IsEmojiBase(first);
        if (IsRegionalIndicator(first)) {
            size_t u2 = 0;
            uint32_t second = NextCodePoint(text, i, u2);
            if (u2 > 0 && IsRegionalIndicator(second)) {
                i += u2;
                is_flag = true;
                is_emoji = true;
            }
        }
        if (first == 0x1F3F4u) {
            is_flag = true;
            is_emoji = true;
        }
        while (i < text.size()) {
            size_t nu = 0;
            uint32_t next = NextCodePoint(text, i, nu);
            if (nu == 0) break;
            if (IsEmojiExtend(next)) {
                if (next == 0x20E3u || next == 0xFE0Fu) is_emoji = true;
                i += nu;
                continue;
            }
            if (next == 0x200Du) {
                is_emoji = true;
                i += nu;
                size_t ju = 0;
                uint32_t joined = NextCodePoint(text, i, ju);
                if (ju > 0) {
                    i += ju;
                    if (IsRegionalIndicator(joined)) {
                        size_t ju2 = 0;
                        uint32_t j2 = NextCodePoint(text, i, ju2);
                        if (ju2 > 0 && IsRegionalIndicator(j2)) i += ju2;
                    }
                    continue;
                }
            }
            break;
        }
        if (is_flag || is_emoji) {
            DWRITE_TEXT_RANGE range{
                static_cast<UINT32>(cluster_start),
                static_cast<UINT32>(i - cluster_start)
            };
            const wchar_t* fam = (is_flag && has_twemoji_) ? L"Twemoji Mozilla" : L"Segoe UI Emoji";
            layout->SetFontFamilyName(fam, range);
            layout->SetFontWeight(DWRITE_FONT_WEIGHT_NORMAL, range);
        }
    }
    return layout;
}

void CandidateWindow::SetSettings(const RenderSettings& s) {
    settings_ = s;
    RebuildFonts();
    // W15: Never resurrect a hidden candidate window when settings/skin reload!
    if (visible_ && state_.is_composing) {
        UpdateState(state_);
        if (!visible_ && !render_failed_notified_ && on_render_failed) {
            render_failed_notified_ = true;
            on_render_failed();
        }
    }
}

bool CandidateWindow::RebuildSwapChain(int w, int h) {
    if (!dxgi_dev_ || !d2d_ctx_ || !dcomp_visual_ || !dcomp_dev_ || w <= 0 || h <= 0) return false;
    if (d3d_dev_ && d3d_dev_->GetDeviceRemovedReason() != S_OK) {
        ReleaseDeviceResources();
        return false;
    }
    win_w_ = w;
    win_h_ = h;
    // W10: Always refresh D2D DPI even when reusing a bucketed swap-chain!
    if (swap_chain_ && w <= cap_w_ && h <= cap_h_) {
        d2d_ctx_->SetDpi(static_cast<float>(dpi_), static_cast<float>(dpi_));
        return true;
    }

    // W16: Retain each dimension's bucketed capacity independently so alternating widths/heights never thrash!
    int bucket_w = ((w + 255) / 256) * 256;
    int bucket_h = ((h + 127) / 128) * 128;
    int new_cap_w = std::min(4096, std::max(cap_w_, bucket_w));
    int new_cap_h = std::min(1536, std::max(cap_h_, bucket_h));
    if (new_cap_w < w) new_cap_w = w;
    if (new_cap_h < h) new_cap_h = h;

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
    desc.Width = static_cast<UINT>(new_cap_w);
    desc.Height = static_cast<UINT>(new_cap_h);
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

    // W11: Verify SetContent succeeds; roll back ALL device resources on failure so dead devices recover cleanly!
    if (FAILED(dcomp_visual_->SetContent(swap_chain_.Get()))) {
        ReleaseDeviceResources();
        return false;
    }
    dcomp_dirty_ = true;
    cap_w_ = new_cap_w;
    cap_h_ = new_cap_h;
    return true;
}

void CandidateWindow::ComputeLayout(int& out_w, int& out_h) {
    auto measure_layout = [&](const std::wstring& s, IDWriteTextFormat* fmt, ComPtr<IDWriteTextLayout>& out_lay) -> D2D1_SIZE_F {
        out_lay.Reset();
        if (s.empty() || !fmt || !dwrite_) return { 0.0f, 0.0f };
        out_lay = CreateStyledLayout(s, fmt, 2000.0f, 200.0f);
        if (!out_lay) return { 0.0f, 0.0f };
        // UI01: Override inherited CENTER paragraph alignment on 200 DIP measurement box so glyphs sit at top=0
        // and Render()'s explicit vertical centering places preedit & candidates inside their exact row rects!
        out_lay->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        DWRITE_TEXT_METRICS m{};
        out_lay->GetMetrics(&m);
        return { std::ceil(m.widthIncludingTrailingWhitespace), std::ceil(m.height) };
    };
    auto measure = [&](const std::wstring& s, IDWriteTextFormat* fmt) -> D2D1_SIZE_F {
        ComPtr<IDWriteTextLayout> tmp;
        return measure_layout(s, fmt, tmp);
    };

    // Reserve top space for hover micro-toolbar pill so it pops cleanly above the hovered candidate!
    float top_reserve = settings_.hover_toolbar_enabled ? (kPillHeight + kPillGap) : 0.0f;
    float pad_x = std::clamp(settings_.padding_x, 6.0f, 26.0f);
    float pad_y = std::clamp(settings_.padding_y, 4.0f, 20.0f);
    float row_gap = settings_.divider_visible ? 10.0f : 8.0f;

    D2D1_SIZE_F pre_sz = measure_layout(state_.preedit, fmt_text_.Get(), preedit_layout_);
    float pre_row_h = std::max(22.0f, pre_sz.height);
    // Reserve right-side space for [mode badge] + [settings gear button]
    float badge_w = 62.0f;

    float cand_start_x = kOuterPad + pad_x;
    float cand_start_y = kOuterPad + top_reserve + pad_y + pre_row_h + row_gap;
    divider_y_ = kOuterPad + top_reserve + pad_y + pre_row_h + row_gap * 0.5f;
    cand_rects_.clear();
    cand_layouts_.clear();
    cand_layouts_.reserve(state_.candidates.size());

    float content_w = std::max(240.0f, pre_sz.width + badge_w + 18.0f + (state_.ai_loading ? 110.0f : 0.0f));
    float cands_bottom = cand_start_y + 26.0f;

    if (settings_.orientation_vertical) {
        std::vector<float> item_heights;
        float max_item_w = 180.0f;
        for (size_t i = 0; i < state_.candidates.size(); ++i) {
            const auto& c = state_.candidates[i];
            std::wstring lbl = std::to_wstring(i + 1) + L".";
            CachedCandLayout cl{};
            D2D1_SIZE_F lsz = measure_layout(lbl, fmt_label_.Get(), cl.label);
            cl.label_w = lsz.width;
            D2D1_SIZE_F tsz = measure_layout(c.text, fmt_text_.Get(), cl.text);
            cl.text_w = tsz.width;
            D2D1_SIZE_F csz{ 0.0f, 0.0f };
            if ((settings_.show_comment_badges || state_.chaifen_active || c.is_ai || c.is_radical || c.is_ja_convert) && !c.comment.empty()) {
                csz = measure_layout(c.comment, fmt_comment_.Get(), cl.comment);
            }
            cand_layouts_.push_back(std::move(cl));

            float item_w = 10.0f + lsz.width + settings_.label_spacing + tsz.width
                + (csz.width > 0.0f ? (6.0f + csz.width) : 0.0f) + 10.0f;
            float item_h = std::max({ 26.0f, lsz.height + 6.0f, tsz.height + 6.0f });
            max_item_w = std::max(max_item_w, item_w);
            item_heights.push_back(item_h);
        }
        content_w = std::max(content_w, max_item_w);
        float y = cand_start_y;
        float v_gap = std::clamp(settings_.candidate_spacing * 0.3f, 2.0f, 8.0f);
        for (size_t i = 0; i < item_heights.size(); ++i) {
            cand_rects_.push_back(D2D1::RectF(cand_start_x, y, cand_start_x + content_w, y + item_heights[i]));
            y += item_heights[i] + v_gap;
        }
        cands_bottom = cand_rects_.empty() ? (cand_start_y + 26.0f) : cand_rects_.back().bottom;
    } else {
        float cand_row_x = cand_start_x;
        float cand_row_h = 26.0f;
        for (size_t i = 0; i < state_.candidates.size(); ++i) {
            const auto& c = state_.candidates[i];
            std::wstring lbl = std::to_wstring(i + 1) + L".";
            CachedCandLayout cl{};
            D2D1_SIZE_F lsz = measure_layout(lbl, fmt_label_.Get(), cl.label);
            cl.label_w = lsz.width;
            D2D1_SIZE_F tsz = measure_layout(c.text, fmt_text_.Get(), cl.text);
            cl.text_w = tsz.width;
            D2D1_SIZE_F csz{ 0.0f, 0.0f };
            if ((settings_.show_comment_badges || state_.chaifen_active || c.is_ai || c.is_radical || c.is_ja_convert) && !c.comment.empty()) {
                csz = measure_layout(c.comment, fmt_comment_.Get(), cl.comment);
            }
            cand_layouts_.push_back(std::move(cl));

            float item_w = 8.0f + lsz.width + settings_.label_spacing + tsz.width
                + (csz.width > 0.0f ? (4.0f + csz.width) : 0.0f) + 8.0f;
            float item_h = std::max({ 26.0f, lsz.height + 6.0f, tsz.height + 6.0f });
            cand_row_h = std::max(cand_row_h, item_h);

            cand_rects_.push_back(D2D1::RectF(cand_row_x, cand_start_y, cand_row_x + item_w, cand_start_y + item_h));
            cand_row_x += item_w + settings_.candidate_spacing;
        }
        float cands_total_w = cand_rects_.empty() ? 180.0f : (cand_rects_.back().right - cand_start_x);
        content_w = std::max(content_w, cands_total_w);
        cands_bottom = cand_start_y + cand_row_h;
    }

    panel_rect_ = D2D1::RectF(
        kOuterPad,
        kOuterPad + top_reserve,
        kOuterPad + pad_x * 2.0f + content_w,
        cands_bottom + pad_y);

    // Top-right Settings button (accessible even when floating status bar is hidden)
    settings_btn_rect_ = D2D1::RectF(
        panel_rect_.right - 30.0f,
        panel_rect_.top + pad_y,
        panel_rect_.right - 8.0f,
        panel_rect_.top + pad_y + 22.0f);

    // Compute floating hover action micro-pill directly above hovered native candidate (A08 + A21)!
    pill_buttons_.clear();
    hover_pill_rect_ = {};
    if (settings_.hover_toolbar_enabled && hover_toolbar_cand_ >= 0 &&
        hover_toolbar_cand_ < static_cast<int>(cand_rects_.size()) &&
        hover_toolbar_cand_ < static_cast<int>(state_.candidates.size()) &&
        state_.candidates[hover_toolbar_cand_].is_native) {
        const auto& cr = cand_rects_[hover_toolbar_cand_];
        const auto& hc = state_.candidates[hover_toolbar_cand_];
        struct Spec { const char* id; const wchar_t* lbl; };
        std::vector<Spec> specs;
        specs.push_back(hc.is_pinned ? Spec{ "clear_word", L"📌取消置顶" } : Spec{ "pin", L"📌置顶" });
        specs.push_back({ "delete", L"🗑️删词" });
        if (!hc.prev_word_utf8.empty()) {
            specs.push_back({ "up", L"⬅️" });
        }
        if (!hc.next_word_utf8.empty()) {
            specs.push_back({ "down", L"➡️" });
        }
        specs.push_back({ "reset", L"↩️" });
        float px = 6.0f;
        std::vector<PillBtn> tmp;
        for (const auto& sp : specs) {
            D2D1_SIZE_F bsz = measure(sp.lbl, fmt_pill_.Get());
            float bw = std::max(24.0f, bsz.width + 10.0f);
            tmp.push_back({ sp.id, sp.lbl, D2D1::RectF(px, 3.0f, px + bw, kPillHeight - 3.0f) });
            px += bw + 3.0f;
        }
        float pill_w = px + 3.0f;
        float pill_left = std::clamp(
            (cr.left + cr.right - pill_w) * 0.5f,
            panel_rect_.left,
            std::max(panel_rect_.left, panel_rect_.right - pill_w));
        float pill_top = kOuterPad;
        hover_pill_rect_ = D2D1::RectF(pill_left, pill_top, pill_left + pill_w, pill_top + kPillHeight);
        for (auto& b : tmp) {
            b.rect.left += pill_left;
            b.rect.right += pill_left;
            b.rect.top += pill_top;
            b.rect.bottom += pill_top;
            pill_buttons_.push_back(std::move(b));
        }
    }

    float dip_w = std::clamp(std::max(panel_rect_.right + kOuterPad, hover_pill_rect_.right + kOuterPad), 120.0f, 2400.0f);
    float dip_h = std::clamp(panel_rect_.bottom + kOuterPad, 60.0f, 600.0f);
    float scale = static_cast<float>(dpi_) / 96.0f;
    out_w = static_cast<int>(std::ceil(dip_w * scale));
    out_h = static_cast<int>(std::ceil(dip_h * scale));
}

bool CandidateWindow::Render() {
    if (!d2d_ctx_ || !swap_chain_) return false;
    const VisualTheme& th = settings_.theme;
    const float panel_alpha = std::clamp(settings_.panel_opacity, 0.55f, 1.0f);

    d2d_ctx_->BeginDraw();
    d2d_ctx_->Clear(D2D1::ColorF(0, 0, 0, 0));

    if (!brush_) {
        if (FAILED(d2d_ctx_->CreateSolidColorBrush(th.panel_bg, &brush_)) || !brush_) {
            d2d_ctx_->EndDraw();
            return false;
        }
    }
    ID2D1SolidColorBrush* brush = brush_.Get();

    // Layered soft drop shadow scaled cleanly by shadow_strength
    if (settings_.shadow_strength > 0.01f) {
        float s = std::clamp(settings_.shadow_strength, 0.0f, 1.0f);
        D2D1_ROUNDED_RECT outer_sh = D2D1::RoundedRect(
            D2D1::RectF(panel_rect_.left - 1.5f, panel_rect_.top + 2.5f, panel_rect_.right + 1.5f, panel_rect_.bottom + 5.5f),
            settings_.corner_radius + 1.5f, settings_.corner_radius + 1.5f);
        brush->SetColor(D2D1::ColorF(0.04f, 0.08f, 0.16f, s * 0.22f));
        d2d_ctx_->FillRoundedRectangle(outer_sh, brush);

        D2D1_ROUNDED_RECT inner_sh = D2D1::RoundedRect(
            D2D1::RectF(panel_rect_.left, panel_rect_.top + 1.5f, panel_rect_.right, panel_rect_.bottom + 3.0f),
            settings_.corner_radius, settings_.corner_radius);
        brush->SetColor(D2D1::ColorF(0.04f, 0.08f, 0.16f, s * 0.34f));
        d2d_ctx_->FillRoundedRectangle(inner_sh, brush);
    }

    // Main panel card (solid OR CSS-angle-matched linear gradient)
    D2D1_ROUNDED_RECT panel_rr = D2D1::RoundedRect(panel_rect_, settings_.corner_radius, settings_.corner_radius);
    bool drew_gradient = false;
    if (settings_.fill_style == "linear") {
        D2D1_GRADIENT_STOP stops[2] = {
            { 0.0f, WithAlpha(th.panel_bg, panel_alpha) },
            { 1.0f, WithAlpha(th.panel_bg2, panel_alpha) },
        };
        ComPtr<ID2D1GradientStopCollection> gsc;
        if (SUCCEEDED(d2d_ctx_->CreateGradientStopCollection(stops, 2, &gsc)) && gsc) {
            // Exact W3C CSS linear-gradient(angle deg) math: 0deg=up, 90deg=right, 135deg=bottom-right
            float rad = settings_.gradient_angle * (kPi / 180.0f);
            float ux = std::sin(rad);
            float uy = -std::cos(rad);
            float cx = (panel_rect_.left + panel_rect_.right) * 0.5f;
            float cy = (panel_rect_.top + panel_rect_.bottom) * 0.5f;
            float hw = (panel_rect_.right - panel_rect_.left) * 0.5f;
            float hh = (panel_rect_.bottom - panel_rect_.top) * 0.5f;
            float half_len = std::abs(ux) * hw + std::abs(uy) * hh;
            float dx = ux * half_len;
            float dy = uy * half_len;
            ComPtr<ID2D1LinearGradientBrush> grad;
            if (SUCCEEDED(d2d_ctx_->CreateLinearGradientBrush(
                    D2D1::LinearGradientBrushProperties(
                        D2D1::Point2F(cx - dx, cy - dy),
                        D2D1::Point2F(cx + dx, cy + dy)),
                    gsc.Get(), &grad)) && grad) {
                d2d_ctx_->FillRoundedRectangle(panel_rr, grad.Get());
                drew_gradient = true;
            }
        }
    }
    if (!drew_gradient) {
        brush->SetColor(WithAlpha(th.panel_bg, panel_alpha));
        d2d_ctx_->FillRoundedRectangle(panel_rr, brush);
    }
    if (settings_.border_width > 0.05f) {
        brush->SetColor(th.panel_border);
        d2d_ctx_->DrawRoundedRectangle(panel_rr, brush, std::clamp(settings_.border_width, 0.0f, 3.0f));
    }

    // Row 1: Preedit + Mode badge + Settings gear button + Optional divider hairline
    float pad_x = std::clamp(settings_.padding_x, 6.0f, 26.0f);
    float pad_y = std::clamp(settings_.padding_y, 4.0f, 20.0f);
    brush->SetColor(th.preedit_text);
    if (preedit_layout_) {
        DWRITE_TEXT_METRICS pm{};
        preedit_layout_->GetMetrics(&pm);
        float pre_y = panel_rect_.top + pad_y + std::max(0.0f, (22.0f - pm.height) * 0.5f);
        float pre_clip_right = std::max(
            panel_rect_.left + pad_x,
            panel_rect_.right - (state_.ai_loading ? 178.0f : 64.0f));
        d2d_ctx_->PushAxisAlignedClip(
            D2D1::RectF(panel_rect_.left + pad_x, panel_rect_.top + pad_y - 2.0f, pre_clip_right, divider_y_),
            D2D1_ANTIALIAS_MODE_ALIASED);
        if (!state_.ja_clauses.empty() && state_.ja_active_clause >= 0 &&
            static_cast<size_t>(state_.ja_active_clause) < state_.ja_clauses.size()) {
            UINT32 pos = 0;
            for (size_t ci = 0; ci < state_.ja_clauses.size(); ++ci) {
                UINT32 clen = static_cast<UINT32>(state_.ja_clauses[ci].size());
                if (clen == 0) continue;
                UINT32 hit_cnt = 0;
                preedit_layout_->HitTestTextRange(pos, clen, panel_rect_.left + pad_x, pre_y, nullptr, 0, &hit_cnt);
                if (hit_cnt > 0) {
                    std::vector<DWRITE_HIT_TEST_METRICS> hms(hit_cnt);
                    if (SUCCEEDED(preedit_layout_->HitTestTextRange(
                            pos, clen, panel_rect_.left + pad_x, pre_y, hms.data(), hit_cnt, &hit_cnt))) {
                        bool is_act = (static_cast<int>(ci) == state_.ja_active_clause);
                        for (UINT32 hi = 0; hi < hit_cnt; ++hi) {
                            const auto& hm = hms[hi];
                            if (is_act) {
                                brush->SetColor(WithAlpha(th.accent_color, 0.16f));
                                d2d_ctx_->FillRoundedRectangle(
                                    D2D1::RoundedRect(
                                        D2D1::RectF(hm.left - 1.5f, hm.top - 1.0f, hm.left + hm.width + 1.5f, hm.top + hm.height + 1.5f),
                                        4.0f, 4.0f),
                                    brush);
                                brush->SetColor(th.accent_color);
                                d2d_ctx_->DrawLine(
                                    D2D1::Point2F(hm.left, hm.top + hm.height + 1.0f),
                                    D2D1::Point2F(hm.left + hm.width, hm.top + hm.height + 1.0f),
                                    brush, 2.0f);
                            } else {
                                brush->SetColor(WithAlpha(th.preedit_text, 0.32f));
                                d2d_ctx_->DrawLine(
                                    D2D1::Point2F(hm.left + 0.5f, hm.top + hm.height + 1.0f),
                                    D2D1::Point2F(hm.left + hm.width - 0.5f, hm.top + hm.height + 1.0f),
                                    brush, 1.0f);
                            }
                        }
                    }
                }
                pos += clen;
            }
            brush->SetColor(th.preedit_text);
        }
        d2d_ctx_->DrawTextLayout(
            D2D1::Point2F(panel_rect_.left + pad_x, pre_y),
            preedit_layout_.Get(),
            brush,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
        d2d_ctx_->PopAxisAlignedClip();
    }

    // Subtle right-side mode pill (shifted left to sit cleanly beside the settings gear button)
    D2D1_RECT_F badge_rect = D2D1::RectF(panel_rect_.right - 58.0f, panel_rect_.top + pad_y, panel_rect_.right - 34.0f, panel_rect_.top + pad_y + 22.0f);
    brush->SetColor(WithAlpha(th.accent_color, 0.14f));
    d2d_ctx_->FillRoundedRectangle(D2D1::RoundedRect(badge_rect, 5.0f, 5.0f), brush);
    brush->SetColor(th.accent_color);
    if (fmt_pill_) {
        fmt_pill_->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        d2d_ctx_->DrawText(state_.mode_badge.c_str(), static_cast<UINT32>(state_.mode_badge.size()), fmt_pill_.Get(), badge_rect, brush);
        fmt_pill_->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    }

    // Crisp vector gear button to open XingYu Studio Settings directly from candidate box
    if (settings_btn_rect_.right > settings_btn_rect_.left) {
        if (hovered_settings_btn_) {
            brush->SetColor(th.pill_hover_bg);
            d2d_ctx_->FillRoundedRectangle(D2D1::RoundedRect(settings_btn_rect_, 5.0f, 5.0f), brush);
        }
        float gx = (settings_btn_rect_.left + settings_btn_rect_.right) * 0.5f;
        float gy = (settings_btn_rect_.top + settings_btn_rect_.bottom) * 0.5f;
        brush->SetColor(hovered_settings_btn_ ? th.accent_color : th.label_color);
        d2d_ctx_->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(gx, gy), 4.0f, 4.0f), brush, 1.4f);
        d2d_ctx_->FillEllipse(D2D1::Ellipse(D2D1::Point2F(gx, gy), 1.3f, 1.3f), brush);
        for (int k = 0; k < 6; ++k) {
            float a = k * (kPi / 3.0f);
            float cs = std::cos(a), sn = std::sin(a);
            d2d_ctx_->DrawLine(
                D2D1::Point2F(gx + cs * 4.2f, gy + sn * 4.2f),
                D2D1::Point2F(gx + cs * 6.2f, gy + sn * 6.2f),
                brush, 1.5f);
        }
    }

    if (state_.ai_loading && fmt_comment_) {
        std::wstring ai_lbl = state_.ai_status.empty() ? L"AI 思考中..." : state_.ai_status;
        D2D1_RECT_F ai_rect = D2D1::RectF(panel_rect_.right - 174.0f, panel_rect_.top + pad_y, panel_rect_.right - 64.0f, panel_rect_.top + pad_y + 22.0f);
        brush->SetColor(th.accent_color);
        d2d_ctx_->DrawText(ai_lbl.c_str(), static_cast<UINT32>(ai_lbl.size()), fmt_comment_.Get(), ai_rect, brush);
    }

    if (settings_.divider_visible) {
        brush->SetColor(th.divider_color);
        d2d_ctx_->DrawLine(
            D2D1::Point2F(panel_rect_.left + pad_x, divider_y_),
            D2D1::Point2F(panel_rect_.right - pad_x, divider_y_),
            brush, 1.0f);
    }

    // Row 2: Candidates with all 5 native highlight styles (reusing cached DirectWrite layouts!)
    const float hr = std::clamp(settings_.highlight_radius, 0.0f, 16.0f);
    for (size_t i = 0; i < state_.candidates.size() && i < cand_rects_.size(); ++i) {
        const auto& c = state_.candidates[i];
        const auto& r = cand_rects_[i];
        bool is_hi = (static_cast<int>(i) == state_.highlighted_index) || (static_cast<int>(i) == hovered_cand_);

        if (is_hi) {
            D2D1_ROUNDED_RECT hrr = D2D1::RoundedRect(r, hr, hr);
            if (settings_.highlight_style == "underline") {
                brush->SetColor(WithAlpha(th.hilite_bg, 0.45f));
                d2d_ctx_->FillRoundedRectangle(hrr, brush);
                brush->SetColor(th.accent_color);
                d2d_ctx_->FillRoundedRectangle(
                    D2D1::RoundedRect(D2D1::RectF(r.left + 6.0f, r.bottom - 2.6f, r.right - 6.0f, r.bottom - 0.4f), 1.1f, 1.1f),
                    brush);
            } else if (settings_.highlight_style == "outline") {
                brush->SetColor(WithAlpha(th.hilite_bg, 0.85f));
                d2d_ctx_->FillRoundedRectangle(hrr, brush);
                brush->SetColor(th.hilite_border);
                d2d_ctx_->DrawRoundedRectangle(hrr, brush, 1.5f);
            } else if (settings_.highlight_style == "pill" || settings_.highlight_style == "block") {
                brush->SetColor(th.hilite_bg);
                d2d_ctx_->FillRoundedRectangle(hrr, brush);
                if (settings_.highlight_style == "pill") {
                    brush->SetColor(th.hilite_border);
                    d2d_ctx_->DrawRoundedRectangle(hrr, brush, 0.9f);
                }
            } else {
                // "bar": subtle tint + crisp left accent bar
                brush->SetColor(th.hilite_bg);
                d2d_ctx_->FillRoundedRectangle(hrr, brush);
                brush->SetColor(th.hilite_border);
                d2d_ctx_->DrawRoundedRectangle(hrr, brush, 1.0f);
                brush->SetColor(th.accent_color);
                d2d_ctx_->FillRoundedRectangle(
                    D2D1::RoundedRect(D2D1::RectF(r.left + 1.5f, r.top + 5.0f, r.left + 4.5f, r.bottom - 5.0f), 1.5f, 1.5f),
                    brush);
            }
        }

        float x = r.left + 8.0f;
        float row_h = r.bottom - r.top;
        if (i < cand_layouts_.size()) {
            const auto& cl = cand_layouts_[i];
            if (cl.label) {
                DWRITE_TEXT_METRICS lm{};
                cl.label->GetMetrics(&lm);
                brush->SetColor(is_hi ? th.hilite_label : th.label_color);
                d2d_ctx_->DrawTextLayout(
                    D2D1::Point2F(x, r.top + std::max(0.0f, (row_h - lm.height) * 0.5f)),
                    cl.label.Get(), brush);
                x += cl.label_w + settings_.label_spacing;
            }
            if (cl.text) {
                DWRITE_TEXT_METRICS tm{};
                cl.text->GetMetrics(&tm);
                brush->SetColor(is_hi ? th.hilite_text : th.text_color);
                d2d_ctx_->DrawTextLayout(
                    D2D1::Point2F(x, r.top + std::max(0.0f, (row_h - tm.height) * 0.5f)),
                    cl.text.Get(), brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
                x += cl.text_w + 4.0f;
            }
            if (cl.comment) {
                DWRITE_TEXT_METRICS cm{};
                cl.comment->GetMetrics(&cm);
                brush->SetColor(c.is_ai ? th.accent_color : th.comment_color);
                d2d_ctx_->DrawTextLayout(
                    D2D1::Point2F(x, r.top + std::max(0.0f, (row_h - cm.height) * 0.5f)),
                    cl.comment.Get(), brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
            }
        }
    }

    // When composing has preedit but temporarily 0 local candidates (e.g. mixed English/Shuangpin),
    // keep the candidate window visible with a clean hint instead of vanishing mid-sentence!
    if (state_.candidates.empty() && !state_.preedit.empty() && fmt_comment_) {
        std::wstring hint = state_.ai_loading
            ? L"AI 混输思考中..."
            : (settings_.ai_enabled ? L"按 Tab 启用 AI 混输 · Enter 上屏原文" : L"Enter 上屏原文");
        D2D1_RECT_F hint_rect = D2D1::RectF(
            panel_rect_.left + pad_x,
            divider_y_ + 4.0f,
            panel_rect_.right - pad_x,
            panel_rect_.bottom - pad_y);
        brush->SetColor(th.comment_color);
        d2d_ctx_->DrawText(hint.c_str(), static_cast<UINT32>(hint.size()), fmt_comment_.Get(), hint_rect, brush,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
    }

    // Floating Hover Action Micro-Toolbar (`📌置顶 | 🗑️删词 | ⬅️ | ➡️ | ↩️`)
    if (!pill_buttons_.empty()) {
        D2D1_ROUNDED_RECT prr = D2D1::RoundedRect(hover_pill_rect_, 8.0f, 8.0f);
        brush->SetColor(D2D1::ColorF(0.05f, 0.1f, 0.2f, 0.14f));
        d2d_ctx_->FillRoundedRectangle(
            D2D1::RoundedRect(D2D1::RectF(hover_pill_rect_.left, hover_pill_rect_.top + 1.5f, hover_pill_rect_.right, hover_pill_rect_.bottom + 2.0f), 8.0f, 8.0f),
            brush);
        brush->SetColor(th.pill_bg);
        d2d_ctx_->FillRoundedRectangle(prr, brush);
        brush->SetColor(th.pill_border);
        d2d_ctx_->DrawRoundedRectangle(prr, brush, 1.0f);

        for (size_t i = 0; i < pill_buttons_.size(); ++i) {
            const auto& b = pill_buttons_[i];
            if (static_cast<int>(i) == hovered_pill_btn_) {
                brush->SetColor(th.pill_hover_bg);
                d2d_ctx_->FillRoundedRectangle(D2D1::RoundedRect(b.rect, 5.0f, 5.0f), brush);
            }
            brush->SetColor(th.text_color);
            if (fmt_pill_) {
                fmt_pill_->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                d2d_ctx_->DrawText(b.label.c_str(), static_cast<UINT32>(b.label.size()), fmt_pill_.Get(), b.rect, brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
                fmt_pill_->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            }
        }
    }

    HRESULT hr_end = d2d_ctx_->EndDraw();
    HRESULT hr_pres = SUCCEEDED(hr_end) ? swap_chain_->Present(0, 0) : hr_end;
    HRESULT hr_commit = S_OK;
    // W11: Only clear dcomp_dirty_ when DirectComposition Commit() actually succeeds!
    if (SUCCEEDED(hr_end) && SUCCEEDED(hr_pres) && dcomp_dirty_ && dcomp_dev_) {
        hr_commit = dcomp_dev_->Commit();
        if (SUCCEEDED(hr_commit)) {
            dcomp_dirty_ = false;
        }
    }
    if (hr_end == D2DERR_RECREATE_TARGET ||
        hr_end == DXGI_ERROR_DEVICE_REMOVED ||
        hr_end == DXGI_ERROR_DEVICE_RESET ||
        hr_pres == DXGI_ERROR_DEVICE_REMOVED ||
        hr_pres == DXGI_ERROR_DEVICE_RESET ||
        hr_pres == DXGI_ERROR_DEVICE_HUNG ||
        hr_commit == DCOMPOSITION_ERROR_WINDOW_ALREADY_COMPOSED ||
        FAILED(hr_commit)) {
        static thread_local bool recovering = false;
        if (!recovering) {
            recovering = true;
            ReleaseDeviceResources();
            bool ok = false;
            if (InitDeviceResources() && state_.is_composing) {
                last_render_ok_ = true;
                int w = 0, h = 0;
                ComputeLayout(w, h);
                if (RebuildSwapChain(w, h) && Render()) {
                    MoveNearCaret(caret_rect_);
                    ok = last_render_ok_;
                }
            }
            recovering = false;
            return ok;
        }
    }
    return SUCCEEDED(hr_end) && SUCCEEDED(hr_pres) && SUCCEEDED(hr_commit);
}

void CandidateWindow::UpdateState(const RenderState& state) {
    bool cands_changed = (state_.raw_input != state.raw_input ||
        state_.candidates.size() != state.candidates.size());
    if (!cands_changed) {
        for (size_t i = 0; i < state.candidates.size(); ++i) {
            if (state_.candidates[i].raw_text_utf8 != state.candidates[i].raw_text_utf8) {
                cands_changed = true;
                break;
            }
        }
    }
    state_ = state;
    if (!state_.is_composing || (state_.candidates.empty() && state_.preedit.empty())) {
        Hide();
        return;
    }
    // W13: Reset hover micro-toolbar & pointer press binding whenever candidates reorder or page changes
    if (cands_changed || hover_toolbar_cand_ >= static_cast<int>(state_.candidates.size())) {
        hover_toolbar_cand_ = -1;
        hovered_pill_btn_ = -1;
        press_kind_ = PressKind::None;
    }
    // W09 / UI02: Initialize render-ok flag BEFORE rendering so nested WM_DPICHANGED failure
    // inside device recovery or MoveNearCaret propagates cleanly and is never overwritten!
    last_render_ok_ = true;
    render_failed_notified_ = false;
    if (!d2d_ctx_ || !dcomp_visual_ || !dcomp_dev_) {
        if (!hwnd_ || !InitDeviceResources()) {
            last_render_ok_ = false;
            Hide();
            return;
        }
    }
    int w = 0, h = 0;
    ComputeLayout(w, h);
    // W11: Only publish visible interactive state AFTER swap-chain & Present/Commit succeed!
    if (!RebuildSwapChain(w, h) || !Render() || !last_render_ok_) {
        last_render_ok_ = false;
        cand_rects_.clear();
        pill_buttons_.clear();
        if (visible_ && hwnd_) {
            ShowWindow(hwnd_, SW_HIDE);
            visible_ = false;
        }
        return;
    }
    rendered_dpi_ = dpi_;
    MoveNearCaret(caret_rect_);
    // WIN14: If MoveNearCaret moved onto a different-DPI monitor while hidden (WM_DPICHANGED updated dpi_
    // without re-rendering while hidden), rebuild layout & render at the new DPI BEFORE ShowWindow!
    if (dpi_ != rendered_dpi_) {
        ComputeLayout(w, h);
        if (!RebuildSwapChain(w, h) || !Render() || !last_render_ok_) {
            last_render_ok_ = false;
            cand_rects_.clear();
            pill_buttons_.clear();
            if (visible_ && hwnd_) {
                ShowWindow(hwnd_, SW_HIDE);
                visible_ = false;
            }
            return;
        }
        rendered_dpi_ = dpi_;
        last_pos_x_ = INT_MIN;
        MoveNearCaret(caret_rect_);
    }
    // UI02: If MoveNearCaret synchronously triggered WM_DPICHANGED and its render failed,
    // NEVER resurrect visible_=true or cancel the scheduled recovery retry!
    if (!last_render_ok_) {
        return;
    }
    if (!visible_) {
        SetWindowPos(hwnd_, HWND_TOPMOST, 0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOREDRAW);
        visible_ = true;
    }
}

void CandidateWindow::MoveNearCaret(const RECT& caret_rect) {
    if (caret_rect.left != 0 || caret_rect.top != 0 || caret_rect.right != 0 || caret_rect.bottom != 0) {
        caret_rect_ = caret_rect;
    } else if (caret_rect_.left == 0 && caret_rect_.top == 0 && caret_rect_.right == 0 && caret_rect_.bottom == 0) {
        POINT pt{};
        if (GetCursorPos(&pt)) {
            caret_rect_ = { pt.x, pt.y, pt.x + 2, pt.y + 24 };
        }
    }
    if (!hwnd_ || win_w_ <= 0 || win_h_ <= 0) return;

    float scale = static_cast<float>(dpi_) / 96.0f;
    int top_reserve_px = settings_.hover_toolbar_enabled ? static_cast<int>(std::ceil((kPillHeight + kPillGap) * scale)) : 0;
    int x = caret_rect_.left - static_cast<int>(kOuterPad * scale);
    int y = caret_rect_.bottom + 4 - top_reserve_px;

    HMONITOR mon = MonitorFromRect(&caret_rect_, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{ sizeof(mi) };
    if (GetMonitorInfoW(mon, &mi)) {
        if (x + win_w_ > mi.rcWork.right) x = mi.rcWork.right - win_w_;
        if (x < mi.rcWork.left) x = mi.rcWork.left;
        if (y + win_h_ > mi.rcWork.bottom) y = caret_rect_.top - win_h_ - 4;
        if (y < mi.rcWork.top) y = mi.rcWork.top;
    }
    if (x != last_pos_x_ || y != last_pos_y_ || win_w_ != last_pos_w_ || win_h_ != last_pos_h_) {
        SetWindowPos(hwnd_, HWND_TOPMOST, x, y, win_w_, win_h_, SWP_NOACTIVATE | SWP_NOREDRAW);
        last_pos_x_ = x;
        last_pos_y_ = y;
        last_pos_w_ = win_w_;
        last_pos_h_ = win_h_;
    }
}

void CandidateWindow::Hide() {
    // W15: Clear composing state on Hide so subsequent SetSettings() never resurrects a hidden window
    state_.is_composing = false;
    state_.candidates.clear();
    cand_rects_.clear();
    cand_layouts_.clear();
    preedit_layout_.Reset();
    pill_buttons_.clear();
    settings_btn_rect_ = {};
    hovered_cand_ = -1;
    hover_toolbar_cand_ = -1;
    hovered_pill_btn_ = -1;
    hovered_settings_btn_ = false;
    press_kind_ = PressKind::None;
    visible_ = false;
    last_pos_x_ = INT_MIN;
    last_pos_y_ = INT_MIN;
    last_pos_w_ = 0;
    last_pos_h_ = 0;
    if (hwnd_) {
        KillTimer(hwnd_, kHoverTimerId);
        KillTimer(hwnd_, kHidePillTimerId);
        ShowWindow(hwnd_, SW_HIDE);
    }
    // P2-01 + WIN15 + R2-15: Detach from DirectComposition visual and Commit() BEFORE releasing oversized swap-chain (>1024x512);
    // if either COM call fails, tear down device resources completely so DComp never retains the large surface!
    if (swap_chain_ && static_cast<int64_t>(cap_w_) * static_cast<int64_t>(cap_h_) > (1024LL * 512LL)) {
        HRESULT hr_unbind = dcomp_visual_ ? dcomp_visual_->SetContent(nullptr) : S_OK;
        HRESULT hr_commit = dcomp_dev_ ? dcomp_dev_->Commit() : S_OK;
        if (FAILED(hr_unbind) || FAILED(hr_commit)) {
            ReleaseDeviceResources();
        } else {
            if (d2d_ctx_) d2d_ctx_->SetTarget(nullptr);
            swap_chain_.Reset();
            cap_w_ = 0;
            cap_h_ = 0;
            dcomp_dirty_ = true;
        }
    }
}

LRESULT CALLBACK CandidateWindow::WndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    CandidateWindow* self = nullptr;
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
        self = reinterpret_cast<CandidateWindow*>(cs->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
        self->hwnd_ = hwnd;
    } else {
        self = reinterpret_cast<CandidateWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    }
    return self ? self->HandleMessage(msg, wp, lp) : DefWindowProcW(hwnd, msg, wp, lp);
}

LRESULT CandidateWindow::HandleMessage(UINT msg, WPARAM wp, LPARAM lp) {
    float scale = static_cast<float>(dpi_) / 96.0f;
    switch (msg) {
    case WM_MOUSEACTIVATE:
        return MA_NOACTIVATE;

    case WM_NCHITTEST: {
        // P1-05: Pass clicks through transparent outer padding & top hover-pill reserve strip to host app!
        POINT pt{ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) };
        ScreenToClient(hwnd_, &pt);
        float x = pt.x / scale;
        float y = pt.y / scale;
        if (PtInRectF(panel_rect_, x, y) ||
            (!pill_buttons_.empty() && PtInRectF(hover_pill_rect_, x, y))) {
            return HTCLIENT;
        }
        return HTTRANSPARENT;
    }

    case WM_CAPTURECHANGED:
    case WM_CANCELMODE:
        press_kind_ = PressKind::None;
        return 0;

    case WM_DPICHANGED: {
        UINT new_dpi = HIWORD(wp);
        if (new_dpi == 0) new_dpi = 96;
        dpi_ = new_dpi;
        if (d2d_ctx_) {
            d2d_ctx_->SetDpi(static_cast<float>(dpi_), static_cast<float>(dpi_));
        }
        if (in_dpi_change_ || !visible_ || !state_.is_composing) {
            last_pos_x_ = INT_MIN;
            return 0;
        }
        in_dpi_change_ = true;
        int w = 0, h = 0;
        ComputeLayout(w, h);
        // W11: Only keep interactive hit targets if swap-chain rebuild & Present/Commit succeed!
        if (!RebuildSwapChain(w, h) || !Render()) {
            bool was_composing = state_.is_composing;
            last_render_ok_ = false;
            cand_rects_.clear();
            pill_buttons_.clear();
            press_kind_ = PressKind::None;
            if (visible_ && hwnd_) {
                ShowWindow(hwnd_, SW_HIDE);
                visible_ = false;
            }
            in_dpi_change_ = false;
            if (was_composing && on_render_failed) {
                render_failed_notified_ = true;
                on_render_failed();
            }
            return 0;
        }
        rendered_dpi_ = dpi_;
        last_pos_x_ = INT_MIN;
        MoveNearCaret(caret_rect_);
        in_dpi_change_ = false;
        return 0;
    }

    case WM_MOUSEMOVE: {
        if (!tracking_mouse_) {
            TRACKMOUSEEVENT tme{ sizeof(tme), TME_LEAVE, hwnd_, 0 };
            TrackMouseEvent(&tme);
            tracking_mouse_ = true;
        }
        float x = GET_X_LPARAM(lp) / scale;
        float y = GET_Y_LPARAM(lp) / scale;

        // 1. Check hover micro-toolbar buttons first
        int new_pill_btn = -1;
        bool in_pill = !pill_buttons_.empty() && PtInRectF(hover_pill_rect_, x, y);
        if (in_pill) {
            KillTimer(hwnd_, kHidePillTimerId);
            for (size_t i = 0; i < pill_buttons_.size(); ++i) {
                if (PtInRectF(pill_buttons_[i].rect, x, y)) {
                    new_pill_btn = static_cast<int>(i);
                    break;
                }
            }
            if (new_pill_btn != hovered_pill_btn_) {
                hovered_pill_btn_ = new_pill_btn;
                if (!Render()) {
                    bool was_composing = state_.is_composing;
                    cand_rects_.clear();
                    pill_buttons_.clear();
                    press_kind_ = PressKind::None;
                    Hide();
                    if (was_composing && on_render_failed) on_render_failed();
                }
            }
            return 0;
        }
        if (hovered_pill_btn_ != -1) {
            hovered_pill_btn_ = -1;
            if (!Render()) {
                bool was_composing = state_.is_composing;
                cand_rects_.clear();
                pill_buttons_.clear();
                press_kind_ = PressKind::None;
                Hide();
                if (was_composing && on_render_failed) on_render_failed();
            }
        }

        // 1.5 Check top-right Settings gear button
        bool in_settings = (settings_btn_rect_.right > settings_btn_rect_.left) && PtInRectF(settings_btn_rect_, x, y);
        if (in_settings != hovered_settings_btn_) {
            hovered_settings_btn_ = in_settings;
            if (!Render()) {
                bool was_composing = state_.is_composing;
                cand_rects_.clear();
                pill_buttons_.clear();
                press_kind_ = PressKind::None;
                Hide();
                if (was_composing && on_render_failed) on_render_failed();
                return 0;
            }
        }

        // 2. Check candidate items
        int new_cand = -1;
        for (size_t i = 0; i < cand_rects_.size(); ++i) {
            if (PtInRectF(cand_rects_[i], x, y)) {
                new_cand = static_cast<int>(i);
                break;
            }
        }
        if (new_cand != hovered_cand_) {
            hovered_cand_ = new_cand;
            KillTimer(hwnd_, kHoverTimerId);
            bool new_cand_native = (new_cand >= 0 && new_cand < static_cast<int>(state_.candidates.size()) &&
                                    state_.candidates[new_cand].is_native);
            if (new_cand_native && settings_.hover_toolbar_enabled) {
                KillTimer(hwnd_, kHidePillTimerId);
                SetTimer(hwnd_, kHoverTimerId, settings_.hover_delay_ms, nullptr);
            } else if (hover_toolbar_cand_ >= 0) {
                SetTimer(hwnd_, kHidePillTimerId, 260, nullptr);
            }
            if (!Render()) {
                bool was_composing = state_.is_composing;
                cand_rects_.clear();
                pill_buttons_.clear();
                press_kind_ = PressKind::None;
                Hide();
                if (was_composing && on_render_failed) on_render_failed();
            }
        }
        return 0;
    }

    case WM_TIMER:
        if (wp == kHoverTimerId) {
            KillTimer(hwnd_, kHoverTimerId);
            if (hovered_cand_ >= 0 &&
                hovered_cand_ < static_cast<int>(state_.candidates.size()) &&
                state_.candidates[hovered_cand_].is_native &&
                hovered_cand_ != hover_toolbar_cand_) {
                // W13: Cancel armed toolbar-button press or different-candidate press, while preserving
                // a valid pointer press held on the same candidate item!
                if (press_kind_ == PressKind::Pill ||
                    (press_kind_ == PressKind::Candidate && press_cand_idx_ != hovered_cand_)) {
                    press_kind_ = PressKind::None;
                }
                hover_toolbar_cand_ = hovered_cand_;
                int w = 0, h = 0;
                ComputeLayout(w, h);
                if (!RebuildSwapChain(w, h) || !Render()) {
                    bool was_composing = state_.is_composing;
                    cand_rects_.clear();
                    pill_buttons_.clear();
                    press_kind_ = PressKind::None;
                    Hide();
                    if (was_composing && on_render_failed) on_render_failed();
                } else {
                    MoveNearCaret(caret_rect_);
                }
            }
        } else if (wp == kHidePillTimerId) {
            KillTimer(hwnd_, kHidePillTimerId);
            if (hovered_cand_ < 0 && hovered_pill_btn_ < 0 && hover_toolbar_cand_ >= 0) {
                if (press_kind_ == PressKind::Pill) {
                    press_kind_ = PressKind::None;
                }
                hover_toolbar_cand_ = -1;
                int w = 0, h = 0;
                ComputeLayout(w, h);
                if (!RebuildSwapChain(w, h) || !Render()) {
                    bool was_composing = state_.is_composing;
                    cand_rects_.clear();
                    pill_buttons_.clear();
                    press_kind_ = PressKind::None;
                    Hide();
                    if (was_composing && on_render_failed) on_render_failed();
                } else {
                    MoveNearCaret(caret_rect_);
                }
            }
        }
        return 0;

    case WM_MOUSELEAVE:
        tracking_mouse_ = false;
        hovered_cand_ = -1;
        hovered_pill_btn_ = -1;
        hovered_settings_btn_ = false;
        press_kind_ = PressKind::None;
        if (hover_toolbar_cand_ >= 0) {
            SetTimer(hwnd_, kHidePillTimerId, 200, nullptr);
        }
        if (visible_ && !Render() && state_.is_composing) {
            Hide();
            if (on_render_failed) on_render_failed();
        }
        return 0;

    case WM_LBUTTONDOWN: {
        // W13: Bind exact rendered target identity & revision on press so async updates between down/up never act on the wrong candidate!
        press_kind_ = PressKind::None;
        float x = GET_X_LPARAM(lp) / scale;
        float y = GET_Y_LPARAM(lp) / scale;
        for (const auto& b : pill_buttons_) {
            if (PtInRectF(b.rect, x, y)) {
                if (hover_toolbar_cand_ >= 0 &&
                    hover_toolbar_cand_ < static_cast<int>(state_.candidates.size())) {
                    const auto& target_c = state_.candidates[hover_toolbar_cand_];
                    press_kind_ = PressKind::Pill;
                    press_cand_idx_ = hover_toolbar_cand_;
                    press_native_rank_ = target_c.native_rank;
                    press_rev_ = state_.revision;
                    press_action_ = b.action;
                    press_schema_id_ = state_.schema_id;
                    press_raw_input_ = state_.raw_input;
                    press_word_utf8_ = target_c.raw_text_utf8;
                    press_neighbor_utf8_.clear();
                    if (b.action == "up") {
                        press_neighbor_utf8_ = !target_c.prev_word_utf8.empty()
                            ? target_c.prev_word_utf8
                            : (hover_toolbar_cand_ > 0 ? state_.candidates[hover_toolbar_cand_ - 1].raw_text_utf8 : "");
                    } else if (b.action == "down") {
                        press_neighbor_utf8_ = !target_c.next_word_utf8.empty()
                            ? target_c.next_word_utf8
                            : (hover_toolbar_cand_ + 1 < static_cast<int>(state_.candidates.size()) ? state_.candidates[hover_toolbar_cand_ + 1].raw_text_utf8 : "");
                    }
                }
                return 0;
            }
        }
        if (settings_btn_rect_.right > settings_btn_rect_.left && PtInRectF(settings_btn_rect_, x, y)) {
            press_kind_ = PressKind::SettingsBtn;
            return 0;
        }
        for (size_t i = 0; i < cand_rects_.size() && i < state_.candidates.size(); ++i) {
            if (PtInRectF(cand_rects_[i], x, y)) {
                press_kind_ = PressKind::Candidate;
                press_cand_idx_ = static_cast<int>(i);
                press_rev_ = state_.revision;
                press_word_utf8_ = state_.candidates[i].raw_text_utf8;
                return 0;
            }
        }
        return 0;
    }

    case WM_LBUTTONUP: {
        float x = GET_X_LPARAM(lp) / scale;
        float y = GET_Y_LPARAM(lp) / scale;
        PressKind kind = press_kind_;
        press_kind_ = PressKind::None;
        if (kind == PressKind::Pill) {
            for (const auto& b : pill_buttons_) {
                if (b.action == press_action_ && PtInRectF(b.rect, x, y)) {
                    // W13: Require current hover_toolbar_cand_ == press_cand_idx_ so switching targets never fires on old candidate!
                    if (on_hover_action &&
                        hover_toolbar_cand_ == press_cand_idx_ &&
                        state_.revision == press_rev_ &&
                        press_cand_idx_ >= 0 &&
                        press_cand_idx_ < static_cast<int>(state_.candidates.size()) &&
                        state_.candidates[press_cand_idx_].raw_text_utf8 == press_word_utf8_) {
                        HoverActionEvent ev{};
                        ev.action = press_action_;
                        ev.candidate_index = press_cand_idx_;
                        ev.native_rank = press_native_rank_;
                        ev.rendered_revision = press_rev_;
                        ev.schema_id = press_schema_id_;
                        ev.raw_input = press_raw_input_;
                        ev.word_utf8 = press_word_utf8_;
                        ev.neighbor_utf8 = press_neighbor_utf8_;
                        on_hover_action(ev);
                    }
                    return 0;
                }
            }
            return 0;
        }
        if (kind == PressKind::SettingsBtn) {
            if (settings_btn_rect_.right > settings_btn_rect_.left && PtInRectF(settings_btn_rect_, x, y)) {
                if (on_open_settings) on_open_settings();
            }
            return 0;
        }
        if (kind == PressKind::Candidate) {
            for (size_t i = 0; i < cand_rects_.size() && i < state_.candidates.size(); ++i) {
                if (static_cast<int>(i) == press_cand_idx_ && PtInRectF(cand_rects_[i], x, y)) {
                    if (on_select_candidate &&
                        state_.revision == press_rev_ &&
                        state_.candidates[i].raw_text_utf8 == press_word_utf8_) {
                        on_select_candidate(static_cast<int>(i), press_rev_);
                    }
                    return 0;
                }
            }
        }
        return 0;
    }

    case WM_MOUSEWHEEL: {
        short delta = GET_WHEEL_DELTA_WPARAM(wp);
        if (delta != 0 && on_scroll_page && state_.is_composing) {
            if ((wheel_accum_ > 0 && delta < 0) || (wheel_accum_ < 0 && delta > 0)) {
                wheel_accum_ = 0;
            }
            wheel_accum_ += delta;
            while (wheel_accum_ >= WHEEL_DELTA) {
                wheel_accum_ -= WHEEL_DELTA;
                on_scroll_page(-1);
            }
            while (wheel_accum_ <= -WHEEL_DELTA) {
                wheel_accum_ += WHEEL_DELTA;
                on_scroll_page(1);
            }
        } else {
            wheel_accum_ = 0;
        }
        return 0;
    }
    }
    return DefWindowProcW(hwnd_, msg, wp, lp);
}

} // namespace xingyu::ui
