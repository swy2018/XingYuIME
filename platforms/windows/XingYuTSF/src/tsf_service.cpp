#include "tsf_service.h"
#include <inputscope.h>
#include <algorithm>
#include <cstring>
#include <memory>
#include <new>
#include <vector>

namespace xingyu::tsf {

namespace {

constexpr DWORD kPipeTimeoutMs = 2500;
constexpr DWORD kPipePollTimeoutMs = 1200;
constexpr uint32_t kMaxIpcStringBytes = xingyu::ipc::kMaxIpcPayloadBytes;
constexpr UINT_PTR kAiPollTimerId = 301;
constexpr ULONGLONG kMaxShiftTapMs = 450;
constexpr const wchar_t* kPollWndClass = L"XingYuTsfAiPollV2";
const UINT g_wm_drain_commit = RegisterWindowMessageW(L"XingYuIME_DrainPendingCommit_v1");
// Official Windows SDK GUID_PROP_INPUTSCOPE (InputScope.h)
constexpr GUID kGuidPropInputScope = {
    0x1713dd5a, 0x68e7, 0x4a5b, { 0x9a, 0xf6, 0x59, 0x2a, 0x59, 0x5c, 0x77, 0x8d }
};

std::atomic<uint32_t> g_session_seed{ 1 };

std::wstring Utf8ToWide(const std::string& s) {
    if (s.empty()) return {};
    int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
    if (n <= 0) return {};
    std::wstring w(n, L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), w.data(), n);
    return w;
}

std::string WideToUtf8(const std::wstring& s) {
    if (s.empty()) return {};
    int n = WideCharToMultiByte(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0, nullptr, nullptr);
    if (n <= 0) return {};
    std::string out(n, '\0');
    WideCharToMultiByte(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), n, nullptr, nullptr);
    return out;
}

std::string DetectCurrentProcessBasenameUtf8() {
    wchar_t path[MAX_PATH]{};
    DWORD len = GetModuleFileNameW(nullptr, path, MAX_PATH);
    if (len == 0 || len >= MAX_PATH) return {};
    std::wstring full(path, len);
    auto pos = full.find_last_of(L"\\/");
    std::wstring base = (pos == std::wstring::npos) ? full : full.substr(pos + 1);
    return WideToUtf8(base);
}

UINT NormalizeShiftVk(UINT vk, LPARAM lParam) {
    if (vk == VK_LSHIFT || vk == VK_RSHIFT) return vk;
    if (vk == VK_SHIFT) {
        UINT scan = static_cast<UINT>((lParam >> 16) & 0xFF);
        UINT mapped = MapVirtualKeyW(scan, MAPVK_VSC_TO_VK_EX);
        return (mapped == VK_RSHIFT) ? VK_RSHIFT : VK_LSHIFT;
    }
    return 0;
}

int32_t VkToX11Keycode(UINT vk, LPARAM lParam, const BYTE key_state[256], int32_t& out_mask, bool is_up) {
    out_mask = 0;
    if ((key_state[VK_LWIN] & 0x80) || (key_state[VK_RWIN] & 0x80) || vk == VK_LWIN || vk == VK_RWIN) {
        return 0;
    }
    if (key_state[VK_SHIFT] & 0x80) out_mask |= (1 << 0);
    if (key_state[VK_CAPITAL] & 0x01) out_mask |= (1 << 1);
    if (key_state[VK_CONTROL] & 0x80) out_mask |= (1 << 2);
    if (key_state[VK_MENU] & 0x80) out_mask |= (1 << 3);
    if (is_up) out_mask |= (1 << 30);

    UINT scan = static_cast<UINT>((lParam >> 16) & 0xFF);
    bool extended = (lParam & (1LL << 24)) != 0;

    if (vk == VK_SHIFT) {
        UINT mapped = MapVirtualKeyW(scan, MAPVK_VSC_TO_VK_EX);
        return (mapped == VK_RSHIFT) ? 0xFFE2 : 0xFFE1;
    }
    if (vk == VK_CONTROL) return extended ? 0xFFE4 : 0xFFE3;
    if (vk == VK_MENU) return extended ? 0xFFEA : 0xFFE9;

    switch (vk) {
    case VK_BACK: return 0xFF08;
    case VK_TAB: return 0xFF09;
    case VK_RETURN: return 0xFF0D;
    case VK_ESCAPE: return 0xFF1B;
    case VK_SPACE: return 0x20;
    case VK_PRIOR: return 0xFF55;
    case VK_NEXT: return 0xFF56;
    case VK_END: return 0xFF57;
    case VK_HOME: return 0xFF50;
    case VK_LEFT: return 0xFF51;
    case VK_UP: return 0xFF52;
    case VK_RIGHT: return 0xFF53;
    case VK_DOWN: return 0xFF54;
    case VK_DELETE: return 0xFFFF;
    case VK_LSHIFT: return 0xFFE1;
    case VK_RSHIFT: return 0xFFE2;
    case VK_LCONTROL: return 0xFFE3;
    case VK_RCONTROL: return 0xFFE4;
    case VK_LMENU: return 0xFFE9;
    case VK_RMENU: return 0xFFEA;
    default: break;
    }

    if (vk >= VK_F1 && vk <= VK_F12) {
        return 0xFFBE + static_cast<int32_t>(vk - VK_F1);
    }

    BYTE clean_state[256];
    std::memcpy(clean_state, key_state, 256);
    clean_state[VK_CONTROL] = 0;
    clean_state[VK_LCONTROL] = 0;
    clean_state[VK_RCONTROL] = 0;
    clean_state[VK_MENU] = 0;
    clean_state[VK_LMENU] = 0;
    clean_state[VK_RMENU] = 0;

    WCHAR buf[4]{};
    HKL hkl = GetKeyboardLayout(0);
    // Flag 0x4 preserves host thread dead-key keyboard buffer state
    int rc = ToUnicodeEx(vk, scan, clean_state, buf, 4, 0x4, hkl);
    if (rc == 1) {
        return static_cast<int32_t>(buf[0]);
    }
    return 0;
}

bool IsChinesePunctVk(UINT vk, bool shift) {
    if (!shift) {
        return vk == VK_OEM_COMMA || vk == VK_OEM_PERIOD || vk == VK_OEM_1 ||
               vk == VK_OEM_2 || vk == VK_OEM_4 || vk == VK_OEM_6 ||
               vk == VK_OEM_7 || vk == VK_OEM_5;
    }
    return vk == '1' || vk == '4' || vk == '6' || vk == '9' || vk == '0' ||
           vk == VK_OEM_1 || vk == VK_OEM_2 || vk == VK_OEM_7 ||
           vk == VK_OEM_COMMA || vk == VK_OEM_PERIOD || vk == VK_OEM_MINUS;
}

enum class ScopeQueryResult {
    NonSensitive,
    Sensitive,
    Failed,
};

class CheckInputScopeEditSession final : public ITfEditSession {
public:
    CheckInputScopeEditSession(ITfContext* ctx, ScopeQueryResult& out_res)
        : ctx_(ctx), out_res_(out_res) {
        ++g_dll_ref_count;
        if (ctx_) ctx_->AddRef();
    }
    ~CheckInputScopeEditSession() {
        if (ctx_) ctx_->Release();
        --g_dll_ref_count;
    }
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_ITfEditSession)) {
            *ppv = static_cast<ITfEditSession*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++ref_; }
    STDMETHODIMP_(ULONG) Release() override {
        ULONG r = --ref_;
        if (r == 0) delete this;
        return r;
    }
    STDMETHODIMP DoEditSession(TfEditCookie ec) override {
        if (!ctx_) { out_res_ = ScopeQueryResult::Failed; return S_OK; }
        TF_SELECTION sel{};
        ULONG fetched = 0;
        HRESULT hr_sel = ctx_->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &sel, &fetched);
        if (FAILED(hr_sel) || fetched != 1 || !sel.range) {
            out_res_ = ScopeQueryResult::Failed;
            return S_OK;
        }
        ITfReadOnlyProperty* prop = nullptr;
        HRESULT hr_prop = ctx_->GetAppProperty(kGuidPropInputScope, &prop);
        // W06: Missing or unsupported InputScope -> Failed (maps to ContextSensitivity::Unverified, blocking Tab AI!)
        if (FAILED(hr_prop) || hr_prop == S_FALSE || !prop) {
            out_res_ = ScopeQueryResult::Failed;
            sel.range->Release();
            return S_OK;
        }
        VARIANT var{};
        VariantInit(&var);
        HRESULT hr_val = prop->GetValue(ec, sel.range, &var);
        // W06: S_FALSE (non-uniform/mixed values across range) or VT_EMPTY (unset scope) -> Unverified
        if (hr_val == S_OK && var.vt == VT_UNKNOWN && var.punkVal) {
            ITfInputScope* scope = nullptr;
            if (SUCCEEDED(var.punkVal->QueryInterface(IID_ITfInputScope, reinterpret_cast<void**>(&scope))) && scope) {
                InputScope* scopes = nullptr;
                UINT count = 0;
                if (SUCCEEDED(scope->GetInputScopes(&scopes, &count)) && count > 0) {
                    bool is_sens = false;
                    for (UINT i = 0; i < count; ++i) {
                        InputScope sc = scopes[i];
                        // W06: Use real official Windows SDK PIN & password InputScope enum constants!
                        if (sc == IS_PASSWORD || sc == IS_PRIVATE || sc == IS_NUMERIC_PASSWORD ||
                            sc == IS_NUMERIC_PIN || sc == IS_ALPHANUMERIC_PIN || sc == IS_ALPHANUMERIC_PIN_SET) {
                            is_sens = true;
                            break;
                        }
                    }
                    if (scopes) CoTaskMemFree(scopes);
                    out_res_ = is_sens ? ScopeQueryResult::Sensitive : ScopeQueryResult::NonSensitive;
                } else {
                    if (scopes) CoTaskMemFree(scopes);
                    out_res_ = ScopeQueryResult::Failed;
                }
                scope->Release();
            } else {
                out_res_ = ScopeQueryResult::Failed;
            }
        } else {
            out_res_ = ScopeQueryResult::Failed;
        }
        VariantClear(&var);
        prop->Release();
        sel.range->Release();
        return S_OK;
    }

private:
    std::atomic<ULONG> ref_{ 1 };
    ITfContext* ctx_ = nullptr;
    ScopeQueryResult& out_res_;
};

