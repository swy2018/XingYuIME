#include "shim_service.h"
#include <olectl.h>
#include <strsafe.h>
#include <new>

namespace xingyu::tsf {
std::atomic<long> g_dll_ref_count{ 0 };
HINSTANCE g_hinst = nullptr;
} // namespace xingyu::tsf

namespace {

class ClassFactory final : public IClassFactory {
public:
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_IClassFactory)) {
            *ppv = static_cast<IClassFactory*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++xingyu::tsf::g_dll_ref_count; }
    STDMETHODIMP_(ULONG) Release() override { return --xingyu::tsf::g_dll_ref_count; }
    STDMETHODIMP CreateInstance(IUnknown* pUnkOuter, REFIID riid, void** ppv) override {
        if (pUnkOuter) return CLASS_E_NOAGGREGATION;
        auto* svc = new (std::nothrow) xingyu::tsf::XingYuShimTextService();
        if (!svc) return E_OUTOFMEMORY;
        HRESULT hr = svc->QueryInterface(riid, ppv);
        svc->Release();
        return hr;
    }
    STDMETHODIMP LockServer(BOOL fLock) override {
        if (fLock) ++xingyu::tsf::g_dll_ref_count;
        else --xingyu::tsf::g_dll_ref_count;
        return S_OK;
    }
};

ClassFactory g_factory;

} // namespace

BOOL WINAPI DllMain(HINSTANCE hinst, DWORD reason, LPVOID lpReserved) {
    (void)lpReserved;
    if (reason == DLL_PROCESS_ATTACH) {
        xingyu::tsf::g_hinst = hinst;
        DisableThreadLibraryCalls(hinst);
    }
    return TRUE;
}

STDAPI DllCanUnloadNow() {
    // R2: Each loaded/reaping CoreModuleEntry pins g_dll_ref_count until FreeLibrary returns.
    xingyu::tsf::ReapRetiredCoreModules();
    return xingyu::tsf::g_dll_ref_count.load(std::memory_order_acquire) == 0 ? S_OK : S_FALSE;
}

