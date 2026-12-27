import ctypes
import json
import os
import shutil
import struct
import subprocess
import tempfile
import time
import urllib.request

ROOT_DIR = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
FFI_DLL = os.path.join(ROOT_DIR, "target", "release", "xingyu_ffi.dll")
SYNC_EXE = os.path.join(ROOT_DIR, "target", "release", "xingyu-sync-server.exe")
SERVER_EXE = os.path.join(ROOT_DIR, "platforms", "windows", "build", "XingYuServer.exe")
RIME_DLL = os.environ.get("XINGYU_RIME_DLL", os.path.join(os.environ.get("LOCALAPPDATA", ""), "XingYuIME", "runtime", "rime.dll"))
RIME_SHARED = os.environ.get("XINGYU_RIME_SHARED", os.path.join(os.environ.get("LOCALAPPDATA", ""), "XingYuIME", "runtime", "shared"))
RIME_LIVE_USER = os.environ.get("XINGYU_RIME_USER", os.path.join(os.environ.get("APPDATA", ""), "Rime"))

ffi = ctypes.CDLL(FFI_DLL)
ffi.xingyu_open.argtypes = [ctypes.c_char_p]
ffi.xingyu_open.restype = ctypes.c_void_p
ffi.xingyu_close.argtypes = [ctypes.c_void_p]
ffi.xingyu_free_string.argtypes = [ctypes.c_void_p]
ffi.xingyu_attach_rime.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_char_p]
ffi.xingyu_attach_rime.restype = ctypes.c_int
ffi.xingyu_process_key.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int]
ffi.xingyu_process_key.restype = ctypes.c_void_p
ffi.xingyu_focus_app.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
ffi.xingyu_focus_app.restype = ctypes.c_void_p
ffi.xingyu_shift_tap.argtypes = [ctypes.c_void_p]
ffi.xingyu_shift_tap.restype = ctypes.c_void_p
ffi.xingyu_toggle_mode.argtypes = [ctypes.c_void_p, ctypes.c_uint]
ffi.xingyu_toggle_mode.restype = ctypes.c_void_p
ffi.xingyu_candidate_action.argtypes = [
    ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_char_p,
    ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p,
]
ffi.xingyu_candidate_action.restype = ctypes.c_void_p
ffi.xingyu_select_candidate_rev.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_uint64]
ffi.xingyu_select_candidate_rev.restype = ctypes.c_void_p
ffi.xingyu_reload_settings.argtypes = [ctypes.c_void_p]
ffi.xingyu_reload_settings.restype = ctypes.c_int
ffi.xingyu_get_settings_json.argtypes = [ctypes.c_void_p]
ffi.xingyu_get_settings_json.restype = ctypes.c_void_p


def take_json(ptr):
    assert ptr, "null FFI string returned"
    raw = ctypes.cast(ptr, ctypes.c_char_p).value.decode("utf-8")
    ffi.xingyu_free_string(ptr)
    return json.loads(raw)


def ipc_v2_call(pipe, msg_type, payload=b"", session_id=1, epoch=1, seq=1, ui_policy=0, flags=0):
    hdr = struct.pack("<IIIIIIII", 2, msg_type, session_id, epoch, seq, ui_policy, flags, len(payload))
    pipe.write(hdr + payload)
    raw_rh = pipe.read(32)
    assert len(raw_rh) == 32, f"short IPC v2 response header: {len(raw_rh)}"
    ver, handled, comp, st_flags, rev, cbytes, pbytes, sbytes = struct.unpack("<IIIIIIII", raw_rh)
    commit = pipe.read(cbytes).decode("utf-8") if cbytes else ""
    preedit = pipe.read(pbytes).decode("utf-8") if pbytes else ""
    snap_raw = pipe.read(sbytes).decode("utf-8") if sbytes else ""
    return {
        "ver": ver,
        "handled": handled,
        "is_composing": comp,
        "state_flags": st_flags,
        "revision": rev,
        "commit": commit,
        "preedit": preedit,
        "snapshot": json.loads(snap_raw) if snap_raw else None,
    }