// TSF03: Terminates a SPECIFIC AddRef'd ITfComposition regardless of subsequent epoch increments
// so async cleanup never abandons a zombie host composition.
class EndSpecificCompositionEditSession final : public ITfEditSession {
public:
    EndSpecificCompositionEditSession(
        XingYuTextService* svc, ITfContext* ctx, ITfComposition* target_comp,
        uint32_t expected_epoch, std::wstring text, bool skip_set_text = false,
        std::shared_ptr<bool> out_executed = nullptr, bool is_async = false, uint64_t async_id = 0,
        bool resume_pump_on_end = false)
        : svc_(svc), ctx_(ctx), target_comp_(target_comp), expected_epoch_(expected_epoch),
          text_(std::move(text)), skip_set_text_(skip_set_text),
          out_executed_(std::move(out_executed)), is_async_(is_async), async_id_(async_id),
          resume_pump_on_end_(resume_pump_on_end) {
        ++g_dll_ref_count;
        if (svc_) svc_->AddRef();
        if (ctx_) ctx_->AddRef();
        if (target_comp_) target_comp_->AddRef();
    }
    ~EndSpecificCompositionEditSession() {
        // W07/W08-A: If TSF destroyed the context without invoking DoEditSession, unblock inflight queue!
        if (resume_pump_on_end_ && async_id_ != 0 && !completed_ && svc_) {
            svc_->OnAsyncPendingEndAbandoned(target_comp_, async_id_);
        } else if (is_async_ && async_id_ != 0 && !completed_ && svc_) {
            svc_->OnAsyncCommitAbandoned(async_id_);
        }
        if (target_comp_) target_comp_->Release();
        if (ctx_) ctx_->Release();
        if (svc_) svc_->Release();
        --g_dll_ref_count;
    }
    void MarkCancelled() { completed_ = true; }
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_ITfEditSession)) {
            *ppv = static_cast<ITfEditSession*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++ref_; }
    STDMETHODIMP_(ULONG) Release() override {
        ULONG r = --ref_;
        if (r == 0) delete this;
        return r;
    }
    STDMETHODIMP DoEditSession(TfEditCookie ec) override {
        if (!svc_ || !ctx_ || !target_comp_) return E_INVALIDARG;
        // W07: Dedicated path for pending-end cleanup (`skip_set_text_ == true`).
        // Ignore stale callbacks whose composition is already cleared so a late failure NEVER re-registers it!
        if (skip_set_text_) {
            if (!svc_->IsPendingEndComposition(target_comp_)) {
                if (resume_pump_on_end_) {
                    completed_ = true;
                    svc_->OnAsyncPendingEndCompleted(target_comp_, async_id_, true);
                }
                return S_OK;
            }
            HRESULT hr_end = target_comp_->EndComposition(ec);
            if (SUCCEEDED(hr_end)) {
                svc_->ClearCompositionRef(target_comp_);
                svc_->ClearPendingEndComposition(target_comp_);
            }
            if (resume_pump_on_end_) {
                completed_ = true;
                svc_->OnAsyncPendingEndCompleted(target_comp_, async_id_, SUCCEEDED(hr_end));
            }
            return hr_end;
        }

        // W08-B: On stale async commit, ONLY call EndComposition after verifying GetRange & SetText(L"")
        // succeeded so uncommitted raw pinyin is never left behind as permanent body text!
        bool stale_async = is_async_ && !svc_->IsEpochCurrent(expected_epoch_);
        HRESULT hr_text = S_OK;
        bool stale_cleared = true;
        if (stale_async) {
            stale_cleared = false;
            ITfRange* range = nullptr;
            if (SUCCEEDED(target_comp_->GetRange(&range)) && range) {
                hr_text = range->SetText(ec, 0, L"", 0);
                stale_cleared = SUCCEEDED(hr_text);
                range->Release();
            } else {
                hr_text = E_FAIL;
            }
        } else {
            ITfRange* range = nullptr;
            if (SUCCEEDED(target_comp_->GetRange(&range)) && range) {
                hr_text = range->SetText(ec, 0, text_.c_str(), static_cast<LONG>(text_.size()));
                if (SUCCEEDED(hr_text)) {
                    range->Collapse(ec, TF_ANCHOR_END);
                    TF_SELECTION sel{};
                    sel.range = range;
                    sel.style.ase = TF_AE_NONE;
                    sel.style.fInterimChar = FALSE;
                    ctx_->SetSelection(ec, 1, &sel);
                }
                range->Release();
            } else {
                hr_text = E_FAIL;
            }
        }
        HRESULT hr_end = E_FAIL;
        if (!stale_async || stale_cleared) {
            hr_end = target_comp_->EndComposition(ec);
        }
        if (SUCCEEDED(hr_end)) {
            svc_->ClearCompositionRef(target_comp_);
            svc_->ClearPendingEndComposition(target_comp_);
        } else if (SUCCEEDED(hr_text) && !text_.empty()) {
            svc_->ClearCompositionRef(target_comp_);
            svc_->SetPendingEndComposition(target_comp_, ctx_);
        }
        bool ok = !stale_async && SUCCEEDED(hr_text);
        if (out_executed_) *out_executed_ = ok;
        if (is_async_ && !text_.empty()) {
            completed_ = true;
            svc_->OnAsyncCommitCompleted(ctx_, expected_epoch_, async_id_, ok, text_);
        }
        return FAILED(hr_text) ? hr_text : hr_end;
    }

private:
    std::atomic<ULONG> ref_{ 1 };
    XingYuTextService* svc_ = nullptr;
    ITfContext* ctx_ = nullptr;
    ITfComposition* target_comp_ = nullptr;
    uint32_t expected_epoch_ = 0;
    std::wstring text_;
    bool skip_set_text_ = false;
    std::shared_ptr<bool> out_executed_;
    bool is_async_ = false;
    uint64_t async_id_ = 0;
    bool resume_pump_on_end_ = false;
    bool completed_ = false;
};

// Atomic TSF commit session: wraps text insertion in StartComposition -> SetText -> EndComposition
// so Chromium / Electron / WebView2 / Win11 Notepad / React ALWAYS commit text cleanly without dropping!
// W08: Bound strictly to (ctx, expected_epoch) with explicit out_executed tracking & serialized FIFO pumping.
class DirectCommitEditSession final : public ITfEditSession {
public:
    DirectCommitEditSession(
        XingYuTextService* svc, ITfContext* ctx, uint32_t expected_epoch, std::wstring text,
        std::shared_ptr<bool> out_executed = nullptr, bool is_async = false, uint64_t async_id = 0)
        : svc_(svc), ctx_(ctx), expected_epoch_(expected_epoch), text_(std::move(text)),
          out_executed_(std::move(out_executed)), is_async_(is_async), async_id_(async_id) {
        ++g_dll_ref_count;
        if (svc_) svc_->AddRef();
        if (ctx_) ctx_->AddRef();
    }
    ~DirectCommitEditSession() {
        if (is_async_ && async_id_ != 0 && !completed_ && svc_) {
            svc_->OnAsyncCommitAbandoned(async_id_);
        }
        if (ctx_) ctx_->Release();
        if (svc_) svc_->Release();
        --g_dll_ref_count;
    }
    void MarkCancelled() { completed_ = true; }
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_ITfEditSession)) {
            *ppv = static_cast<ITfEditSession*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++ref_; }
    STDMETHODIMP_(ULONG) Release() override {
        ULONG r = --ref_;
        if (r == 0) delete this;
        return r;
    }
    STDMETHODIMP DoEditSession(TfEditCookie ec) override {
        if (!svc_ || !ctx_ || text_.empty()) return S_OK;
        // W08: Reject stale async callback if context/epoch already changed (prevents box A leaking into box B!)
        if (is_async_ && !svc_->IsEpochCurrent(expected_epoch_)) {
            completed_ = true;
            svc_->OnAsyncCommitCompleted(ctx_, expected_epoch_, async_id_, false, L"");
            return S_OK;
        }
        bool text_inserted = false;
        ITfRange* target_range = nullptr;
        TF_SELECTION cur_sel{};
        ULONG fetched = 0;
        if (SUCCEEDED(ctx_->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &cur_sel, &fetched)) && fetched == 1 && cur_sel.range) {
            target_range = cur_sel.range; // owns ref
        }

        ITfInsertAtSelection* insert = nullptr;
        ctx_->QueryInterface(IID_ITfInsertAtSelection, reinterpret_cast<void**>(&insert));

        if (!target_range && insert) {
            insert->InsertTextAtSelection(ec, TF_IAS_QUERYONLY, L"", 0, &target_range);
        }

        ITfContextComposition* ctx_comp = nullptr;
        if (target_range && SUCCEEDED(ctx_->QueryInterface(IID_ITfContextComposition, reinterpret_cast<void**>(&ctx_comp))) && ctx_comp) {
            ITfComposition* temp_comp = nullptr;
            if (SUCCEEDED(ctx_comp->StartComposition(ec, target_range, static_cast<ITfCompositionSink*>(svc_), &temp_comp)) && temp_comp) {
                ITfRange* comp_range = nullptr;
                if (SUCCEEDED(temp_comp->GetRange(&comp_range)) && comp_range) {
                    if (SUCCEEDED(comp_range->SetText(ec, 0, text_.c_str(), static_cast<LONG>(text_.size())))) {
                        comp_range->Collapse(ec, TF_ANCHOR_END);
                        TF_SELECTION sel{};
                        sel.range = comp_range;
                        sel.style.ase = TF_AE_NONE;
                        sel.style.fInterimChar = FALSE;
                        ctx_->SetSelection(ec, 1, &sel);
                        text_inserted = true;
                    }
                    comp_range->Release();
                }
                HRESULT hr_end = temp_comp->EndComposition(ec);
                if (FAILED(hr_end) && text_inserted) {
                    // W07: Store unended committed composition in isolated pending_end_comp_ slot!
                    svc_->SetPendingEndComposition(temp_comp, ctx_);
                }
                temp_comp->Release();
            }
            ctx_comp->Release();
        }

        if (!text_inserted && insert) {
            ITfRange* range = nullptr;
            if (SUCCEEDED(insert->InsertTextAtSelection(ec, 0, text_.c_str(), static_cast<LONG>(text_.size()), &range)) && range) {
                range->Collapse(ec, TF_ANCHOR_END);
                TF_SELECTION sel{};
                sel.range = range;
                sel.style.ase = TF_AE_NONE;
                sel.style.fInterimChar = FALSE;
                ctx_->SetSelection(ec, 1, &sel);
                range->Release();
                text_inserted = true;
            }
        }

        if (!text_inserted && target_range) {
            if (SUCCEEDED(target_range->SetText(ec, 0, text_.c_str(), static_cast<LONG>(text_.size())))) {
                target_range->Collapse(ec, TF_ANCHOR_END);
                TF_SELECTION sel{};
                sel.range = target_range;
                sel.style.ase = TF_AE_NONE;
                sel.style.fInterimChar = FALSE;
                ctx_->SetSelection(ec, 1, &sel);
                text_inserted = true;
            }
        }

        if (target_range) target_range->Release();
        if (insert) insert->Release();
        if (out_executed_) *out_executed_ = text_inserted;
        if (is_async_) {
            completed_ = true;
            svc_->OnAsyncCommitCompleted(ctx_, expected_epoch_, async_id_, text_inserted, text_);
        }
        return text_inserted ? S_OK : E_FAIL;
    }

private:
    std::atomic<ULONG> ref_{ 1 };
    XingYuTextService* svc_ = nullptr;
    ITfContext* ctx_ = nullptr;
    uint32_t expected_epoch_ = 0;
    std::wstring text_;
    std::shared_ptr<bool> out_executed_;
    bool is_async_ = false;
    uint64_t async_id_ = 0;
    bool completed_ = false;
};

// TSF03B + W18: Guarded by epoch, comp_gen_, AND monotonic preedit_seq_ so older async preedits never overwrite newer sync ones!
class UpdateCompositionEditSession final : public ITfEditSession {
public:
    UpdateCompositionEditSession(
        XingYuTextService* svc, ITfContext* ctx, uint32_t expected_epoch,
        uint64_t expected_gen, uint64_t expected_seq, std::wstring text)
        : svc_(svc), ctx_(ctx), expected_epoch_(expected_epoch),
          expected_gen_(expected_gen), expected_seq_(expected_seq), text_(std::move(text)) {
        ++g_dll_ref_count;
        if (svc_) svc_->AddRef();
        if (ctx_) ctx_->AddRef();
    }
    ~UpdateCompositionEditSession() {
        if (ctx_) ctx_->Release();
        if (svc_) svc_->Release();
        --g_dll_ref_count;
    }
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_ITfEditSession)) {
            *ppv = static_cast<ITfEditSession*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++ref_; }
    STDMETHODIMP_(ULONG) Release() override {
        ULONG r = --ref_;
        if (r == 0) delete this;
        return r;
    }
    STDMETHODIMP DoEditSession(TfEditCookie ec) override {
        if (!svc_ || !ctx_ || !svc_->IsPreeditSeqCurrent(expected_epoch_, expected_gen_, expected_seq_)) return S_OK;
        ITfComposition* comp = svc_->GetCompositionForContext(ctx_);
        if (!comp) {
            ITfInsertAtSelection* insert = nullptr;
            ITfContextComposition* ctx_comp = nullptr;
            if (SUCCEEDED(ctx_->QueryInterface(IID_ITfInsertAtSelection, reinterpret_cast<void**>(&insert))) && insert &&
                SUCCEEDED(ctx_->QueryInterface(IID_ITfContextComposition, reinterpret_cast<void**>(&ctx_comp))) && ctx_comp) {
                ITfRange* range = nullptr;
                if (SUCCEEDED(insert->InsertTextAtSelection(ec, TF_IAS_QUERYONLY, L"", 0, &range)) && range) {
                    ITfComposition* created = nullptr;
                    if (SUCCEEDED(ctx_comp->StartComposition(ec, range, static_cast<ITfCompositionSink*>(svc_), &created)) && created) {
                        svc_->SetActiveComposition(created, ctx_);
                        comp = created;
                        created->Release();
                    }
                    range->Release();
                }
            }
            if (ctx_comp) ctx_comp->Release();
            if (insert) insert->Release();
        }
        if (comp) {
            comp->AddRef();
            ITfRange* range = nullptr;
            if (SUCCEEDED(comp->GetRange(&range)) && range) {
                if (SUCCEEDED(range->SetText(ec, 0, text_.c_str(), static_cast<LONG>(text_.size())))) {
                    range->Collapse(ec, TF_ANCHOR_END);
                    TF_SELECTION sel{};
                    sel.range = range;
                    sel.style.ase = TF_AE_NONE;
                    sel.style.fInterimChar = FALSE;
                    ctx_->SetSelection(ec, 1, &sel);
                }
                range->Release();
            }
            comp->Release();
        }
        return S_OK;
    }