STDAPI DllGetClassObject(REFCLSID rclsid, REFIID riid, LPVOID* ppv) {
    if (!IsEqualCLSID(rclsid, xingyu::tsf::CLSID_XingYuTextService)) {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    return g_factory.QueryInterface(riid, ppv);
}

STDAPI DllRegisterServer() {
    wchar_t clsid_str[64]{};
    if (StringFromGUID2(xingyu::tsf::CLSID_XingYuTextService, clsid_str, 64) == 0) {
        return E_FAIL;
    }

    wchar_t dll_path[MAX_PATH]{};
    DWORD path_len = GetModuleFileNameW(xingyu::tsf::g_hinst, dll_path, MAX_PATH);
    if (path_len == 0 || path_len >= MAX_PATH) {
        return HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER);
    }

    wchar_t key_path[128]{};
    if (FAILED(StringCchPrintfW(key_path, 128, L"CLSID\\%s", clsid_str))) {
        return E_FAIL;
    }

    HKEY hkey = nullptr;
    LSTATUS st = RegCreateKeyExW(HKEY_CLASSES_ROOT, key_path, 0, nullptr, 0, KEY_WRITE, nullptr, &hkey, nullptr);
    if (st != ERROR_SUCCESS) return HRESULT_FROM_WIN32(st);

    const wchar_t* desc = L"星语输入法";
    st = RegSetValueExW(hkey, nullptr, 0, REG_SZ, reinterpret_cast<const BYTE*>(desc),
        static_cast<DWORD>((wcslen(desc) + 1) * sizeof(wchar_t)));
    if (st != ERROR_SUCCESS) {
        RegCloseKey(hkey);
        return HRESULT_FROM_WIN32(st);
    }

    HKEY hsub = nullptr;
    st = RegCreateKeyExW(hkey, L"InprocServer32", 0, nullptr, 0, KEY_WRITE, nullptr, &hsub, nullptr);
    RegCloseKey(hkey);
    if (st != ERROR_SUCCESS) return HRESULT_FROM_WIN32(st);

    st = RegSetValueExW(hsub, nullptr, 0, REG_SZ, reinterpret_cast<const BYTE*>(dll_path),
        static_cast<DWORD>((path_len + 1) * sizeof(wchar_t)));
    if (st == ERROR_SUCCESS) {
        const wchar_t* tm = L"Apartment";
        st = RegSetValueExW(hsub, L"ThreadingModel", 0, REG_SZ, reinterpret_cast<const BYTE*>(tm),
            static_cast<DWORD>((wcslen(tm) + 1) * sizeof(wchar_t)));
    }
    RegCloseKey(hsub);
    if (st != ERROR_SUCCESS) return HRESULT_FROM_WIN32(st);

    ITfInputProcessorProfiles* profiles = nullptr;
    HRESULT hr = CoCreateInstance(
        CLSID_TF_InputProcessorProfiles, nullptr, CLSCTX_INPROC_SERVER,
        IID_ITfInputProcessorProfiles, reinterpret_cast<void**>(&profiles));
    if (FAILED(hr) || !profiles) return FAILED(hr) ? hr : E_FAIL;

    // Resolve xingyu.ico beside XingYuTSF.dll (or parent dir for x86\XingYuTSF.dll)
    wchar_t icon_path[MAX_PATH]{};
    StringCchCopyW(icon_path, MAX_PATH, dll_path);
    if (wchar_t* slash = wcsrchr(icon_path, L'\\')) {
        *(slash + 1) = L'\0';
        wchar_t cand1[MAX_PATH]{};
        wchar_t cand2[MAX_PATH]{};
        StringCchPrintfW(cand1, MAX_PATH, L"%sxingyu.ico", icon_path);
        StringCchPrintfW(cand2, MAX_PATH, L"%s..\\xingyu.ico", icon_path);
        if (GetFileAttributesW(cand1) != INVALID_FILE_ATTRIBUTES) {
            StringCchCopyW(icon_path, MAX_PATH, cand1);
        } else if (GetFileAttributesW(cand2) != INVALID_FILE_ATTRIBUTES) {
            StringCchCopyW(icon_path, MAX_PATH, cand2);
        } else {
            StringCchCopyW(icon_path, MAX_PATH, dll_path);
        }
    }

    const wchar_t* profile_desc = L"星语输入法 · 原生版";
    hr = profiles->Register(xingyu::tsf::CLSID_XingYuTextService);
    if (SUCCEEDED(hr)) {
        hr = profiles->AddLanguageProfile(
            xingyu::tsf::CLSID_XingYuTextService,
            MAKELANGID(LANG_CHINESE, SUBLANG_CHINESE_SIMPLIFIED),
            xingyu::tsf::GUID_XingYuProfile,
            profile_desc, static_cast<ULONG>(wcslen(profile_desc)),
            icon_path, static_cast<ULONG>(wcslen(icon_path)), 0);
    }
    profiles->Release();
    if (FAILED(hr)) return hr;

    ITfCategoryMgr* cat = nullptr;
    hr = CoCreateInstance(
        CLSID_TF_CategoryMgr, nullptr, CLSCTX_INPROC_SERVER,
        IID_ITfCategoryMgr, reinterpret_cast<void**>(&cat));
    if (FAILED(hr) || !cat) return FAILED(hr) ? hr : E_FAIL;

    const GUID cats[] = {
        GUID_TFCAT_TIP_KEYBOARD,
        GUID_TFCAT_TIPCAP_SECUREMODE,
        GUID_TFCAT_TIPCAP_UIELEMENTENABLED,
        GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
        GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
        GUID_TFCAT_TIPCAP_COMLESS,
        GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT,
    };
    for (const auto& c : cats) {
        hr = cat->RegisterCategory(xingyu::tsf::CLSID_XingYuTextService, c, xingyu::tsf::CLSID_XingYuTextService);
        if (FAILED(hr)) break;
    }
    cat->Release();
    return hr;
}

STDAPI DllUnregisterServer() {
    ITfCategoryMgr* cat = nullptr;
    if (SUCCEEDED(CoCreateInstance(CLSID_TF_CategoryMgr, nullptr, CLSCTX_INPROC_SERVER, IID_ITfCategoryMgr, reinterpret_cast<void**>(&cat))) && cat) {
        const GUID cats[] = {
            GUID_TFCAT_TIP_KEYBOARD,
            GUID_TFCAT_TIPCAP_SECUREMODE,
            GUID_TFCAT_TIPCAP_UIELEMENTENABLED,
            GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
            GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
            GUID_TFCAT_TIPCAP_COMLESS,
            GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT,
        };
        for (const auto& c : cats) {
            cat->UnregisterCategory(xingyu::tsf::CLSID_XingYuTextService, c, xingyu::tsf::CLSID_XingYuTextService);
        }
        cat->Release();
    }
    ITfInputProcessorProfiles* profiles = nullptr;
    if (SUCCEEDED(CoCreateInstance(CLSID_TF_InputProcessorProfiles, nullptr, CLSCTX_INPROC_SERVER, IID_ITfInputProcessorProfiles, reinterpret_cast<void**>(&profiles))) && profiles) {
        profiles->Unregister(xingyu::tsf::CLSID_XingYuTextService);
        profiles->Release();
    }
    wchar_t clsid_str[64]{};
    if (StringFromGUID2(xingyu::tsf::CLSID_XingYuTextService, clsid_str, 64) > 0) {
        wchar_t key_path[128]{};
        if (SUCCEEDED(StringCchPrintfW(key_path, 128, L"CLSID\\%s", clsid_str))) {
            RegDeleteTreeW(HKEY_CLASSES_ROOT, key_path);
        }
    }
    return S_OK;
}
