import SwiftUI

/// Adaptive Commercial-Grade iPhone + iPad Keyboard UI.
/// - Apple system default font (.system), live 13-skin color sync from Rust FFI
/// - B11: Responds dynamically to actual container width via GeometryReader so iPad floating keyboard
///   and narrow 320pt viewports never clip Space or force oversized row heights!
/// - B09A: Captures rendered `(snapshot, revision)` directly in SwiftUI closures for Space & `[`/`]`.
struct XingYuKeyboardView: View {
    @ObservedObject var vm: KeyboardViewModel

    private let row1 = ["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"]
    private let row2 = ["a", "s", "d", "f", "g", "h", "j", "k", "l"]
    private let row3 = ["z", "x", "c", "v", "b", "n", "m"]
    private let accents: [Character: [String]] = [
        "a": ["á", "à", "â", "ä", "ã", "å", "ā", "æ"],
        "e": ["é", "è", "ê", "ë", "ē", "ė", "ę"],
        "i": ["í", "ì", "î", "ï", "ī", "į"],
        "o": ["ó", "ò", "ô", "ö", "õ", "ø", "ō", "œ"],
        "u": ["ú", "ù", "û", "ü", "ū", "ů"],
        "c": ["ç", "ć", "č"],
        "n": ["ñ", "ń", "ň"],
        "s": ["ß", "ś", "š", "ş"],
    ]

    var body: some View {
        let skin = vm.skin
        let renderedSnap = vm.snapshot
        let renderedRev = vm.revision

        GeometryReader { geo in
            // B11: True wide iPad layout ONLY when actually >= 520pt wide (floating iPad keyboard is ~320pt!)
            let availW = max(300, geo.size.width)
            let isWidePad = vm.isPad && availW >= 520
            let isCompact = vm.isCompactLandscape || (vm.isPad && availW < 420)

            VStack(spacing: 4) {
                topHeaderBar(skin: skin, renderedSnap: renderedSnap, renderedRev: renderedRev, isWidePad: isWidePad)

                if let notice = vm.bannerNotice {
                    HStack {
                        Text(notice)
                            .font(.system(size: 11.5))
                            .foregroundColor(HexColor.swiftUI(skin.hiliteText))
                            .lineLimit(2)
                        Spacer()
                        Button("✕") { vm.bannerNotice = nil }
                            .font(.system(size: 11, weight: .bold))
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 4)
                    .background(HexColor.swiftUI(skin.hiliteBg))
                    .cornerRadius(6)
                }

                if let ch = vm.accentPopupChar, let list = accents[ch] {
                    HStack(spacing: 4) {
                        ForEach(list, id: \.self) { item in
                            let out = vm.shiftState > 0 ? item.uppercased() : item
                            Button {
                                vm.commitDirect(out)
                                vm.accentPopupChar = nil
                            } label: {
                                Text(out)
                                    .font(.system(size: 17, weight: .medium))
                                    .foregroundColor(HexColor.swiftUI(skin.hiliteText))
                                    .frame(maxWidth: .infinity, minHeight: 34)
                            }
                            .buttonStyle(.plain)
                        }
                        Button { vm.accentPopupChar = nil } label: {
                            Text("✕")
                                .font(.system(size: 13))
                                .foregroundColor(HexColor.swiftUI(skin.labelColor))
                                .frame(width: 28, height: 34)
                        }
                        .buttonStyle(.plain)
                    }
                    .padding(.horizontal, 6)
                    .background(HexColor.swiftUI(skin.hiliteBg))
                    .cornerRadius(8)
                }

                if vm.expandedCandidates && renderedSnap?.isComposing == true {
                    expandedCandidateSheet(skin: skin, renderedSnap: renderedSnap, renderedRev: renderedRev, isWidePad: isWidePad)
                } else {
                    switch vm.panelMode {
                    case .letters:
                        lettersBody(
                            skin: skin,
                            renderedSnap: renderedSnap,
                            renderedRev: renderedRev,
                            availW: availW,
                            isWidePad: isWidePad,
                            isCompact: isCompact
                        )
                    case .numbers:
                        numbersBody(
                            skin: skin,
                            renderedSnap: renderedSnap,
                            renderedRev: renderedRev,
                            availW: availW,
                            isWidePad: isWidePad,
                            isCompact: isCompact
                        )
                    case .symbols:
                        symbolsBody(skin: skin, isCompact: isCompact)
                    case .emoji:
                        emojiBody(skin: skin, isCompact: isCompact)
                    }
                }
            }
            .padding(.horizontal, isWidePad ? 8 : 4)
            .padding(.top, 4)
            .padding(.bottom, 6)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            .background(keyboardShellBg(skin: skin))
        }
        .frame(height: preferredKeyboardHeight)
    }