private:
    std::atomic<ULONG> ref_{ 1 };
    XingYuTextService* svc_ = nullptr;
    ITfContext* ctx_ = nullptr;
    uint32_t expected_epoch_ = 0;
    uint64_t expected_gen_ = 0;
    uint64_t expected_seq_ = 0;
    std::wstring text_;
};

class CaretRectEditSession final : public ITfEditSession {
public:
    CaretRectEditSession(ITfContext* ctx, RECT& out_rc) : ctx_(ctx), out_rc_(out_rc) {
        ++g_dll_ref_count;
        if (ctx_) ctx_->AddRef();
    }
    ~CaretRectEditSession() {
        if (ctx_) ctx_->Release();
        --g_dll_ref_count;
    }
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_ITfEditSession)) {
            *ppv = static_cast<ITfEditSession*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++ref_; }
    STDMETHODIMP_(ULONG) Release() override {
        ULONG r = --ref_;
        if (r == 0) delete this;
        return r;
    }
    STDMETHODIMP DoEditSession(TfEditCookie ec) override {
        if (!ctx_) return S_OK;
        TF_SELECTION sel{};
        ULONG fetched = 0;
        if (SUCCEEDED(ctx_->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &sel, &fetched)) && fetched == 1 && sel.range) {
            ITfContextView* view = nullptr;
            if (SUCCEEDED(ctx_->GetActiveView(&view)) && view) {
                BOOL clipped = FALSE;
                view->GetTextExt(ec, sel.range, &out_rc_, &clipped);
                view->Release();
            }
            sel.range->Release();
        }
        return S_OK;
    }

private:
    std::atomic<ULONG> ref_{ 1 };
    ITfContext* ctx_ = nullptr;
    RECT& out_rc_;
};

} // namespace

XingYuTextService::XingYuTextService() {
    ++g_dll_ref_count;
    session_id_ = (GetCurrentProcessId() << 8) ^ (g_session_seed.fetch_add(1) & 0xFFu);
    if (session_id_ == 0) session_id_ = 1;
    io_event_ = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    proc_basename_utf8_ = DetectCurrentProcessBasenameUtf8();
}

XingYuTextService::~XingYuTextService() {
    if (cand_elem_) cand_elem_->ClearCallbacks();
    if (langbar_btn_) langbar_btn_->ClearCallbacks();
    DestroyPollWindow();
    EndUiElements();
    CloseSharedState();
    ClosePipe();
    if (composition_) { composition_->Release(); composition_ = nullptr; }
    if (composition_ctx_) { composition_ctx_->Release(); composition_ctx_ = nullptr; }
    if (pending_end_comp_) { pending_end_comp_->Release(); pending_end_comp_ = nullptr; }
    if (pending_end_ctx_) { pending_end_ctx_->Release(); pending_end_ctx_ = nullptr; }
    for (auto& pc : pending_commits_) {
        if (pc.ctx) pc.ctx->Release();
    }
    pending_commits_.clear();
    if (active_ctx_) { active_ctx_->Release(); active_ctx_ = nullptr; }
    if (active_doc_mgr_) { active_doc_mgr_->Release(); active_doc_mgr_ = nullptr; }
    if (cand_elem_) { cand_elem_->Release(); cand_elem_ = nullptr; }
    if (reading_elem_) { reading_elem_->Release(); reading_elem_ = nullptr; }
    if (langbar_btn_) { langbar_btn_->Release(); langbar_btn_ = nullptr; }
    if (io_event_) { CloseHandle(io_event_); io_event_ = nullptr; }
    --g_dll_ref_count;
}

void XingYuTextService::SetActiveComposition(ITfComposition* comp, ITfContext* ctx) {
    if (composition_) composition_->Release();
    if (composition_ctx_) composition_ctx_->Release();
    composition_ = comp;
    composition_ctx_ = ctx;
    if (composition_) composition_->AddRef();
    if (composition_ctx_) composition_ctx_->AddRef();
}

void XingYuTextService::SetPendingEndComposition(ITfComposition* comp, ITfContext* ctx) {
    if (pending_end_comp_ == comp && pending_end_ctx_ == ctx) return;
    if (pending_end_comp_) pending_end_comp_->Release();
    if (pending_end_ctx_) pending_end_ctx_->Release();
    pending_end_comp_ = comp;
    pending_end_ctx_ = ctx;
    pending_end_async_inflight_ = false;
    pending_end_async_id_ = 0;
    pending_end_retries_ = 0;
    if (pending_end_comp_) pending_end_comp_->AddRef();
    if (pending_end_ctx_) pending_end_ctx_->AddRef();
}

void XingYuTextService::ClearPendingEndComposition(ITfComposition* expected) {
    if (pending_end_comp_ && (!expected || pending_end_comp_ == expected)) {
        pending_end_comp_->Release();
        pending_end_comp_ = nullptr;
        if (pending_end_ctx_) {
            pending_end_ctx_->Release();
            pending_end_ctx_ = nullptr;
        }
        pending_end_async_inflight_ = false;
        pending_end_async_id_ = 0;
        pending_end_retries_ = 0;
    }
}

void XingYuTextService::OnAsyncPendingEndCompleted(
    ITfComposition* target_comp, uint64_t async_id, bool succeeded) {
    if (pending_end_async_inflight_ && pending_end_async_id_ == async_id) {
        pending_end_async_inflight_ = false;
        pending_end_async_id_ = 0;
    }
    if (!succeeded && pending_end_comp_ && pending_end_comp_ == target_comp) {
        ++pending_end_retries_;
        if (pending_end_retries_ >= 2 || pending_end_ctx_ != active_ctx_) {
            // Bounded retry exhausted or focus moved: release zombie ref so FIFO commits never wedge permanently.
            ClearPendingEndComposition(target_comp);
        }
    }
    PumpPendingCommits();
}

void XingYuTextService::OnAsyncPendingEndAbandoned(ITfComposition* target_comp, uint64_t async_id) {
    if (pending_end_async_inflight_ && pending_end_async_id_ == async_id) {
        pending_end_async_inflight_ = false;
        pending_end_async_id_ = 0;
        if (pending_end_comp_ && pending_end_comp_ == target_comp) {
            ClearPendingEndComposition(target_comp);
        }
        PumpPendingCommits();
    }
}

bool XingYuTextService::TryClearPendingEndComposition() {
    if (!pending_end_comp_ || !pending_end_ctx_) return true;
    // Never let an un-endable composition from a previous unfocused context block the current active context.
    if (active_ctx_ && pending_end_ctx_ != active_ctx_) {
        ClearPendingEndComposition(nullptr);
        return true;
    }
    // W07: Deduplicate in-flight async end sessions for the same composition!
    if (pending_end_async_inflight_) {
        return false;
    }
    ITfComposition* pe = pending_end_comp_;
    ITfContext* pec = pending_end_ctx_;
    pe->AddRef();
    pec->AddRef();
    auto* end_ses = new (std::nothrow) EndSpecificCompositionEditSession(this, pec, pe, context_epoch_, L"", true);
    if (end_ses) {
        HRESULT hr_ses = S_OK;
        pec->RequestEditSession(client_id_, end_ses, TF_ES_SYNC | TF_ES_READWRITE, &hr_ses);
        end_ses->Release();
    }
    if (!pending_end_comp_ || pending_end_comp_ != pe) {
        pe->Release();
        pec->Release();
        return true;
    }
    // Still pending after sync attempt -> schedule ONE bounded async end session with HRESULT & abandon guards.
    if (pending_end_retries_ >= 2) {
        ClearPendingEndComposition(pe);
        pe->Release();
        pec->Release();
        return true;
    }
    uint64_t pid = ++next_commit_async_id_;
    auto* async_end = new (std::nothrow) EndSpecificCompositionEditSession(
        this, pec, pe, context_epoch_, L"", true, nullptr, false, pid, true);
    HRESULT hr_a = E_OUTOFMEMORY;
    HRESULT hr_ses = S_OK;
    if (async_end) {
        pending_end_async_inflight_ = true;
        pending_end_async_id_ = pid;
        hr_a = pec->RequestEditSession(client_id_, async_end, TF_ES_ASYNC | TF_ES_READWRITE, &hr_ses);
    }
    if (FAILED(hr_a) || FAILED(hr_ses)) {
        if (async_end) {
            async_end->MarkCancelled();
            async_end->Release();
        }
        if (pending_end_async_id_ == pid) {
            pending_end_async_inflight_ = false;
            pending_end_async_id_ = 0;
        }
        // TSF refused async scheduling on this context -> drop zombie ref so FIFO queue never deadlocks!
        ClearPendingEndComposition(pe);
        pe->Release();
        pec->Release();
        return true;
    }
    if (async_end) async_end->Release();
    pe->Release();
    pec->Release();
    return false;
}

void XingYuTextService::ClearCompositionRef(ITfComposition* expected) {
    if (composition_ && (!expected || composition_ == expected)) {
        composition_->Release();
        composition_ = nullptr;
        if (composition_ctx_) {
            composition_ctx_->Release();
            composition_ctx_ = nullptr;
        }
    }
}

bool XingYuTextService::DetachActiveComposition(
    ITfContext* only_for_ctx, ITfComposition** out_comp, ITfContext** out_ctx) {
    if (!out_comp || !out_ctx) return false;
    *out_comp = nullptr;
    *out_ctx = nullptr;
    if (!composition_ || !composition_ctx_) return false;
    if (only_for_ctx && composition_ctx_ != only_for_ctx) return false;
    *out_comp = composition_;
    *out_ctx = composition_ctx_;
    composition_ = nullptr;
    composition_ctx_ = nullptr;
    return true;
}

void XingYuTextService::DropPendingCommitsForOtherContext() {
    while (!pending_commits_.empty()) {
        auto& f = pending_commits_.front();
        if (f.ctx != active_ctx_ || f.epoch != context_epoch_) {
            if (f.ctx) f.ctx->Release();
            pending_commits_.pop_front();
        } else {
            break;
        }
    }
}

void XingYuTextService::OnAsyncCommitAbandoned(uint64_t commit_id) {
    if (commit_async_inflight_ && commit_async_id_ == commit_id) {
        commit_async_inflight_ = false;
        commit_async_ctx_ = nullptr;
        commit_async_epoch_ = 0;
        commit_async_id_ = 0;
        PumpPendingCommits();
    }
}

void XingYuTextService::OnAsyncCommitCompleted(
    ITfContext* ctx, uint32_t epoch, uint64_t commit_id, bool succeeded, const std::wstring& text) {
    if (commit_async_inflight_ && commit_async_id_ == commit_id) {
        commit_async_inflight_ = false;
        commit_async_ctx_ = nullptr;
        commit_async_epoch_ = 0;
        commit_async_id_ = 0;
    }
    if (!succeeded && !text.empty() && ctx && ctx == active_ctx_ && epoch == context_epoch_ && pending_commits_.size() < 16) {
        ctx->AddRef();
        pending_commits_.push_front({ ctx, epoch, text });
        return;
    }
    PumpPendingCommits();
}