tmp = tempfile.mkdtemp(prefix="xingyu_phase15_e2e_")
sync_proc = None
srv_proc = None
try:
    # 1. Prepare isolated shadow Rime dir (zero mutation to user's live Rime!)
    shadow_rime = os.path.join(tmp, "rime_user")
    shutil.copytree(
        os.path.join(RIME_LIVE_USER, "build"),
        os.path.join(shadow_rime, "build"),
        ignore=shutil.ignore_patterns("*.userdb"),
    )
    shutil.copytree(os.path.join(RIME_LIVE_USER, "lua"), os.path.join(shadow_rime, "lua"))
    for fn in os.listdir(RIME_LIVE_USER):
        p = os.path.join(RIME_LIVE_USER, fn)
        if os.path.isfile(p) and fn.endswith(".yaml"):
            shutil.copy2(p, os.path.join(shadow_rime, fn))

    # 2. Test xingyu_ffi.dll + REAL BSD-3-Clause librime.dll + CRDT + phrases + brackets + per-app memory
    data_dir = os.path.join(tmp, "xingyu_data")
    h = ffi.xingyu_open(data_dir.encode())
    assert h, "xingyu_open failed"
    os.add_dll_directory(os.path.dirname(RIME_DLL))
    ok = ffi.xingyu_attach_rime(h, RIME_DLL.encode(), RIME_SHARED.encode(), shadow_rime.encode())
    assert ok == 1, "xingyu_attach_rime failed"

    for ch in "woui":
        res = take_json(ffi.xingyu_process_key(h, ord(ch), 0))
    snap = res["snapshot"]
    cands0 = [c["text"] for c in snap["candidates"][:5]]
    assert len(cands0) >= 3, f"expected candidates for woui, got {cands0}"
    print(f"PASS [ffi_librime_woui] preedit={snap['preedit']!r} cands={cands0}")

    # Pin candidate #2 via FFI hover action
    target = cands0[2]
    act_res = take_json(ffi.xingyu_candidate_action(
        h, b"pin", b"wanxiang_pro", b"woui", target.encode("utf-8"), 3, b""
    ))
    cands1 = [c["text"] for c in act_res["snapshot"]["candidates"][:5]]
    assert cands1[0] == target and act_res["snapshot"]["candidates"][0]["is_pinned"] is True
    print(f"PASS [ffi_crdt_pin] {cands0} -> {cands1}")

    # Delete candidate #1 via FFI hover action
    del_word = cands1[1]
    del_res = take_json(ffi.xingyu_candidate_action(
        h, b"delete", b"wanxiang_pro", b"woui", del_word.encode("utf-8"), 2, b""
    ))
    cands2 = [c["text"] for c in del_res["snapshot"]["candidates"][:5]]
    assert del_word not in cands2
    print(f"PASS [ffi_crdt_delete] deleted={del_word!r} remaining={cands2}")

    # Pressing '1' commits pinned displayed #1 candidate
    pick_pinned = take_json(ffi.xingyu_process_key(h, ord("1"), 0))
    assert pick_pinned["commit"] == target, f"expected pinned {target!r}, got {pick_pinned['commit']!r}"
    print(f"PASS [ffi_mapped_selection] key '1' committed pinned {pick_pinned['commit']!r}")

    # Built-in `[` / `]` select-char (以词定字)
    for ch in "woui":
        br_in = take_json(ffi.xingyu_process_key(h, ord(ch), 0))
    top_word = br_in["snapshot"]["candidates"][0]["text"]
    br_pick = take_json(ffi.xingyu_process_key(h, ord("]"), 0))
    assert br_pick["commit"] == top_word[-1], f"expected last char {top_word[-1]!r}, got {br_pick['commit']!r}"
    print(f"PASS [ffi_bracket_select_char] {top_word!r} + ']' -> {br_pick['commit']!r}")

    # Built-in Custom Phrase macro expansion (`rq` -> YYYY-MM-DD)
    for ch in "rq":
        rq_res = take_json(ffi.xingyu_process_key(h, ord(ch), 0))
    rq_top = rq_res["snapshot"]["candidates"][0]["text"]
    assert len(rq_top) == 10 and rq_top[4] == "-" and rq_top[7] == "-", f"unexpected rq macro: {rq_top!r}"
    rq_pick = take_json(ffi.xingyu_process_key(h, ord("1"), 0))
    assert rq_pick["commit"] == rq_top
    print(f"PASS [ffi_custom_phrase_macro] 'rq' -> {rq_pick['commit']!r}")

    # Built-in Per-App CN/EN memory (`cmd.exe` defaults English, `League of Legends.exe` defaults Chinese)
    f_cmd = take_json(ffi.xingyu_focus_app(h, b"cmd.exe"))
    assert f_cmd["snapshot"]["is_ascii_mode"] is True
    f_lol = take_json(ffi.xingyu_focus_app(h, b"League of Legends.exe"))
    assert f_lol["snapshot"]["is_ascii_mode"] is False
    # Shift tap toggles LOL to English, then back to Chinese
    sh1 = take_json(ffi.xingyu_shift_tap(h))
    assert sh1["snapshot"]["is_ascii_mode"] is True
    sh2 = take_json(ffi.xingyu_shift_tap(h))
    assert sh2["snapshot"]["is_ascii_mode"] is False
    print("PASS [ffi_per_app_memory_and_shift_tap] cmd.exe=EN, League of Legends.exe=CN, ShiftTap toggles cleanly")

    # Mode toggles (TW Traditional + Accent Picker)
    tw_on = take_json(ffi.xingyu_toggle_mode(h, 1))
    assert tw_on["snapshot"]["is_traditional"] is True and tw_on["snapshot"]["mode_badge"] == "繁"
    tw_off = take_json(ffi.xingyu_toggle_mode(h, 1))
    assert tw_off["snapshot"]["is_traditional"] is False
    ac_res = take_json(ffi.xingyu_process_key(h, 0x27, (1 << 2) | (1 << 0)))
    assert ac_res["snapshot"]["candidates"][0]["text"] == "é"
    ac_pick = take_json(ffi.xingyu_process_key(h, ord("1"), 0))
    assert ac_pick["commit"] == "é"
    print("PASS [ffi_mode_toggle_and_accent_picker] TW='繁' & Ctrl+Shift+' -> 'é'")

    # RUST01: Revision-tagged selection rejects stale revision and commits exact matching revision
    for ch in "woui":
        rev_in = take_json(ffi.xingyu_process_key(h, ord(ch), 0))
    cur_rev = rev_in["revision"]
    expected_word = rev_in["snapshot"]["candidates"][0]["text"]
    stale_pick = take_json(ffi.xingyu_select_candidate_rev(h, 0, cur_rev - 1))
    assert stale_pick["commit"] is None and stale_pick["handled"] is False, f"expected stale reject, got {stale_pick}"
    exact_pick = take_json(ffi.xingyu_select_candidate_rev(h, 0, cur_rev))
    assert exact_pick["commit"] == expected_word, f"expected {expected_word!r}, got {exact_pick['commit']!r}"
    print(f"PASS [ffi_revision_guarded_select] stale rev={cur_rev-1} rejected, exact rev={cur_rev} -> {expected_word!r}")

    # RUST05: reload_settings preserves current app's active ascii_mode
    f_cmd2 = take_json(ffi.xingyu_focus_app(h, b"cmd.exe"))
    assert f_cmd2["snapshot"]["is_ascii_mode"] is True
    assert ffi.xingyu_reload_settings(h) == 1
    f_after = take_json(ffi.xingyu_process_key(h, ord("a"), 0))
    assert f_after["snapshot"]["is_ascii_mode"] is True, "reload_settings lost active app ascii_mode!"
    print("PASS [ffi_reload_preserves_app_ascii] cmd.exe stayed ascii_mode=True across reload")

    ffi.xingyu_close(h)

    # 3. Test live xingyu-sync-server.exe HTTP health
    sync_dir = os.path.join(tmp, "sync_db")
    env = os.environ.copy()
    env["XINGYU_DATA_DIR"] = sync_dir
    env["XINGYU_BIND"] = "127.0.0.1:18895"
    sync_proc = subprocess.Popen([SYNC_EXE], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    for _ in range(30):
        try:
            with urllib.request.urlopen("http://127.0.0.1:18895/health", timeout=1) as r:
                body = json.loads(r.read().decode())
                if body.get("status") == "ok":
                    break
        except Exception:
            time.sleep(0.1)
    else:
        raise RuntimeError("sync server did not start")
    print(f"PASS [live_sync_server_health] {body}")

    # 4. Test live XingYuServer.exe Per-Session Named Pipe IPC v2 + Ownership + Read-Only Seqlock SHM
    sid = ctypes.c_uint32(0)
    ctypes.windll.kernel32.ProcessIdToSessionId(os.getpid(), ctypes.byref(sid))
    pipe_path = rf"\\.\pipe\XingYuIME_v1_S{sid.value}"
    shm_name = f"Local\\XingYuIME_State_v2_S{sid.value}"
    srv_proc = subprocess.Popen([SERVER_EXE], cwd=os.path.dirname(SERVER_EXE))
    pipe_ok = False
    for _ in range(30):
        try:
            with open(pipe_path, "r+b", buffering=0) as p:
                r_ping = ipc_v2_call(p, 8, seq=1)
                assert r_ping["ver"] == 2 and r_ping["handled"] == 1
                r_focus = ipc_v2_call(p, 4, b"League of Legends.exe", session_id=101, epoch=1, seq=2)
                assert r_focus["ver"] == 2 and r_focus["handled"] == 1
                r_pol = ipc_v2_call(p, 10, struct.pack("<I", r_focus["revision"]), session_id=101, epoch=1, seq=3, ui_policy=2)
                assert r_pol["ver"] == 2 and r_pol["handled"] == 1
                # IPC05 + IPC01: Foreign session_id=202 must be rejected on GetSnapshot and KeyDown!
                r_snoop = ipc_v2_call(p, 11, b"", session_id=202, epoch=1, seq=4)
                assert r_snoop["handled"] == 0 and r_snoop["snapshot"] is None, f"foreign snoop leaked: {r_snoop}"
                r_hijack = ipc_v2_call(p, 1, struct.pack("<ii", ord("a"), 0), session_id=202, epoch=1, seq=5)
                assert r_hijack["handled"] == 0, f"foreign key hijacked owner: {r_hijack}"
                # Owner session_id=101 CAN read GetSnapshot cleanly
                r_own_snap = ipc_v2_call(p, 11, b"", session_id=101, epoch=1, seq=6)
                assert r_own_snap["handled"] == 1
                # IPC02: Verify read-only SharedImeState seqlock mapping (even seqlock, version==2)
                k32 = ctypes.windll.kernel32
                k32.OpenFileMappingW.argtypes = [ctypes.c_uint32, ctypes.c_int, ctypes.c_wchar_p]
                k32.OpenFileMappingW.restype = ctypes.c_void_p
                k32.MapViewOfFile.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_uint32, ctypes.c_uint32, ctypes.c_size_t]
                k32.MapViewOfFile.restype = ctypes.c_void_p
                k32.UnmapViewOfFile.argtypes = [ctypes.c_void_p]
                k32.CloseHandle.argtypes = [ctypes.c_void_p]
                hm = k32.OpenFileMappingW(0x0004, 0, shm_name)
                assert hm, f"OpenFileMappingW failed for {shm_name}"
                view = k32.MapViewOfFile(hm, 0x0004, 0, 0, 24)
                assert view, "MapViewOfFile failed"
                ver, seqlock, st_flags, is_comp, st_rev, owner_sid = struct.unpack("<Iiiiii", ctypes.string_at(view, 24))
                k32.UnmapViewOfFile(view)
                k32.CloseHandle(hm)
                assert ver == 2 and (seqlock & 1) == 0 and seqlock >= 2 and owner_sid == 101, f"invalid seqlock shm: {(ver, seqlock, st_flags, is_comp, st_rev, owner_sid)}"
                print(f"PASS [live_readonly_seqlock_shm] {shm_name} ver={ver} seqlock={seqlock} flags=0x{st_flags:x} rev={st_rev} owner={owner_sid}")
                pipe_ok = True
                break
        except Exception as exc:
            last_err = exc
            time.sleep(0.1)
    assert pipe_ok, f"XingYuServer Named Pipe IPC v2 failed on {pipe_path}: {last_err}"
    print(f"PASS [live_xingyuserver_ipc_v2] {pipe_path} Ping+FocusIn+OwnerIsolation+SetUiPolicy(HostDraw) -> v2 ok")
    print("ALL PHASE 1.5 E2E CHECKS PASSED!")
finally:
    if srv_proc:
        srv_proc.terminate()
    if sync_proc:
        sync_proc.terminate()
    time.sleep(0.3)
    shutil.rmtree(tmp, ignore_errors=True)