    private var preferredKeyboardHeight: CGFloat {
        if vm.isCompactLandscape { return 212 }
        if vm.isPad { return 316 }
        return 268
    }

    @ViewBuilder
    private func topHeaderBar(
        skin: ResolvedSkin,
        renderedSnap: CompositionSnapshot?,
        renderedRev: UInt64,
        isWidePad: Bool
    ) -> some View {
        let isComposing = !vm.isSecureField && (renderedSnap?.isComposing == true)
        if !isComposing {
            HStack(spacing: 4) {
                let isEn = vm.isSecureField || (renderedSnap?.isAsciiMode == true)
                let isTw = !isEn && (renderedSnap?.isTraditional == true) && (renderedSnap?.isJaMode != true)
                let isJa = !isEn && (renderedSnap?.isJaMode == true)

                toolbarPill(isEn ? "英" : "中", active: !isEn && !isJa, skin: skin) { vm.toggleMode(0) }
                toolbarPill(vm.inputModeLabel, active: false, skin: skin) { vm.cycleInputScheme() }
                toolbarPill("繁", active: isTw, skin: skin) { vm.toggleMode(1) }
                toolbarPill("あ", active: isJa, skin: skin) { vm.toggleMode(2) }
                toolbarPill("é", active: false, skin: skin) { vm.toggleMode(4) }
                toolbarPill("符", active: vm.panelMode == .symbols, skin: skin) {
                    vm.panelMode = vm.panelMode == .symbols ? .letters : .symbols
                }
                toolbarPill("😊", active: vm.panelMode == .emoji, skin: skin) {
                    vm.panelMode = vm.panelMode == .emoji ? .letters : .emoji
                }
                if isWidePad {
                    toolbarPill("⌄", active: false, skin: skin) { vm.dismissKeyboard() }
                }
            }
            .frame(height: 36)
            .padding(.horizontal, 4)
            .background(HexColor.swiftUI(skin.panelBg))
            .cornerRadius(8)
        } else if let snap = renderedSnap {
            VStack(spacing: 3) {
                HStack(spacing: 5) {
                    Text(snap.aiLoading ? "\(snap.preedit)  ✨思考中..." : snap.preedit)
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundColor(HexColor.swiftUI(skin.preeditText))
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    miniChip("首字", active: false, skin: skin) {
                        vm.selectPartialBracket("[", renderedSnap: snap, renderedRev: renderedRev)
                    }
                    miniChip("尾字", active: false, skin: skin) {
                        vm.selectPartialBracket("]", renderedSnap: snap, renderedRev: renderedRev)
                    }
                    if vm.aiEnabled && !vm.isSecureField {
                        miniChip(snap.aiLoading ? "✨..." : "✨AI", active: snap.aiLoading, skin: skin) {
                            vm.triggerAi()
                        }
                    }
                    miniChip(vm.expandedCandidates ? "▴" : "▾", active: vm.expandedCandidates, skin: skin) {
                        vm.expandedCandidates.toggle()
                    }
                }
                .padding(.horizontal, 6)

                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 4) {
                        ForEach(Array(snap.candidates.enumerated()), id: \.offset) { idx, cand in
                            let isHi = idx == snap.highlightedIndex
                            Button {
                                vm.selectCandidate(idx, renderedRevision: renderedRev)
                            } label: {
                                HStack(spacing: 2) {
                                    Text(cand.text)
                                        .font(.system(size: 16, weight: isHi ? .semibold : .regular))
                                    if cand.isPinned {
                                        Text("•").font(.system(size: 11, weight: .bold))
                                    }
                                    if !cand.comment.isEmpty {
                                        Text(cand.comment).font(.system(size: 10.5))
                                    }
                                }
                                .foregroundColor(HexColor.swiftUI(isHi ? skin.hiliteText : skin.textColor))
                                .padding(.horizontal, 10)
                                .padding(.vertical, 4)
                                .background(isHi ? HexColor.swiftUI(skin.hiliteBg) : Color.clear)
                                .cornerRadius(7)
                            }
                            .buttonStyle(.plain)
                            .contextMenu {
                                if cand.kind == "native" {
                                    let hasPrev = idx < snap.candidatePrevWords.count && snap.candidatePrevWords[idx] != nil
                                    let hasNext = idx < snap.candidateNextWords.count && snap.candidateNextWords[idx] != nil
                                    Button("固定首位（云同步）") { vm.runCandidateAction("pin", renderedSnap: snap, renderedRev: renderedRev, idx: idx, cand: cand) }
                                    if hasPrev { Button("前移一位") { vm.runCandidateAction("up", renderedSnap: snap, renderedRev: renderedRev, idx: idx, cand: cand) } }
                                    if hasNext { Button("后移一位") { vm.runCandidateAction("down", renderedSnap: snap, renderedRev: renderedRev, idx: idx, cand: cand) } }
                                }
                                Button("以词定字 · 首字") { vm.commitRenderedGrapheme(renderedSnap: snap, renderedRev: renderedRev, idx: idx, cand: cand, first: true) }
                                Button("以词定字 · 尾字") { vm.commitRenderedGrapheme(renderedSnap: snap, renderedRev: renderedRev, idx: idx, cand: cand, first: false) }
                                if cand.kind == "native" {
                                    Button("删词隐藏（云同步）", role: .destructive) { vm.runCandidateAction("delete", renderedSnap: snap, renderedRev: renderedRev, idx: idx, cand: cand) }
                                    Button("还原该编码默认排序") { vm.runCandidateAction("reset", renderedSnap: snap, renderedRev: renderedRev, idx: idx, cand: cand) }
                                }
                            }
                        }
                    }
                    .padding(.horizontal, 6)
                }
                .frame(height: 34)
            }
            .padding(.vertical, 3)
            .background(HexColor.swiftUI(skin.panelBg))
            .cornerRadius(8)
        }
    }

    private func expandedCandidateSheet(
        skin: ResolvedSkin,
        renderedSnap: CompositionSnapshot?,
        renderedRev: UInt64,
        isWidePad: Bool
    ) -> some View {
        let cands = renderedSnap?.candidates ?? []
        return VStack(spacing: 6) {
            ScrollView {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: isWidePad ? 6 : 4), spacing: 6) {
                    ForEach(Array(cands.enumerated()), id: \.offset) { idx, cand in
                        Button {
                            vm.selectCandidate(idx, renderedRevision: renderedRev)
                        } label: {
                            Text(cand.isPinned ? "\(cand.text)•" : cand.text)
                                .font(.system(size: 16))
                                .foregroundColor(HexColor.swiftUI(skin.textColor))
                                .frame(maxWidth: .infinity, minHeight: 38)
                                .background(HexColor.swiftUI(skin.panelBg))
                                .overlay(RoundedRectangle(cornerRadius: 7).stroke(HexColor.swiftUI(skin.dividerColor), lineWidth: 1))
                                .cornerRadius(7)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
            .frame(maxHeight: .infinity)

            HStack(spacing: 6) {
                if vm.needsGlobe {
                    actionKey("🌐", skin: skin, isSpecial: true) { vm.advanceGlobe() }
                        .frame(width: 44)
                }
                actionKey("◀ 上一页", skin: skin, isSpecial: true) { vm.pageCandidates(next: false) }
                actionKey("下一页 ▶", skin: skin, isSpecial: true) { vm.pageCandidates(next: true) }
                actionKey("返回键盘", skin: skin, isPrimary: true) { vm.expandedCandidates = false }
            }
            .frame(height: 36)
        }
        .frame(maxHeight: .infinity)
    }

    private func lettersBody(
        skin: ResolvedSkin,
        renderedSnap: CompositionSnapshot?,
        renderedRev: UInt64,
        availW: CGFloat,
        isWidePad: Bool,
        isCompact: Bool
    ) -> some View {
        let keyH: CGFloat = isWidePad ? 48 : (isCompact ? 34 : 44)
        let upper = vm.shiftState > 0
        let isEn = vm.isSecureField || (renderedSnap?.isAsciiMode == true)
        let spaceTitle: String = {
            if vm.isSecureField { return "密码安全直输" }
            if renderedSnap?.isAsciiMode == true { return "English" }
            if renderedSnap?.isJaMode == true { return "星语 · 日本語" }
            if renderedSnap?.isTraditional == true { return "星语 · 繁 (\(vm.inputModeLabel))" }
            return "星语 · \(vm.inputModeLabel)"
        }()

        // B11: Proportional control key widths guarantee generous Space width even at 320pt with Globe!
        let w123: CGFloat = isWidePad ? 70 : max(36, floor(availW * 0.12))
        let wLang: CGFloat = isWidePad ? 58 : max(32, floor(availW * 0.10))
        let wGlobe: CGFloat = isWidePad ? 54 : max(30, floor(availW * 0.095))
        let wPunct: CGFloat = max(26, floor(availW * 0.08))
        let wRet: CGFloat = isWidePad ? 86 : max(52, floor(availW * 0.165))

        return VStack(spacing: isWidePad ? 6 : 5) {
            if isWidePad {
                HStack(spacing: 5) {
                    ForEach(["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"], id: \.self) { num in
                        // B14: Route digits through engine for smart_punct_after_number
                        actionKey(num, skin: skin) { vm.tapEngineAwareKey(num) }
                    }
                    actionKey("[", skin: skin, isSpecial: true) {
                        if renderedSnap?.isComposing == true {
                            vm.selectPartialBracket("[", renderedSnap: renderedSnap, renderedRev: renderedRev)
                        } else {
                            vm.tapEngineAwareKey("[")
                        }
                    }
                    actionKey("]", skin: skin, isSpecial: true) {
                        if renderedSnap?.isComposing == true {
                            vm.selectPartialBracket("]", renderedSnap: renderedSnap, renderedRev: renderedRev)
                        } else {
                            vm.tapEngineAwareKey("]")
                        }
                    }
                }
                .frame(height: 36)
            }

            // Row 1
            HStack(spacing: isWidePad ? 6 : 4) {
                if isWidePad {
                    actionKey("Tab ✨", skin: skin, isSpecial: true) { vm.triggerAi() }
                        .frame(width: 68)
                }
                ForEach(row1, id: \.self) { letterKey($0, upper: upper, skin: skin, isWidePad: isWidePad) }
                if isWidePad {
                    actionKey("⌫", skin: skin, isSpecial: true) { vm.tapBackspace() }
                        .frame(width: 64)
                }
            }
            .frame(height: keyH)

            // Row 2
            HStack(spacing: isWidePad ? 6 : 4) {
                ForEach(row2, id: \.self) { letterKey($0, upper: upper, skin: skin, isWidePad: isWidePad) }
                if isWidePad {
                    actionKey(vm.returnLabel, skin: skin, isPrimary: true) { vm.tapReturn() }
                        .frame(width: 84)
                }
            }
            .padding(.horizontal, isWidePad ? 16 : 12)
            .frame(height: keyH)

            // Row 3
            HStack(spacing: isWidePad ? 6 : 4) {
                let shiftSymbol = vm.shiftState == 2 ? "⇪" : (vm.shiftState == 1 ? "⬆" : "⇧")
                actionKey(shiftSymbol, skin: skin, isSpecial: true, isPrimary: vm.shiftState > 0) {
                    vm.tapShift()
                }
                .frame(width: isWidePad ? 74 : max(38, floor(availW * 0.12)))

                ForEach(row3, id: \.self) { letterKey($0, upper: upper, skin: skin, isWidePad: isWidePad) }

                if isWidePad {
                    actionKey(isEn ? "," : (renderedSnap?.isJaMode == true ? "、" : "，"), skin: skin) {
                        vm.tapPunct(",")
                    }
                    .frame(width: 54)
                    actionKey(isEn ? "." : "。", skin: skin) {
                        vm.tapPunct(".")
                    }
                    .frame(width: 54)
                } else {
                    actionKey("⌫", skin: skin, isSpecial: true) { vm.tapBackspace() }
                        .frame(width: max(38, floor(availW * 0.12)))
                }
            }
            .frame(height: keyH)

            // Row 4 (Bottom control row)
            HStack(spacing: isWidePad ? 6 : 4) {
                actionKey("123", skin: skin, isSpecial: true) { vm.panelMode = .numbers }
                    .frame(width: w123)
                actionKey(isEn ? "中" : "英", skin: skin, isSpecial: true) { vm.toggleLanguage() }
                    .frame(width: wLang)
                if vm.needsGlobe {
                    actionKey("🌐", skin: skin, isSpecial: true) { vm.advanceGlobe() }
                        .frame(width: wGlobe)
                }
                if !isWidePad {
                    actionKey(isEn ? "," : (renderedSnap?.isJaMode == true ? "、" : "，"), skin: skin) {
                        vm.tapPunct(",")
                    }
                    .frame(width: wPunct)
                }
                actionKey(spaceTitle, skin: skin) {
                    vm.tapSpace(renderedSnap: renderedSnap, renderedRev: renderedRev)
                }
                if !isWidePad {
                    actionKey(isEn ? "." : "。", skin: skin) { vm.tapPunct(".") }
                        .frame(width: wPunct)
                }
                actionKey(renderedSnap?.isComposing == true ? "确认" : vm.returnLabel, skin: skin, isPrimary: true) {
                    vm.tapReturn()
                }
                .frame(width: wRet)
            }
            .frame(height: keyH)
        }
    }

    private func numbersBody(
        skin: ResolvedSkin,
        renderedSnap: CompositionSnapshot?,
        renderedRev: UInt64,
        availW: CGFloat,
        isWidePad: Bool,
        isCompact: Bool
    ) -> some View {
        let rowH: CGFloat = isWidePad ? 48 : (isCompact ? 34 : 44)
        let isEn = vm.isSecureField || (vm.snapshot?.isAsciiMode == true)
        let rows: [[String]] = if vm.numbersAsciiSubPage {
            [
                ["_", "!", ":", "=", "?", ";", "\"", "'", "\\", "|"],
                ["~", "^", "*", "<", ">", "[", "]", "{", "}", "`"],
                ["@", "#", "$", "%", "&", "-", "+", "(", ")", "/"],
            ]
        } else if isEn {
            [
                ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
                ["@", "#", "$", "%", "&", "-", "+", "(", ")", "/"],
                [".", ",", ":", ";", "!", "?", "_", "=", "\"", "'"],
            ]
        } else {
            [
                ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
                ["，", "。", "？", "！", "：", "；", "（", "）", ".", ":"],
                ["—", "~", "…", "、", "《", "》", "【", "】", "「", "」"],
            ]
        }

        // B11: Proportional widths so bottom row NEVER exceeds availW (even 320pt with Globe -> Space gets >= 24%!)
        let wBack = max(38, floor(availW * 0.13))
        let wSub = max(36, floor(availW * 0.115))
        let wGlobe = max(30, floor(availW * 0.095))
        let wSym = max(28, floor(availW * 0.09))
        let wDel = max(34, floor(availW * 0.11))
        let wRet = max(46, floor(availW * 0.15))

        return VStack(spacing: isCompact ? 4 : 6) {
            ForEach(rows, id: \.self) { row in
                HStack(spacing: 4) {
                    ForEach(row, id: \.self) { sym in
                        // B14: Route digits, brackets & smart-punct keys through engine!
                        actionKey(sym, skin: skin) { vm.tapEngineAwareKey(sym) }
                    }
                }
                .frame(height: rowH)
            }
            HStack(spacing: 4) {
                actionKey("返回", skin: skin, isSpecial: true) {
                    vm.numbersAsciiSubPage = false
                    vm.panelMode = .letters
                }
                .frame(width: wBack)
                actionKey(vm.numbersAsciiSubPage ? "123" : "#+=", skin: skin, isSpecial: true, isPrimary: vm.numbersAsciiSubPage) {
                    vm.numbersAsciiSubPage.toggle()
                }
                .frame(width: wSub)
                if vm.needsGlobe {
                    actionKey("🌐", skin: skin, isSpecial: true) { vm.advanceGlobe() }
                        .frame(width: wGlobe)
                }
                actionKey("符", skin: skin, isSpecial: true) { vm.panelMode = .symbols }
                    .frame(width: wSym)
                actionKey("空格", skin: skin) {
                    vm.tapSpace(renderedSnap: renderedSnap, renderedRev: renderedRev)
                }
                actionKey("⌫", skin: skin, isSpecial: true) { vm.tapBackspace() }
                    .frame(width: wDel)
                actionKey(vm.returnLabel, skin: skin, isPrimary: true) { vm.tapReturn() }
                    .frame(width: wRet)
            }
            .frame(height: rowH)
        }
    }

    private func symbolsBody(skin: ResolvedSkin, isCompact: Bool) -> some View {
        let rowH: CGFloat = isCompact ? 32 : 42
        let rows: [[String]] = [
            ["α", "β", "γ", "δ", "ε", "θ", "λ", "μ", "π", "σ"],
            ["ω", "Ω", "Δ", "∑", "∫", "∞", "√", "±", "≠", "≈"],
            ["≥", "≤", "×", "÷", "°", "℃", "→", "←", "↑", "↓"],
            ["✅", "❌", "★", "☆", "△", "▲", "¥", "$", "€", "£"],
        ]
        return VStack(spacing: isCompact ? 4 : 6) {
            ForEach(rows, id: \.self) { row in
                HStack(spacing: 4) {
                    ForEach(row, id: \.self) { sym in
                        actionKey(sym, skin: skin) { vm.tapEngineAwareKey(sym) }
                    }
                }
                .frame(height: rowH)
            }
            HStack(spacing: 5) {
                actionKey("返回键盘", skin: skin, isPrimary: true) { vm.panelMode = .letters }
                if vm.needsGlobe {
                    actionKey("🌐", skin: skin, isSpecial: true) { vm.advanceGlobe() }
                        .frame(width: 42)
                }
                actionKey("123", skin: skin, isSpecial: true) { vm.panelMode = .numbers }
                actionKey("😊 表情", skin: skin, isSpecial: true) { vm.panelMode = .emoji }
                actionKey("⌫", skin: skin, isSpecial: true) { vm.tapBackspace() }
                    .frame(width: 52)
            }
            .frame(height: rowH)
        }
    }

    private func emojiBody(skin: ResolvedSkin, isCompact: Bool) -> some View {
        let rowH: CGFloat = isCompact ? 32 : 42
        let rows: [[String]] = [
            ["🇹🇼", "🇨🇳", "🇯🇵", "🇺🇸", "🇬🇧", "🇫🇷", "🇩🇪", "🇰🇷", "🇭🇰", "🇸🇬"],
            ["😊", "😂", "🤣", "🥹", "😍", "🤔", "😅", "🙏", "👍", "👏"],
            ["❤️", "🔥", "✨", "⭐", "🎉", "🚀", "💡", "⚡", "📌", "✅"],
            ["💻", "📱", "🎓", "📊", "📝", "📅", "☕", "🍜", "🍣", "🎮"],
        ]
        return VStack(spacing: isCompact ? 4 : 6) {
            ForEach(rows, id: \.self) { row in
                HStack(spacing: 4) {
                    ForEach(row, id: \.self) { em in
                        actionKey(em, skin: skin) { vm.commitDirect(em) }
                    }
                }
                .frame(height: rowH)
            }
            HStack(spacing: 5) {
                actionKey("返回键盘", skin: skin, isPrimary: true) { vm.panelMode = .letters }
                if vm.needsGlobe {
                    actionKey("🌐", skin: skin, isSpecial: true) { vm.advanceGlobe() }
                        .frame(width: 42)
                }
                actionKey("符 希腊", skin: skin, isSpecial: true) { vm.panelMode = .symbols }
                actionKey("⌫", skin: skin, isSpecial: true) { vm.tapBackspace() }
                    .frame(width: 52)
            }
            .frame(height: rowH)
        }
    }

    private func letterKey(_ letter: String, upper: Bool, skin: ResolvedSkin, isWidePad: Bool) -> some View {
        let display = upper ? letter.uppercased() : letter
        let baseChar = letter.first!
        return Button {
            vm.tapLetter(letter)
        } label: {
            Text(display)
                .font(.system(size: isWidePad ? 20 : 18.5, weight: .regular))
                .foregroundColor(HexColor.swiftUI(skin.textColor))
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(keyCapColor(skin: skin, isSpecial: false, isPrimary: false))
                .overlay(
                    RoundedRectangle(cornerRadius: 6)
                        .stroke(HexColor.swiftUI(skin.panelBorder, opacityMultiplier: 0.45), lineWidth: 0.7)
                )
                .cornerRadius(6)
        }
        .buttonStyle(.plain)
        .simultaneousGesture(
            LongPressGesture(minimumDuration: 0.35).onEnded { _ in
                if accents[baseChar] != nil {
                    vm.accentPopupChar = baseChar
                }
            }
        )
    }

    private func actionKey(
        _ label: String,
        skin: ResolvedSkin,
        isSpecial: Bool = false,
        isPrimary: Bool = false,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Text(label)
                .font(.system(size: label.count > 3 ? 12 : 15.5, weight: isPrimary ? .semibold : .regular))
                .foregroundColor(isPrimary ? .white : HexColor.swiftUI(skin.textColor))
                .lineLimit(1)
                .minimumScaleFactor(0.7)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(keyCapColor(skin: skin, isSpecial: isSpecial, isPrimary: isPrimary))
                .overlay(
                    RoundedRectangle(cornerRadius: 6)
                        .stroke(isPrimary ? Color.clear : HexColor.swiftUI(skin.panelBorder, opacityMultiplier: 0.45), lineWidth: 0.7)
                )
                .cornerRadius(6)
        }
        .buttonStyle(.plain)
    }

    private func toolbarPill(_ title: String, active: Bool, skin: ResolvedSkin, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 14, weight: .semibold))
                .foregroundColor(HexColor.swiftUI(active ? skin.hiliteText : skin.textColor))
                .frame(maxWidth: .infinity, minHeight: 30)
                .background(active ? HexColor.swiftUI(skin.hiliteBg) : Color.clear)
                .overlay(
                    RoundedRectangle(cornerRadius: 7)
                        .stroke(active ? HexColor.swiftUI(skin.hiliteBorder) : Color.clear, lineWidth: 1)
                )
                .cornerRadius(7)
        }
        .buttonStyle(.plain)
    }

    private func miniChip(_ title: String, active: Bool, skin: ResolvedSkin, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 11, weight: .semibold))
                .foregroundColor(HexColor.swiftUI(active ? skin.hiliteText : skin.labelColor))
                .padding(.horizontal, 6)
                .padding(.vertical, 3)
                .background(active ? HexColor.swiftUI(skin.hiliteBg) : HexColor.swiftUI(skin.dividerColor, opacityMultiplier: 0.55))
                .cornerRadius(5)
        }
        .buttonStyle(.plain)
    }

    private func keyboardShellBg(skin: ResolvedSkin) -> Color {
        skin.isDark
            ? HexColor.swiftUI(skin.panelBg).opacity(0.95)
            : Color(.sRGB, red: 0.84, green: 0.86, blue: 0.90, opacity: 1.0)
    }

    private func keyCapColor(skin: ResolvedSkin, isSpecial: Bool, isPrimary: Bool) -> Color {
        if isPrimary { return HexColor.swiftUI(skin.accentColor) }
        if skin.isDark {
            return isSpecial
                ? Color.white.opacity(0.14)
                : Color.white.opacity(0.22)
        }
        return isSpecial
            ? Color(.sRGB, red: 0.72, green: 0.76, blue: 0.82, opacity: 1.0)
            : Color.white
    }
}