void XingYuTextService::PumpPendingCommits() {
    // W08-A: Never let an orphaned async session from a previous/destroyed context block a new context!
    if (commit_async_inflight_) {
        if (commit_async_ctx_ == active_ctx_ && commit_async_epoch_ == context_epoch_) {
            return;
        }
        commit_async_inflight_ = false;
        commit_async_ctx_ = nullptr;
        commit_async_epoch_ = 0;
        commit_async_id_ = 0;
    }
    while (!pending_commits_.empty()) {
        auto& front = pending_commits_.front();
        if (!front.ctx || front.ctx != active_ctx_ || front.epoch != context_epoch_ || front.text.empty()) {
            if (front.ctx) front.ctx->Release();
            pending_commits_.pop_front();
            continue;
        }
        // W07: Finish any pending committed-but-unended composition BEFORE popping the next queued commit;
        // deduplicated async end session is guaranteed to call PumpPendingCommits() on completion or abandon.
        if (!TryClearPendingEndComposition()) {
            return;
        }
        auto item = pending_commits_.front();
        pending_commits_.pop_front();
        ITfContext* pic = item.ctx;
        uint32_t ep = item.epoch;
        std::wstring wide = std::move(item.text);

        ITfComposition* owned_comp = nullptr;
        ITfContext* owned_ctx = nullptr;
        if (DetachActiveComposition(pic, &owned_comp, &owned_ctx)) {
            auto exec_ok = std::make_shared<bool>(false);
            auto* ses = new (std::nothrow) EndSpecificCompositionEditSession(this, owned_ctx, owned_comp, ep, wide, false, exec_ok, false);
            if (ses) {
                HRESULT hr_ses = S_OK;
                HRESULT hr = owned_ctx->RequestEditSession(client_id_, ses, TF_ES_SYNC | TF_ES_READWRITE, &hr_ses);
                if (hr == TS_E_SYNCHRONOUS || hr_ses == TS_E_SYNCHRONOUS) {
                    uint64_t cid = ++next_commit_async_id_;
                    auto* async_ses = new (std::nothrow) EndSpecificCompositionEditSession(this, owned_ctx, owned_comp, ep, wide, false, nullptr, true, cid);
                    HRESULT hr_a = E_OUTOFMEMORY;
                    if (async_ses) {
                        commit_async_inflight_ = true;
                        commit_async_ctx_ = pic;
                        commit_async_epoch_ = ep;
                        commit_async_id_ = cid;
                        hr_a = owned_ctx->RequestEditSession(client_id_, async_ses, TF_ES_ASYNC | TF_ES_READWRITE, &hr_ses);
                    }
                    if (FAILED(hr_a) || FAILED(hr_ses)) {
                        // W08-A: Cancel BEFORE Release() so destructor never re-enters PumpPendingCommits out of FIFO order!
                        if (async_ses) {
                            async_ses->MarkCancelled();
                            async_ses->Release();
                        }
                        if (commit_async_id_ == cid) {
                            commit_async_inflight_ = false;
                            commit_async_ctx_ = nullptr;
                            commit_async_epoch_ = 0;
                            commit_async_id_ = 0;
                        }
                        pending_commits_.push_front({ pic, ep, wide }); // pic still AddRef'd
                        ses->Release();
                        owned_comp->Release();
                        owned_ctx->Release();
                        return;
                    }
                    if (async_ses) async_ses->Release();
                    ses->Release();
                    owned_comp->Release();
                    owned_ctx->Release();
                    pic->Release();
                    return; // Wait for async callback to pump next queued item in strict FIFO order!
                } else if (!(*exec_ok) && (FAILED(hr) || FAILED(hr_ses))) {
                    pending_commits_.push_front({ pic, ep, wide });
                    ses->Release();
                    owned_comp->Release();
                    owned_ctx->Release();
                    return;
                }
                ses->Release();
            }
            owned_comp->Release();
            owned_ctx->Release();
            pic->Release();
            continue;
        }

        auto exec_ok = std::make_shared<bool>(false);
        auto* ses = new (std::nothrow) DirectCommitEditSession(this, pic, ep, wide, exec_ok, false);
        if (!ses) {
            pending_commits_.push_front({ pic, ep, wide });
            return;
        }
        HRESULT hr_ses = S_OK;
        HRESULT hr = pic->RequestEditSession(client_id_, ses, TF_ES_SYNC | TF_ES_READWRITE, &hr_ses);
        if (hr == TS_E_SYNCHRONOUS || hr_ses == TS_E_SYNCHRONOUS) {
            uint64_t cid = ++next_commit_async_id_;
            auto* async_ses = new (std::nothrow) DirectCommitEditSession(this, pic, ep, wide, nullptr, true, cid);
            HRESULT hr_a = E_OUTOFMEMORY;
            if (async_ses) {
                commit_async_inflight_ = true;
                commit_async_ctx_ = pic;
                commit_async_epoch_ = ep;
                commit_async_id_ = cid;
                hr_a = pic->RequestEditSession(client_id_, async_ses, TF_ES_ASYNC | TF_ES_READWRITE, &hr_ses);
            }
            ses->Release();
            if (FAILED(hr_a) || FAILED(hr_ses)) {
                if (async_ses) {
                    async_ses->MarkCancelled();
                    async_ses->Release();
                }
                if (commit_async_id_ == cid) {
                    commit_async_inflight_ = false;
                    commit_async_ctx_ = nullptr;
                    commit_async_epoch_ = 0;
                    commit_async_id_ = 0;
                }
                pending_commits_.push_front({ pic, ep, wide });
                return;
            }
            if (async_ses) async_ses->Release();
            pic->Release();
            return; // Wait for async callback to pump next item in strict FIFO order!
        } else if (!(*exec_ok) && (FAILED(hr) || FAILED(hr_ses))) {
            ses->Release();
            pending_commits_.push_front({ pic, ep, wide });
            return;
        }
        ses->Release();
        pic->Release();
    }
}

STDMETHODIMP XingYuTextService::QueryInterface(REFIID riid, void** ppvObj) {
    if (!ppvObj) return E_INVALIDARG;
    *ppvObj = nullptr;
    if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_ITfTextInputProcessor) || IsEqualIID(riid, IID_ITfTextInputProcessorEx)) {
        *ppvObj = static_cast<ITfTextInputProcessorEx*>(this);
    } else if (IsEqualIID(riid, IID_ITfKeyEventSink)) {
        *ppvObj = static_cast<ITfKeyEventSink*>(this);
    } else if (IsEqualIID(riid, IID_ITfThreadMgrEventSink)) {
        *ppvObj = static_cast<ITfThreadMgrEventSink*>(this);
    } else if (IsEqualIID(riid, IID_ITfCompositionSink)) {
        *ppvObj = static_cast<ITfCompositionSink*>(this);
    } else {
        return E_NOINTERFACE;
    }
    AddRef();
    return S_OK;
}

STDMETHODIMP_(ULONG) XingYuTextService::AddRef() { return ++ref_count_; }

STDMETHODIMP_(ULONG) XingYuTextService::Release() {
    ULONG r = --ref_count_;
    if (r == 0) delete this;
    return r;
}

STDMETHODIMP XingYuTextService::Activate(ITfThreadMgr* ptim, TfClientId tid) {
    return ActivateEx(ptim, tid, 0);
}

STDMETHODIMP XingYuTextService::ActivateEx(ITfThreadMgr* ptim, TfClientId tid, DWORD) {
    if (!ptim) return E_INVALIDARG;
    if (thread_mgr_) Deactivate();

    thread_mgr_ = ptim;
    thread_mgr_->AddRef();
    client_id_ = tid;

    HRESULT hr = S_OK;
    ITfKeystrokeMgr* km = nullptr;
    if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfKeystrokeMgr, reinterpret_cast<void**>(&km))) && km) {
        hr = km->AdviseKeyEventSink(client_id_, static_cast<ITfKeyEventSink*>(this), TRUE);
        km->Release();
    } else {
        hr = E_FAIL;
    }
    if (FAILED(hr)) { Deactivate(); return hr; }

    ITfSource* src = nullptr;
    if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfSource, reinterpret_cast<void**>(&src))) && src) {
        hr = src->AdviseSink(IID_ITfThreadMgrEventSink, static_cast<ITfThreadMgrEventSink*>(this), &thread_mgr_sink_cookie_);
        src->Release();
    } else {
        hr = E_FAIL;
    }
    if (FAILED(hr)) { Deactivate(); return hr; }

    thread_mgr_->QueryInterface(IID_ITfUIElementMgr, reinterpret_cast<void**>(&ui_elem_mgr_));

    cand_elem_ = new (std::nothrow) XingYuCandidateUIElement();
    if (cand_elem_) {
        cand_elem_->on_finalize = [this](UINT idx, uint32_t rev) { SelectCandidateFromHost(idx, rev); };
        cand_elem_->on_abort = [this]() { AbortCompositionFromHost(); };
        cand_elem_->on_host_show = [this](BOOL bShow) {
            ui_policy_ = bShow ? xingyu::ipc::UiPolicy::ServerDraw : xingyu::ipc::UiPolicy::HostDraw;
            SendUiPolicy(ui_policy_, last_revision_);
            UpdateAiPollTimer();
        };
    }
    reading_elem_ = new (std::nothrow) XingYuReadingUIElement();

    if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfLangBarItemMgr, reinterpret_cast<void**>(&langbar_mgr_))) && langbar_mgr_) {
        langbar_btn_ = new (std::nothrow) XingYuLangBarButton(CLSID_XingYuTextService);
        if (langbar_btn_) {
            langbar_btn_->on_click = [this]() { ToggleModeFromLangBar(); };
            langbar_mgr_->AddItem(langbar_btn_);
        }
    }

    EnsureSharedState();
    SyncSharedState();

    ITfDocumentMgr* focus_dim = nullptr;
    if (SUCCEEDED(thread_mgr_->GetFocus(&focus_dim)) && focus_dim) {
        SendFocusIn(focus_dim);
        focus_dim->Release();
    }
    return S_OK;
}

STDMETHODIMP XingYuTextService::Deactivate() {
    // TSF01: Sever all callbacks FIRST so lingering host COM refs can never touch `this` after Deactivate
    if (cand_elem_) cand_elem_->ClearCallbacks();
    if (langbar_btn_) langbar_btn_->ClearCallbacks();

    DestroyPollWindow();
    EndUiElements();
    EndActiveComposition();
    SendFocusOut();
    CloseSharedState();
    ClosePipe();

    if (langbar_mgr_ && langbar_btn_) {
        langbar_mgr_->RemoveItem(langbar_btn_);
    }
    if (langbar_btn_) { langbar_btn_->Release(); langbar_btn_ = nullptr; }
    if (langbar_mgr_) { langbar_mgr_->Release(); langbar_mgr_ = nullptr; }
    if (cand_elem_) { cand_elem_->Release(); cand_elem_ = nullptr; }
    if (reading_elem_) { reading_elem_->Release(); reading_elem_ = nullptr; }
    if (ui_elem_mgr_) { ui_elem_mgr_->Release(); ui_elem_mgr_ = nullptr; }
    if (active_ctx_) { active_ctx_->Release(); active_ctx_ = nullptr; }
    if (active_doc_mgr_) { active_doc_mgr_->Release(); active_doc_mgr_ = nullptr; }

    if (thread_mgr_) {
        ITfKeystrokeMgr* km = nullptr;
        if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfKeystrokeMgr, reinterpret_cast<void**>(&km))) && km) {
            km->UnadviseKeyEventSink(client_id_);
            km->Release();
        }
        if (thread_mgr_sink_cookie_ != TF_INVALID_COOKIE) {
            ITfSource* src = nullptr;
            if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfSource, reinterpret_cast<void**>(&src))) && src) {
                src->UnadviseSink(thread_mgr_sink_cookie_);
                src->Release();
            }
            thread_mgr_sink_cookie_ = TF_INVALID_COOKIE;
        }
        thread_mgr_->Release();
        thread_mgr_ = nullptr;
    }
    client_id_ = TF_CLIENTID_NULL;
    return S_OK;
}

void XingYuTextService::EnsureSharedState() {
    if (shm_view_) return;
    std::wstring name = xingyu::ipc::GetSessionStateShmName();
    shm_handle_ = OpenFileMappingW(FILE_MAP_READ, FALSE, name.c_str());
    if (!shm_handle_) return;
    shm_view_ = static_cast<const xingyu::ipc::SharedImeState*>(
        MapViewOfFile(shm_handle_, FILE_MAP_READ, 0, 0, sizeof(xingyu::ipc::SharedImeState)));
    if (!shm_view_) {
        CloseHandle(shm_handle_);
        shm_handle_ = nullptr;
    }
}

void XingYuTextService::CloseSharedState() {
    if (shm_view_) { UnmapViewOfFile(shm_view_); shm_view_ = nullptr; }
    if (shm_handle_) { CloseHandle(shm_handle_); shm_handle_ = nullptr; }
    last_shm_seq_ = 0;
}

void XingYuTextService::SyncSharedState() {
    if (!shm_view_) EnsureSharedState();
    if (!shm_view_ || shm_view_->version != xingyu::ipc::kProtocolVersion) return;
    // IPC02: Strictly READ-ONLY seqlock snapshot (NEVER use Interlocked* on FILE_MAP_READ!)
    for (int tries = 0; tries < 4; ++tries) {
        LONG s1 = ReadAcquire(&shm_view_->seqlock);
        if ((s1 & 1) != 0) {
            YieldProcessor();
            continue;
        }
        if (s1 == last_shm_seq_) return;
        uint32_t flags = static_cast<uint32_t>(ReadNoFence(&shm_view_->state_flags));
        bool raw_comp = ReadNoFence(&shm_view_->is_composing) != 0;
        uint32_t rev = static_cast<uint32_t>(ReadNoFence(&shm_view_->state_revision));
        LONG owner_sid = ReadNoFence(&shm_view_->owner_session_id);
        MemoryBarrier();
        LONG s2 = ReadAcquire(&shm_view_->seqlock);
        if (s1 == s2) {
            last_shm_seq_ = s1;
            // Only the active owner TIP inherits composing state (prevents cross-window Space/Backspace leak!)
            bool comp = raw_comp && (owner_sid == static_cast<LONG>(session_id_));
            ApplyStateFlags(flags, comp, rev);
            return;
        }
    }
}

void XingYuTextService::TryLaunchServerThrottled() {
    ULONGLONG now = GetTickCount64();
    if (last_launch_tick_ != 0 && (now - last_launch_tick_) < 5000) return;
    last_launch_tick_ = now;

    // Never attempt spawning server from an AppContainer sandbox
    HANDLE tok = nullptr;
    if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &tok)) {
        DWORD is_ac = 0, len = 0;
        bool in_ac = GetTokenInformation(tok, TokenIsAppContainer, &is_ac, sizeof(is_ac), &len) && is_ac != 0;
        CloseHandle(tok);
        if (in_ac) return;
    }

    wchar_t dll_path[MAX_PATH]{};
    DWORD n = GetModuleFileNameW(g_hinst, dll_path, MAX_PATH);
    if (n == 0 || n >= MAX_PATH) return;
    std::wstring dir(dll_path, n);
    auto slash = dir.find_last_of(L"\\/");
    if (slash == std::wstring::npos) return;
    dir.resize(slash);

    std::wstring exe = dir + L"\\XingYuServer.exe";
    if (GetFileAttributesW(exe.c_str()) == INVALID_FILE_ATTRIBUTES) {
        auto parent_slash = dir.find_last_of(L"\\/");
        if (parent_slash != std::wstring::npos) {
            exe = dir.substr(0, parent_slash) + L"\\XingYuServer.exe";
        }
    }
    if (GetFileAttributesW(exe.c_str()) == INVALID_FILE_ATTRIBUTES) return;

    STARTUPINFOW si{ sizeof(si) };
    PROCESS_INFORMATION pi{};
    if (CreateProcessW(exe.c_str(), nullptr, nullptr, nullptr, FALSE,
                       DETACHED_PROCESS | CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi)) {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
}

bool XingYuTextService::EnsurePipe() {
    if (pipe_ != INVALID_HANDLE_VALUE) return true;
    if (!io_event_) return false;
    std::wstring pipe_name = xingyu::ipc::GetSessionPipeName();
    pipe_ = CreateFileW(
        pipe_name.c_str(),
        FILE_GENERIC_READ | FILE_WRITE_DATA | FILE_WRITE_ATTRIBUTES,
        0, nullptr, OPEN_EXISTING,
        FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
        nullptr);
    if (pipe_ == INVALID_HANDLE_VALUE) {
        if (GetLastError() == ERROR_FILE_NOT_FOUND) {
            TryLaunchServerThrottled();
        }
        return false;
    }
    DWORD mode = PIPE_READMODE_BYTE;
    SetNamedPipeHandleState(pipe_, &mode, nullptr, nullptr);
    return true;
}

void XingYuTextService::ClosePipe() {
    if (pipe_ != INVALID_HANDLE_VALUE) {
        CancelIoEx(pipe_, nullptr);
        CloseHandle(pipe_);
        pipe_ = INVALID_HANDLE_VALUE;
    }
    has_sent_caret_ = false;
    // W12: Always re-register notification HWND on every new pipe connection!
    notify_hwnd_registered_ = false;
}

bool XingYuTextService::PipeWriteExact(const void* buf, size_t len, DWORD timeout_ms) {
    const auto* p = static_cast<const uint8_t*>(buf);
    size_t done = 0;
    while (done < len) {
        OVERLAPPED ov{};
        ov.hEvent = io_event_;
        ResetEvent(io_event_);
        DWORD written = 0;
        BOOL ok = WriteFile(pipe_, p + done, static_cast<DWORD>(len - done), &written, &ov);
        if (!ok) {
            if (GetLastError() != ERROR_IO_PENDING) { ClosePipe(); return false; }
            if (WaitForSingleObject(io_event_, timeout_ms) != WAIT_OBJECT_0) {
                CancelIoEx(pipe_, &ov);
                DWORD dummy = 0;
                GetOverlappedResult(pipe_, &ov, &dummy, TRUE);
                ClosePipe();
                return false;
            }
            if (!GetOverlappedResult(pipe_, &ov, &written, FALSE)) { ClosePipe(); return false; }
        }
        if (written == 0) { ClosePipe(); return false; }
        done += written;
    }
    return true;
}

bool XingYuTextService::PipeReadExact(void* buf, size_t len, DWORD timeout_ms) {
    auto* p = static_cast<uint8_t*>(buf);
    size_t done = 0;
    while (done < len) {
        OVERLAPPED ov{};
        ov.hEvent = io_event_;
        ResetEvent(io_event_);
        DWORD rd = 0;
        BOOL ok = ReadFile(pipe_, p + done, static_cast<DWORD>(len - done), &rd, &ov);
        if (!ok) {
            if (GetLastError() != ERROR_IO_PENDING) { ClosePipe(); return false; }
            if (WaitForSingleObject(io_event_, timeout_ms) != WAIT_OBJECT_0) {
                CancelIoEx(pipe_, &ov);
                DWORD dummy = 0;
                GetOverlappedResult(pipe_, &ov, &dummy, TRUE);
                ClosePipe();
                return false;
            }
            if (!GetOverlappedResult(pipe_, &ov, &rd, FALSE)) { ClosePipe(); return false; }
        }
        if (rd == 0) { ClosePipe(); return false; }
        done += rd;
    }
    return true;
}

XingYuTextService::IpcReply XingYuTextService::RoundTrip(
    xingyu::ipc::MsgType type, const void* payload, uint32_t payload_len, uint32_t extra_flags) {
    IpcReply reply{};
    if (!EnsurePipe()) return reply;

    xingyu::ipc::RequestHeader hdr{};
    hdr.version = xingyu::ipc::kProtocolVersion;
    hdr.type = static_cast<uint32_t>(type);
    hdr.session_id = session_id_;
    hdr.context_epoch = context_epoch_;
    hdr.seq = ++seq_;
    hdr.ui_policy = static_cast<uint32_t>(ui_policy_);
    hdr.flags = extra_flags;
    hdr.payload_bytes = payload_len;

    std::vector<uint8_t> out(sizeof(hdr) + payload_len);
    std::memcpy(out.data(), &hdr, sizeof(hdr));
    if (payload && payload_len > 0) {
        std::memcpy(out.data() + sizeof(hdr), payload, payload_len);
    }
    DWORD total_timeout_ms = (type == xingyu::ipc::MsgType::GetSnapshot || type == xingyu::ipc::MsgType::UpdateCaretRect)
        ? kPipePollTimeoutMs
        : kPipeTimeoutMs;
    ULONGLONG deadline = GetTickCount64() + total_timeout_ms;
    auto remaining_ms = [&]() -> DWORD {
        ULONGLONG now = GetTickCount64();
        return (now >= deadline) ? 0u : static_cast<DWORD>(deadline - now);
    };

    DWORD rem = remaining_ms();
    if (rem == 0 || !PipeWriteExact(out.data(), out.size(), rem)) { ClosePipe(); return reply; }

    xingyu::ipc::ResponseHeader rh{};
    rem = remaining_ms();
    if (rem == 0 || !PipeReadExact(&rh, sizeof(rh), rem)) { ClosePipe(); return reply; }
    if (rh.version != xingyu::ipc::kProtocolVersion ||
        rh.commit_bytes > kMaxIpcStringBytes ||
        rh.preedit_bytes > kMaxIpcStringBytes ||
        rh.snapshot_bytes > kMaxIpcStringBytes) {
        ClosePipe();
        return reply;
    }

    reply.handled = (rh.handled != 0);
    reply.is_composing = (rh.is_composing != 0);
    reply.state_flags = rh.state_flags;
    reply.state_revision = rh.state_revision;

    // W04: Unconditionally ClosePipe() on ANY timeout or partial read so unread bytes never desync the next RoundTrip!
    if (rh.commit_bytes > 0) {
        reply.commit_utf8.resize(rh.commit_bytes);
        rem = remaining_ms();
        if (rem == 0 || !PipeReadExact(reply.commit_utf8.data(), rh.commit_bytes, rem)) { ClosePipe(); return {}; }
    }
    if (rh.preedit_bytes > 0) {
        reply.preedit_utf8.resize(rh.preedit_bytes);
        rem = remaining_ms();
        if (rem == 0 || !PipeReadExact(reply.preedit_utf8.data(), rh.preedit_bytes, rem)) { ClosePipe(); return {}; }
    }
    if (rh.snapshot_bytes > 0) {
        reply.snapshot_json.resize(rh.snapshot_bytes);
        rem = remaining_ms();
        if (rem == 0 || !PipeReadExact(reply.snapshot_json.data(), rh.snapshot_bytes, rem)) { ClosePipe(); return {}; }
    }
    reply.ok = true;
    return reply;
}

XingYuTextService::ContextSensitivity XingYuTextService::QueryContextSensitivity(ITfContext* pic) {
    if (!pic) return ContextSensitivity::Normal;
    ITfCompartmentMgr* cm = nullptr;
    bool disabled = false;
    if (SUCCEEDED(pic->QueryInterface(IID_ITfCompartmentMgr, reinterpret_cast<void**>(&cm))) && cm) {
        ITfCompartment* comp = nullptr;
        if (SUCCEEDED(cm->GetCompartment(GUID_COMPARTMENT_KEYBOARD_DISABLED, &comp)) && comp) {
            VARIANT v{};
            VariantInit(&v);
            if (SUCCEEDED(comp->GetValue(&v)) && v.vt == VT_I4 && v.lVal != 0) disabled = true;
            VariantClear(&v);
            comp->Release();
        }
        if (!disabled && SUCCEEDED(cm->GetCompartment(GUID_COMPARTMENT_EMPTYCONTEXT, &comp)) && comp) {
            VARIANT v{};
            VariantInit(&v);
            if (SUCCEEDED(comp->GetValue(&v)) && v.vt == VT_I4 && v.lVal != 0) disabled = true;
            VariantClear(&v);
            comp->Release();
        }
        cm->Release();
    }
    if (disabled) return ContextSensitivity::PasswordOrDisabled;

    // Separate confirmed PasswordOrDisabled (blocks IME) from busy/Unverified (blocks AI upload ONLY, never drops local typing!)
    ScopeQueryResult qres = ScopeQueryResult::Failed;
    auto* ses = new (std::nothrow) CheckInputScopeEditSession(pic, qres);
    HRESULT hr = E_OUTOFMEMORY;
    HRESULT hr_ses = E_FAIL;
    if (ses) {
        hr = pic->RequestEditSession(client_id_, ses, TF_ES_SYNC | TF_ES_READ, &hr_ses);
        ses->Release();
    }
    if (SUCCEEDED(hr) && SUCCEEDED(hr_ses)) {
        if (qres == ScopeQueryResult::Sensitive) return ContextSensitivity::PasswordOrDisabled;
        if (qres == ScopeQueryResult::NonSensitive) return ContextSensitivity::Normal;
    }
    return ContextSensitivity::Unverified;
}

bool XingYuTextService::IsContextInFocusedDoc(ITfContext* pic) const {
    if (!pic || !thread_mgr_) return false;
    ITfDocumentMgr* dm = nullptr;
    ITfDocumentMgr* focus_dm = nullptr;
    bool match = false;
    if (SUCCEEDED(pic->GetDocumentMgr(&dm)) && dm) {
        if (SUCCEEDED(thread_mgr_->GetFocus(&focus_dm)) && focus_dm) {
            match = (dm == focus_dm);
            focus_dm->Release();
        }
        dm->Release();
    }
    return match;
}

bool XingYuTextService::ShouldEatKeyDown(ITfContext* pic, WPARAM wParam, const BYTE ks[256], ContextSensitivity* out_sens) {
    SyncSharedState();
    auto sens = QueryContextSensitivity(pic);
    if (out_sens) *out_sens = sens;
    if (sens == ContextSensitivity::PasswordOrDisabled) return false;
    UINT vk = static_cast<UINT>(wParam);
    if ((ks[VK_LWIN] & 0x80) || (ks[VK_RWIN] & 0x80) || vk == VK_LWIN || vk == VK_RWIN) return false;
    if ((ks[VK_MENU] & 0x80) || vk == VK_MENU || vk == VK_LMENU || vk == VK_RMENU) return false;

    bool ctrl = (ks[VK_CONTROL] & 0x80) != 0;
    bool shift = (ks[VK_SHIFT] & 0x80) != 0;

    if (vk == VK_SHIFT || vk == VK_LSHIFT || vk == VK_RSHIFT) return false;
    if (vk == VK_CONTROL || vk == VK_LCONTROL || vk == VK_RCONTROL) return false;
    if (vk == VK_CAPITAL) return false;

    // Global XingYu mode hotkeys (Ctrl+Shift+F / J / ' / E)
    if (ctrl && shift) {
        if (vk == 'F' || vk == 'J' || vk == VK_OEM_7 || vk == 'E') return true;
        return false;
    }

    if (cached_composing_) {
        if (ctrl) return (vk == 'C');
        if ((vk >= 'A' && vk <= 'Z') || (vk >= '0' && vk <= '9')) return true;
        switch (vk) {
        case VK_SPACE: case VK_RETURN: case VK_BACK: case VK_ESCAPE: case VK_TAB:
        case VK_LEFT: case VK_RIGHT: case VK_UP: case VK_DOWN:
        case VK_PRIOR: case VK_NEXT: case VK_HOME: case VK_END: case VK_DELETE:
        case VK_F2:
        case VK_OEM_1: case VK_OEM_2: case VK_OEM_3: case VK_OEM_4: case VK_OEM_5:
        case VK_OEM_6: case VK_OEM_7: case VK_OEM_COMMA: case VK_OEM_PERIOD:
        case VK_OEM_MINUS: case VK_OEM_PLUS:
            return true;
        default:
            return false;
        }
    }

    if (ctrl || cached_ascii_mode_) return false;
    // Sogou parity: Caps Lock ON -> instant uppercase English pass-through when idle!
    if ((ks[VK_CAPITAL] & 0x01) != 0) return false;
    if (!shift && vk >= 'A' && vk <= 'Z') return true;
    if (!cached_ascii_punct_ && IsChinesePunctVk(vk, shift)) return true;
    return false;
}

void XingYuTextService::ApplyStateFlags(uint32_t flags, bool composing, uint32_t revision) {
    cached_composing_ = composing;
    cached_ascii_mode_ = (flags & xingyu::ipc::kRespFlagAsciiMode) != 0;
    cached_ascii_punct_ = (flags & xingyu::ipc::kRespFlagAsciiPunct) != 0;
    cached_shift_switch_ = (flags & xingyu::ipc::kRespFlagShiftSwitch) != 0;
    cached_ai_loading_ = (flags & xingyu::ipc::kRespFlagAiLoading) != 0;
    if (revision > 0) last_revision_ = revision;

    if (langbar_btn_) {
        if (cached_ascii_mode_) {
            langbar_btn_->SetModeBadge(L'英', L"星语输入法（英文）");
        } else if (flags & xingyu::ipc::kRespFlagModeJa) {
            langbar_btn_->SetModeBadge(L'あ', L"星语输入法（日语）");
        } else if (flags & xingyu::ipc::kRespFlagModeTw) {
            langbar_btn_->SetModeBadge(L'繁', L"星语输入法（台湾正体）");
        } else {
            langbar_btn_->SetModeBadge(L'中', L"星语输入法（中文）");
        }
    }
}

void XingYuTextService::SendFocusIn(ITfDocumentMgr* pdim) {
    ++context_epoch_;
    ++comp_gen_;
    ui_policy_ = xingyu::ipc::UiPolicy::Unknown;
    last_ui_revision_ = 0;
    has_sent_caret_ = false;
    notify_hwnd_registered_ = false;
    shift_tap_vk_ = 0;
    shift_cancelled_ = false;
    poll_fail_streak_ = 0;

    if (active_doc_mgr_) { active_doc_mgr_->Release(); active_doc_mgr_ = nullptr; }
    if (active_ctx_) { active_ctx_->Release(); active_ctx_ = nullptr; }
    if (pdim) {
        active_doc_mgr_ = pdim;
        active_doc_mgr_->AddRef();
        pdim->GetTop(&active_ctx_);
    }
    if (cand_elem_) cand_elem_->SetDocumentMgr(active_doc_mgr_);
    if (reading_elem_) reading_elem_->SetContext(active_ctx_);

    // W01 / W06: Tell server both foreground-thread verification AND initial context sensitivity!
    HWND fg = GetForegroundWindow();
    DWORD fg_pid = 0;
    DWORD fg_tid = fg ? GetWindowThreadProcessId(fg, &fg_pid) : 0;
    uint32_t focus_flags = (fg_tid != 0 && fg_tid == GetCurrentThreadId())
        ? xingyu::ipc::kReqFlagForegroundThread
        : 0u;
    if (active_ctx_) {
        auto sens = QueryContextSensitivity(active_ctx_);
        if (sens == ContextSensitivity::PasswordOrDisabled) {
            focus_flags |= xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked;
        } else if (sens == ContextSensitivity::Unverified) {
            focus_flags |= xingyu::ipc::kReqFlagUnverifiedAiBlocked;
        }
    }
    DropPendingCommitsForOtherContext();
    auto reply = RoundTrip(
        xingyu::ipc::MsgType::FocusIn,
        proc_basename_utf8_.data(),
        static_cast<uint32_t>(proc_basename_utf8_.size()),
        focus_flags);
    if (reply.ok) {
        ApplyStateFlags(reply.state_flags, reply.is_composing, reply.state_revision);
        UpdateAiPollTimer();
        // W12: Register STA message window with server for instant native-TSF mouse-click commits
        if (reply.handled) {
            EnsurePollWindow();
            if (poll_hwnd_) {
                uint64_t raw_h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(poll_hwnd_));
                auto nr = RoundTrip(xingyu::ipc::MsgType::RegisterNotifyHwnd, &raw_h, sizeof(raw_h));
                if (nr.ok && nr.handled) notify_hwnd_registered_ = true;
            }
        }
    }
}

void XingYuTextService::SendFocusOut() {
    EndUiElements();
    EndActiveComposition();
    ++context_epoch_;
    DropPendingCommitsForOtherContext();
    last_ui_revision_ = 0;
    cached_composing_ = false;
    cached_ai_loading_ = false;
    shift_tap_vk_ = 0;
    shift_cancelled_ = false;
    UpdateAiPollTimer();
    RoundTrip(xingyu::ipc::MsgType::FocusOut, nullptr, 0);
}

void XingYuTextService::SendCaretRect(ITfContext* pic) {
    if (!pic || ui_policy_ == xingyu::ipc::UiPolicy::HostDraw) return;
    RECT rc{};
    auto* ses = new (std::nothrow) CaretRectEditSession(pic, rc);
    if (!ses) return;
    HRESULT hr_ses = S_OK;
    pic->RequestEditSession(client_id_, ses, TF_ES_SYNC | TF_ES_READ, &hr_ses);
    ses->Release();
    if (rc.left == 0 && rc.top == 0 && rc.right == 0 && rc.bottom == 0) {
        GUITHREADINFO gti{ sizeof(gti) };
        if (GetGUIThreadInfo(GetCurrentThreadId(), &gti) && gti.hwndCaret &&
            (gti.rcCaret.left != 0 || gti.rcCaret.top != 0 || gti.rcCaret.right != 0 || gti.rcCaret.bottom != 0)) {
            POINT tl{ gti.rcCaret.left, gti.rcCaret.top };
            POINT br{ gti.rcCaret.right, gti.rcCaret.bottom };
            ClientToScreen(gti.hwndCaret, &tl);
            ClientToScreen(gti.hwndCaret, &br);
            rc = { tl.x, tl.y, br.x, br.y };
        }
    }
    if (rc.left == 0 && rc.top == 0 && rc.right == 0 && rc.bottom == 0) return;
    if (cached_composing_ && has_sent_caret_ &&
        rc.left == last_sent_caret_.left && rc.top == last_sent_caret_.top &&
        rc.right == last_sent_caret_.right && rc.bottom == last_sent_caret_.bottom) {
        return; // Skip redundant UpdateCaretRect RTT when caret hasn't moved
    }
    xingyu::ipc::RectPayload rp{ rc.left, rc.top, rc.right, rc.bottom };
    auto reply = RoundTrip(xingyu::ipc::MsgType::UpdateCaretRect, &rp, sizeof(rp));
    // W17: Cache caret rect ONLY when server accepted ownership and handled the update!
    if (reply.ok && reply.handled) {
        last_sent_caret_ = rc;
        has_sent_caret_ = true;
    }
}

void XingYuTextService::SendUiPolicy(xingyu::ipc::UiPolicy policy, uint32_t revision) {
    ui_policy_ = policy;
    uint32_t rev_payload = revision;
    RoundTrip(xingyu::ipc::MsgType::SetUiPolicy, &rev_payload, sizeof(rev_payload));
}

void XingYuTextService::CommitText(ITfContext* pic, const std::string& utf8) {
    if (!pic) return;
    std::wstring wide = Utf8ToWide(utf8);
    if (wide.empty() && pending_commits_.empty()) return;
    ++comp_gen_; // TSF03B: Invalidate any queued async preedit before committing
    if (!wide.empty() && pending_commits_.size() < 16) {
        pic->AddRef();
        pending_commits_.push_back({ pic, context_epoch_, std::move(wide) });
    }
    PumpPendingCommits();
}

void XingYuTextService::UpdateCompositionText(ITfContext* pic, const std::wstring& text) {
    if (!pic) return;
    // W18: Bump monotonic preedit_seq_ so an earlier queued async session can NEVER overwrite a newer sync preedit!
    uint64_t seq = ++preedit_seq_;
    auto* ses = new (std::nothrow) UpdateCompositionEditSession(this, pic, context_epoch_, comp_gen_, seq, text);
    if (!ses) return;
    HRESULT hr_ses = S_OK;
    HRESULT hr = pic->RequestEditSession(client_id_, ses, TF_ES_SYNC | TF_ES_READWRITE, &hr_ses);
    if (hr == TS_E_SYNCHRONOUS || hr_ses == TS_E_SYNCHRONOUS) {
        pic->RequestEditSession(client_id_, ses, TF_ES_ASYNCDONTCARE | TF_ES_READWRITE, &hr_ses);
    }
    ses->Release();
}

void XingYuTextService::EndActiveComposition() {
    // TSF03B: ALWAYS bump comp_gen_ even if composition_ is null to cancel queued async preedits!
    ++comp_gen_;
    // W07: Finish any pending committed-but-unended composition via the unified deduplicated handler!
    TryClearPendingEndComposition();
    ITfComposition* owned_comp = nullptr;
    ITfContext* owned_ctx = nullptr;
    if (!DetachActiveComposition(nullptr, &owned_comp, &owned_ctx)) return;
    auto* ses = new (std::nothrow) EndSpecificCompositionEditSession(this, owned_ctx, owned_comp, context_epoch_, L"", false);
    if (ses) {
        HRESULT hr_ses = S_OK;
        HRESULT hr = owned_ctx->RequestEditSession(client_id_, ses, TF_ES_SYNC | TF_ES_READWRITE, &hr_ses);
        if (hr == TS_E_SYNCHRONOUS || hr_ses == TS_E_SYNCHRONOUS) {
            owned_ctx->RequestEditSession(client_id_, ses, TF_ES_ASYNCDONTCARE | TF_ES_READWRITE, &hr_ses);
        }
        ses->Release();
    }
    owned_comp->Release();
    owned_ctx->Release();
}

void XingYuTextService::SyncUiElements(
    ITfContext* pic, bool is_composing, const std::wstring& preedit,
    const std::string& snapshot_json, uint32_t revision) {
    if (!is_composing) {
        EndUiElements();
        EndActiveComposition();
        return;
    }

    if (pic != active_ctx_) {
        if (composition_ctx_ && composition_ctx_ != pic) {
            EndActiveComposition();
        }
        if (active_ctx_) active_ctx_->Release();
        active_ctx_ = pic;
        if (active_ctx_) active_ctx_->AddRef();
        if (reading_elem_) reading_elem_->SetContext(active_ctx_);
    }

    UiLessSnapshot snap{};
    bool has_snap = ParseUiLessSnapshotJson(snapshot_json, snap);
    if (!has_snap && !preedit.empty()) {
        snap.preedit = preedit;
    }
    if (cand_elem_ && has_snap) {
        cand_elem_->UpdateSnapshot(snap, revision);
    }
    if (reading_elem_) {
        reading_elem_->UpdatePreedit(has_snap && !snap.preedit.empty() ? snap.preedit : preedit);
    }

    if (ui_elem_mgr_ && cand_elem_) {
        if (cand_elem_id_ == TF_INVALID_UIELEMENTID) {
            BOOL show = TRUE;
            if (SUCCEEDED(ui_elem_mgr_->BeginUIElement(cand_elem_, &show, &cand_elem_id_))) {
                cand_elem_->SetShown(show);
                auto next_policy = show ? xingyu::ipc::UiPolicy::ServerDraw : xingyu::ipc::UiPolicy::HostDraw;
                if (ui_policy_ != next_policy) {
                    SendUiPolicy(next_policy, revision);
                }
            } else if (ui_policy_ == xingyu::ipc::UiPolicy::Unknown) {
                SendUiPolicy(xingyu::ipc::UiPolicy::ServerDraw, revision);
            }
        } else {
            ui_elem_mgr_->UpdateUIElement(cand_elem_id_);
        }
    } else if (ui_policy_ == xingyu::ipc::UiPolicy::Unknown) {
        SendUiPolicy(xingyu::ipc::UiPolicy::ServerDraw, revision);
    }

    if (ui_policy_ == xingyu::ipc::UiPolicy::HostDraw) {
        if (ui_elem_mgr_ && reading_elem_) {
            if (reading_elem_id_ == TF_INVALID_UIELEMENTID) {
                BOOL rshow = FALSE;
                if (SUCCEEDED(ui_elem_mgr_->BeginUIElement(reading_elem_, &rshow, &reading_elem_id_))) {
                    reading_elem_->SetShown(rshow);
                }
            } else {
                ui_elem_mgr_->UpdateUIElement(reading_elem_id_);
            }
        }
        UpdateCompositionText(pic, has_snap && !snap.preedit.empty() ? snap.preedit : preedit);
    }
    // IPC06: Advance last_ui_revision_ ONLY after UI elements actually consumed this snapshot!
    if (revision > 0) last_ui_revision_ = revision;
}

void XingYuTextService::EndUiElements() {
    if (ui_elem_mgr_) {
        if (cand_elem_id_ != TF_INVALID_UIELEMENTID) {
            ui_elem_mgr_->EndUIElement(cand_elem_id_);
            cand_elem_id_ = TF_INVALID_UIELEMENTID;
        }
        if (reading_elem_id_ != TF_INVALID_UIELEMENTID) {
            ui_elem_mgr_->EndUIElement(reading_elem_id_);
            reading_elem_id_ = TF_INVALID_UIELEMENTID;
        }
    }
    // IPC03: Clear stale snapshot and reset UI ownership so next composition negotiates cleanly!
    if (cand_elem_) cand_elem_->ClearSnapshot();
    if (reading_elem_) reading_elem_->UpdatePreedit(L"");
    ui_policy_ = xingyu::ipc::UiPolicy::Unknown;
    last_ui_revision_ = 0;
}

void XingYuTextService::HandleServerReply(ITfContext* pic, const IpcReply& reply) {
    if (!reply.ok) return;
    if (reply.is_composing && !notify_hwnd_registered_) {
        EnsurePollWindow();
        if (poll_hwnd_) {
            uint64_t raw_h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(poll_hwnd_));
            auto nr = RoundTrip(xingyu::ipc::MsgType::RegisterNotifyHwnd, &raw_h, sizeof(raw_h));
            if (nr.ok && nr.handled) notify_hwnd_registered_ = true;
        }
    }
    ApplyStateFlags(reply.state_flags, reply.is_composing, reply.state_revision);
    if (!reply.commit_utf8.empty()) {
        CommitText(pic, reply.commit_utf8);
    }
    SyncUiElements(pic, reply.is_composing, Utf8ToWide(reply.preedit_utf8), reply.snapshot_json, reply.state_revision);
    // IPC06: Re-evaluate AI poll timer AFTER UI policy negotiation has settled
    UpdateAiPollTimer();
}

void XingYuTextService::SelectCandidateFromHost(UINT index, uint32_t expected_revision) {
    xingyu::ipc::SelectCandidatePayload sp{ static_cast<int32_t>(index), expected_revision };
    HWND fg = GetForegroundWindow();
    DWORD fg_tid = fg ? GetWindowThreadProcessId(fg, nullptr) : 0;
    uint32_t fl = xingyu::ipc::kReqFlagWantSnapshot |
        ((fg_tid != 0 && fg_tid == GetCurrentThreadId()) ? xingyu::ipc::kReqFlagForegroundThread : 0u);
    auto reply = RoundTrip(xingyu::ipc::MsgType::SelectCandidate, &sp, sizeof(sp), fl);
    HandleServerReply(active_ctx_, reply);
}

void XingYuTextService::AbortCompositionFromHost() {
    auto reply = RoundTrip(xingyu::ipc::MsgType::CancelComposition, nullptr, 0);
    HandleServerReply(active_ctx_, reply);
}

void XingYuTextService::ToggleModeFromLangBar() {
    uint32_t mode_cmd = 0;
    HWND fg = GetForegroundWindow();
    DWORD fg_tid = fg ? GetWindowThreadProcessId(fg, nullptr) : 0;
    uint32_t fl = (fg_tid != 0 && fg_tid == GetCurrentThreadId()) ? xingyu::ipc::kReqFlagForegroundThread : 0u;
    auto reply = RoundTrip(xingyu::ipc::MsgType::ToggleMode, &mode_cmd, sizeof(mode_cmd), fl);
    HandleServerReply(active_ctx_, reply);
}

void XingYuTextService::EnsurePollWindow() {
    if (poll_hwnd_) return;
    WNDCLASSEXW wc{ sizeof(wc) };
    wc.lpfnWndProc = PollWndProc;
    wc.hInstance = g_hinst;
    wc.lpszClassName = kPollWndClass;
    RegisterClassExW(&wc);
    poll_hwnd_ = CreateWindowExW(0, kPollWndClass, L"", 0, 0, 0, 0, 0, HWND_MESSAGE, nullptr, g_hinst, this);
    if (poll_hwnd_ && g_wm_drain_commit != 0) {
        ChangeWindowMessageFilterEx(poll_hwnd_, g_wm_drain_commit, MSGFLT_ALLOW, nullptr);
    }
}

void XingYuTextService::DrainServerMouseCommit() {
    if (!active_ctx_) return;
    // W12: Pull queued mouse commits with explicit seq dedup & acknowledgment so timeouts never drop or duplicate commits!
    for (int guard = 0; guard < 16; ++guard) {
        xingyu::ipc::DrainCommitPayload dp{ last_acked_commit_seq_ };
        auto reply = RoundTrip(xingyu::ipc::MsgType::DrainPendingCommit, &dp, sizeof(dp));
        if (!reply.ok || !reply.handled) break;
        uint64_t seq = 0;
        auto pos = reply.snapshot_json.find("\"commit_seq\":");
        if (pos != std::string::npos) {
            seq = std::strtoull(reply.snapshot_json.c_str() + pos + 13, nullptr, 10);
        }
        if (seq > 0 && seq <= last_acked_commit_seq_) {
            // Already committed locally; send one more ack to ensure server pops it
            xingyu::ipc::DrainCommitPayload ack{ last_acked_commit_seq_ };
            RoundTrip(xingyu::ipc::MsgType::DrainPendingCommit, &ack, sizeof(ack));
            break;
        }
        HandleServerReply(active_ctx_, reply);
        if (seq > last_acked_commit_seq_) {
            last_acked_commit_seq_ = seq;
        } else {
            break;
        }
    }
}

void XingYuTextService::DestroyPollWindow() {
    if (poll_hwnd_) {
        KillTimer(poll_hwnd_, kAiPollTimerId);
        DestroyWindow(poll_hwnd_);
        poll_hwnd_ = nullptr;
    }
    ai_poll_running_ = false;
    poll_fail_streak_ = 0;
}

void XingYuTextService::UpdateAiPollTimer() {
    bool want_poll = (ui_policy_ == xingyu::ipc::UiPolicy::HostDraw) && cached_ai_loading_ && cached_composing_;
    if (want_poll && !ai_poll_running_) {
        EnsurePollWindow();
        if (poll_hwnd_ && SetTimer(poll_hwnd_, kAiPollTimerId, 45, nullptr) != 0) {
            ai_poll_running_ = true;
            poll_fail_streak_ = 0;
        }
    } else if (!want_poll && ai_poll_running_) {
        if (poll_hwnd_) KillTimer(poll_hwnd_, kAiPollTimerId);
        ai_poll_running_ = false;
        poll_fail_streak_ = 0;
    }
}

void XingYuTextService::PollUiLessSnapshot() {
    if (ui_policy_ != xingyu::ipc::UiPolicy::HostDraw || !cached_composing_) {
        UpdateAiPollTimer();
        return;
    }
    auto reply = RoundTrip(xingyu::ipc::MsgType::GetSnapshot, nullptr, 0, xingyu::ipc::kReqFlagWantSnapshot);
    // W05: Require reply.ok && reply.handled (ownership confirmed) before accepting poll snapshot
    if (!reply.ok || !reply.handled) {
        if (++poll_fail_streak_ >= 5) {
            cached_ai_loading_ = false;
            UpdateAiPollTimer();
        }
        return;
    }
    poll_fail_streak_ = 0;
    // IPC06: Compare against last_ui_revision_ (NOT shm-synced last_revision_) so HostDraw never misses AI updates!
    bool rev_changed = (reply.state_revision != last_ui_revision_);
    ApplyStateFlags(reply.state_flags, reply.is_composing, reply.state_revision);
    if (rev_changed) {
        SyncUiElements(active_ctx_, reply.is_composing, Utf8ToWide(reply.preedit_utf8), reply.snapshot_json, reply.state_revision);
    }
    UpdateAiPollTimer();
}

LRESULT CALLBACK XingYuTextService::PollWndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* self = reinterpret_cast<XingYuTextService*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(cs->lpCreateParams));
        return TRUE;
    }
    if (self && msg == WM_TIMER && wp == kAiPollTimerId) {
        self->PollUiLessSnapshot();
        return 0;
    }
    if (self && g_wm_drain_commit != 0 && msg == g_wm_drain_commit) {
        if (static_cast<uint32_t>(wp) == self->session_id_ &&
            static_cast<uint32_t>(lp) == self->context_epoch_) {
            self->DrainServerMouseCommit();
        }
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

// ---------- ITfThreadMgrEventSink & ITfCompositionSink ----------

STDMETHODIMP XingYuTextService::OnSetFocus(BOOL fForeground) {
    if (!fForeground) {
        SendFocusOut();
    } else if (thread_mgr_) {
        // TSF05: Restore focus cleanly when host regains foreground
        ITfDocumentMgr* focus_dim = nullptr;
        if (SUCCEEDED(thread_mgr_->GetFocus(&focus_dim)) && focus_dim) {
            SendFocusIn(focus_dim);
            focus_dim->Release();
        }
    }
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnSetFocus(ITfDocumentMgr* pdimFocus, ITfDocumentMgr* pdimPrevFocus) {
    if (pdimFocus != pdimPrevFocus) {
        SendFocusOut();
        if (pdimFocus) {
            SendFocusIn(pdimFocus);
        }
    }
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnPushContext(ITfContext* pic) {
    // TSF04: Verify context belongs to focused document manager & cancel server composition cleanly
    if (!pic || !IsContextInFocusedDoc(pic)) return S_OK;
    if (pic != active_ctx_) {
        RoundTrip(xingyu::ipc::MsgType::CancelComposition, nullptr, 0);
        EndUiElements();
        EndActiveComposition();
        ++context_epoch_;
        DropPendingCommitsForOtherContext();
        cached_composing_ = false;
        cached_ai_loading_ = false;
        UpdateAiPollTimer();
        if (active_ctx_) active_ctx_->Release();
        active_ctx_ = pic;
        active_ctx_->AddRef();
        if (reading_elem_) reading_elem_->SetContext(active_ctx_);
    }
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnPopContext(ITfContext* pic) {
    if (!pic) return S_OK;
    if (pic == composition_ctx_ || pic == active_ctx_ || IsContextInFocusedDoc(pic)) {
        RoundTrip(xingyu::ipc::MsgType::CancelComposition, nullptr, 0);
        EndUiElements();
        EndActiveComposition();
        ++context_epoch_;
        DropPendingCommitsForOtherContext();
        cached_composing_ = false;
        cached_ai_loading_ = false;
        UpdateAiPollTimer();
        if (active_ctx_ == pic) {
            active_ctx_->Release();
            active_ctx_ = nullptr;
            if (active_doc_mgr_) active_doc_mgr_->GetTop(&active_ctx_);
            if (reading_elem_) reading_elem_->SetContext(active_ctx_);
        }
    }
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnCompositionTerminated(TfEditCookie, ITfComposition* pComposition) {
    // TSF05: Only handle termination of the CURRENT active composition
    if (!composition_ || (pComposition && pComposition != composition_)) {
        return S_OK;
    }
    ++comp_gen_;
    ClearCompositionRef(composition_);
    EndUiElements();
    cached_composing_ = false;
    cached_ai_loading_ = false;
    UpdateAiPollTimer();
    RoundTrip(xingyu::ipc::MsgType::CancelComposition, nullptr, 0);
    return S_OK;
}

// ---------- ITfKeyEventSink (Pure TestKey vs Single-Execution KeyDown/KeyUp) ----------

STDMETHODIMP XingYuTextService::OnTestKeyDown(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    UINT vk = static_cast<UINT>(wParam);
    BYTE ks[256]{};
    GetKeyboardState(ks);

    // KEY02: Track Shift press cleanly; for ANY non-Shift key while Shift tap is armed, cancel the tap
    // right here WITHOUT returning *pfEaten=TRUE unless ShouldEatKeyDown agrees (never swallow Shift+R/W/! chord keys!)
    UINT sh = NormalizeShiftVk(vk, lParam);
    if (sh != 0) {
        *pfEaten = TRUE;
        return S_OK;
    }
    if (shift_tap_vk_ != 0 && !shift_cancelled_) {
        shift_cancelled_ = true;
        shift_tap_vk_ = 0;
    }
    *pfEaten = ShouldEatKeyDown(pic, wParam, ks) ? TRUE : FALSE;
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnKeyDown(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    UINT vk = static_cast<UINT>(wParam);
    BYTE ks[256]{};
    GetKeyboardState(ks);

    // KEY02: Independent Left/Right Shift press tracking; ALWAYS return FALSE so host/games stay balanced!
    UINT sh = NormalizeShiftVk(vk, lParam);
    if (sh != 0) {
        *pfEaten = FALSE;
        bool is_repeat = (lParam & (1LL << 30)) != 0;
        bool other_mod = (ks[VK_CONTROL] & 0x80) || (ks[VK_MENU] & 0x80) ||
                         (ks[VK_LWIN] & 0x80) || (ks[VK_RWIN] & 0x80);
        bool other_shift = (sh == VK_LSHIFT && (ks[VK_RSHIFT] & 0x80)) ||
                           (sh == VK_RSHIFT && (ks[VK_LSHIFT] & 0x80));
        bool mouse_down = (GetAsyncKeyState(VK_LBUTTON) & 0x8000) || (GetAsyncKeyState(VK_RBUTTON) & 0x8000);
        // W19: Cancel ShiftTap immediately if ANY non-modifier key (e.g. 'W' in games) is already held down!
        bool non_mod_held = false;
        for (UINT k = 0x08; k <= 0xFE; ++k) {
            if (k == VK_SHIFT || k == VK_LSHIFT || k == VK_RSHIFT ||
                k == VK_CONTROL || k == VK_LCONTROL || k == VK_RCONTROL ||
                k == VK_MENU || k == VK_LMENU || k == VK_RMENU ||
                k == VK_LWIN || k == VK_RWIN ||
                k == VK_CAPITAL || k == VK_NUMLOCK || k == VK_SCROLL) {
                continue;
            }
            if ((ks[k] & 0x80) != 0) {
                non_mod_held = true;
                break;
            }
        }
        if (is_repeat || other_mod || other_shift || mouse_down || non_mod_held ||
            QueryContextSensitivity(pic) == ContextSensitivity::PasswordOrDisabled) {
            shift_cancelled_ = true;
            shift_tap_vk_ = 0;
        } else if (shift_tap_vk_ == 0) {
            shift_tap_vk_ = sh;
            shift_press_tick_ = GetTickCount64();
            shift_cancelled_ = false;
        } else if (shift_tap_vk_ != sh) {
            shift_cancelled_ = true;
            shift_tap_vk_ = 0;
        }
        return S_OK;
    }

    // Any other key pressed cancels Shift tap
    shift_cancelled_ = true;
    shift_tap_vk_ = 0;

    ContextSensitivity sens = ContextSensitivity::Normal;
    if (!ShouldEatKeyDown(pic, wParam, ks, &sens)) {
        *pfEaten = FALSE;
        return S_OK;
    }

    int32_t mask = 0;
    int32_t kc = VkToX11Keycode(vk, lParam, ks, mask, false);
    if (kc == 0) {
        *pfEaten = FALSE;
        return S_OK;
    }

    // W17: Query caret on every keystroke so moving/scrolling/multi-monitor host windows always stay tracked
    // (SendCaretRect itself skips IPC RTT whenever coordinates haven't changed!)
    SendCaretRect(pic);
    // Block Tab AI upload when context sensitivity could not be verified (Unverified),
    // while keeping local Chinese/Shuangpin typing 100% responsive without tripping confirmed-password guard!
    if (sens == ContextSensitivity::Unverified && vk == VK_TAB) {
        *pfEaten = FALSE;
        return S_OK;
    }
    HWND fg_key = GetForegroundWindow();
    DWORD fg_key_tid = fg_key ? GetWindowThreadProcessId(fg_key, nullptr) : 0;
    xingyu::ipc::KeyPayload kp{ kc, mask };
    uint32_t flags = (fg_key_tid != 0 && fg_key_tid == GetCurrentThreadId())
        ? xingyu::ipc::kReqFlagForegroundThread
        : 0u;
    if (sens == ContextSensitivity::PasswordOrDisabled) {
        flags |= xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked;
    } else if (sens == ContextSensitivity::Unverified) {
        flags |= xingyu::ipc::kReqFlagUnverifiedAiBlocked;
    }
    auto reply = RoundTrip(xingyu::ipc::MsgType::KeyDown, &kp, sizeof(kp), flags);
    if (!reply.ok) {
        // W04: If IPC timed out/disconnected while composing, terminate local composition & bump epoch
        // so reconnect starts fresh instead of re-attaching a desynchronized composition!
        if (cached_composing_) {
            EndUiElements();
            EndActiveComposition();
            ++context_epoch_;
            DropPendingCommitsForOtherContext();
            cached_composing_ = false;
            cached_ai_loading_ = false;
            UpdateAiPollTimer();
        }
        *pfEaten = FALSE;
        return S_OK;
    }

    *pfEaten = reply.handled ? TRUE : FALSE;
    HandleServerReply(pic, reply);
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnTestKeyUp(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    SyncSharedState();
    UINT sh = NormalizeShiftVk(static_cast<UINT>(wParam), lParam);
    if (sh != 0 && sh == shift_tap_vk_ && !shift_cancelled_ && cached_shift_switch_ &&
        QueryContextSensitivity(pic) != ContextSensitivity::PasswordOrDisabled) {
        // Request OnKeyUp notification; OnKeyUp returns FALSE so games/apps ALWAYS get balanced Shift KeyUp!
        *pfEaten = TRUE;
        return S_OK;
    }
    *pfEaten = FALSE;
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnKeyUp(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    // KEY02: NEVER swallow Shift KeyUp from host apps/games!
    *pfEaten = FALSE;

    UINT sh = NormalizeShiftVk(static_cast<UINT>(wParam), lParam);
    if (sh != 0) {
        UINT armed = shift_tap_vk_;
        bool cancelled = shift_cancelled_;
        ULONGLONG elapsed = GetTickCount64() - shift_press_tick_;
        shift_tap_vk_ = 0;
        shift_cancelled_ = false;

        BYTE ks[256]{};
        GetKeyboardState(ks);
        bool other_mod = (ks[VK_CONTROL] & 0x80) || (ks[VK_MENU] & 0x80) ||
                         (ks[VK_LWIN] & 0x80) || (ks[VK_RWIN] & 0x80);
        bool mouse_down = (GetAsyncKeyState(VK_LBUTTON) & 0x8000) || (GetAsyncKeyState(VK_RBUTTON) & 0x8000);
        SyncSharedState();
        if (sh == armed && !cancelled && !other_mod && !mouse_down &&
            elapsed <= kMaxShiftTapMs && cached_shift_switch_ &&
            QueryContextSensitivity(pic) != ContextSensitivity::PasswordOrDisabled) {
            HWND fg_sh = GetForegroundWindow();
            DWORD fg_sh_tid = fg_sh ? GetWindowThreadProcessId(fg_sh, nullptr) : 0;
            uint32_t sh_flags = (fg_sh_tid != 0 && fg_sh_tid == GetCurrentThreadId())
                ? xingyu::ipc::kReqFlagForegroundThread
                : 0u;
            auto reply = RoundTrip(xingyu::ipc::MsgType::ShiftTap, nullptr, 0, sh_flags);
            HandleServerReply(pic, reply);
        }
    }
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnPreservedKey(ITfContext*, REFGUID, BOOL* pfEaten) {
    if (pfEaten) *pfEaten = FALSE;
    return S_OK;
}

} // namespace xingyu::tsf
