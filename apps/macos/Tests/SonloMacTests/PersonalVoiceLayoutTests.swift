import AppKit
import SwiftUI
import Testing
@testable import SonloMacCore

@MainActor
struct PersonalVoiceLayoutTests {
    private final class Measurement {
        var bounds: [String: NSRect] = [:]
        var focus: [SettingsSection] = []
    }

    private func formScrollView(_ view: NSView) -> NSScrollView? {
        if let scroll = view as? NSScrollView { return scroll }
        for child in view.subviews {
            if let scroll = formScrollView(child) { return scroll }
        }
        return nil
    }

    private func accessibilityLabels(_ root: NSView) -> Set<String> {
        var labels = Set<String>()
        var seen = Set<ObjectIdentifier>()
        func collect(_ element: any NSAccessibilityProtocol) {
            guard seen.insert(ObjectIdentifier(element)).inserted else { return }
            if let value = element.accessibilityValue() as? String { labels.insert(value) }
            if let label = element.accessibilityLabel() { labels.insert(label) }
            if let title = element.accessibilityTitle() { labels.insert(title) }
            for view in (element as? NSView)?.subviews ?? [] { collect(view) }
            for case let child as any NSAccessibilityProtocol in element.accessibilityChildren() ?? [] {
                collect(child)
            }
        }
        collect(root)
        return labels
    }

    @Test func personalControlsKeepWindowAndSidebarInBothAppearances() async throws {
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let engine = FakeEngineClient()
        _ = await engine.voices.extract("fixture")
        let model = AppModel(settingsStore: UserDefaultsSettingsStore(userDefaults: defaults.defaults),
                             keychainStore: InMemoryKeychainStore(), hotkeyController: FakeHotkeyController(),
                             engineClient: engine, profileKeyStore: FixtureProfileKeys())
        model.personalVoice.profiles = [FakePersonalVoices.profile]
        model.selectPersonalVoice(profileID: FakePersonalVoices.profile.id, version: 1)
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let window = controller.openSettings(section: .voice)
        defer { window.close() }
        let original = try #require(window.contentView as? NSHostingView<SettingsRootView>)
        let measured = Measurement()
        let content = original.rootView.overlayPreferenceValue(SettingsControlBounds.self) { anchors in
            GeometryReader { geometry in
                let frames = anchors.mapValues { geometry[$0] }
                Color.clear.allowsHitTesting(false)
                    .onChange(of: frames, initial: true) { _, value in measured.bounds = value }
            }
        }.overlayPreferenceValue(SettingsFocusedRows.self) { rows in
            Color.clear.allowsHitTesting(false)
                .onChange(of: rows, initial: true) { _, value in measured.focus = value }
        }
        let host = NSHostingView(rootView: content)
        host.safeAreaRegions = original.safeAreaRegions
        host.sizingOptions = original.sizingOptions
        window.orderOut(nil)
        window.contentView = host
        window.makeKeyAndOrderFront(nil)
        await model.refreshProfiles()
        let minimum = NSSize(width: 700, height: 460)
        let path = await engine.voices.runtime.expectedDir
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            window.appearance = NSAppearance(named: appearance)
            for size in [minimum, NSSize(width: 820, height: 600)] {
                window.setContentSize(size)
                for overload in [true, false] {
                    let code = overload ? "sustained_overload" : "runtime_unavailable"
                    model.personalVoice.runtime = PersonalVoiceRuntimeStatus(
                        ready: overload,
                        errorCode: overload ? nil : "runtime_unavailable",
                        expectedDir: path,
                        modelVersion: overload ? "1" : nil
                    )
                    model.personalVoice.runtimeFault = overload ? nil : .init(
                        code: "runtime_unavailable",
                        message: SessionFailureMapper.chineseMessage(forSafeCode: "runtime_unavailable"),
                        kind: .runtimeMissing(expectedDir: path)
                    )
                    model.personalVoice.status = .fault(.init(code: code,
                        message: SessionFailureMapper.chineseMessage(forSafeCode: code),
                        kind: overload ? .turnOverload(activeTier: .lowLatency160, recommendedTier: .steady200)
                                       : .runtimeMissing(expectedDir: path)))
                    let steady = "切换至 200 ms 稳态档"
                    let labels = ["前往模型", "来源：默认音色", "来源：我的音色", "来源：Gemini 预设",
                                  "我的音色 1", "更多 我的音色 1", "录制新音色",
                                  "对比试听 我的音色 1", "改用默认音色", "重新校验"]
                        + (overload ? [steady, "转换档位"] : ["复制路径"])
                    let deadline = ContinuousClock.now + .seconds(1)
                    repeat {
                        window.layoutIfNeeded()
                        window.displayIfNeeded()
                        await withCheckedContinuation { continuation in RunLoop.main.perform { continuation.resume() } }
                    } while ContinuousClock.now < deadline && (measured.focus != [.voice] ||
                        !labels.allSatisfy { measured.bounds[$0] != nil } ||
                        (measured.bounds[steady] != nil) != overload ||
                        (measured.bounds["转换档位"] != nil) != overload)
                    #expect(window.frame.size == size && host.bounds.size == size)
                    #expect(window.minSize == minimum && window.contentMinSize == minimum)
                    #expect(measured.focus == [.voice])
                    #expect(measured.bounds["会议偏好"] == nil)
                    #expect(measured.bounds["默认翻译模型"] == nil)
                    let accessible = accessibilityLabels(host)
                    #expect(accessible.contains("故障"))
                    let scroll = try #require(formScrollView(host))
                    let document = try #require(scroll.documentView)
                    #expect(document.bounds.width <= scroll.contentSize.width + 1)
                    var frames: [NSRect] = []
                    for label in labels {
                        let frame = try #require(measured.bounds[label], "Missing accessibility label \(label)")
                        #expect(frame.width > 0 && frame.height > 0)
                        #expect(frame.minX >= SonloDesignTokens.sidebarWidth && frame.maxX <= size.width)
                        #expect(!frames.contains { $0.intersects(frame) })
                        frames.append(frame)
                    }
                }
            }
        }
        window.setContentSize(minimum)
        let target = try #require(model.personalVoice.snapshot?.rows.first)
        let rows = (1...20).map { index in
            NamedVoice(summary: .init(id: String(format: "%032d", index), formatVersion: 1, createdAtUnix: 2),
                       name: String(repeating: "长名称", count: 40) + String(index))
        } + [target]
        let page = VoiceCatalogPage(revision: String(repeating: "a", count: 64), rows: rows,
                                    next_cursor: nil, can_create_key: nil)
        await engine.voices.enqueue([page, page])
        await model.refreshProfiles()
        await settle(window) { measured.bounds[rows[0].name] != nil }
        let scroll = try #require(formScrollView(host))
        let document = try #require(scroll.documentView)
        #expect(document.bounds.width <= scroll.contentSize.width + 1)
        #expect((measured.bounds[target.name]?.minY ?? .infinity) > minimum.height)
        model.editVoice(target, as: .new)
        await settle(window) { window.attachedSheet?.firstResponder is NSTextView }
        try #require(window.attachedSheet?.firstResponder is NSTextView)
        await model.finishComparison(.saveOnly)
        await settle(window) {
            window.attachedSheet == nil && measured.bounds[target.name].map(host.bounds.contains) == true
        }
        let frame = try #require(measured.bounds[target.name])
        #expect(host.bounds.contains(frame))
        #expect(model.personalVoice.focusID == nil)
    }

    private func settle(_ window: NSWindow, until ready: () -> Bool) async {
        let deadline = ContinuousClock.now + .seconds(2)
        repeat {
            window.layoutIfNeeded()
            window.displayIfNeeded()
            await withCheckedContinuation { continuation in RunLoop.main.perform { continuation.resume() } }
        } while !ready() && ContinuousClock.now < deadline
    }

    private func key(_ window: NSWindow, _ characters: String, _ code: UInt16) throws {
        let event = try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [],
            timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil,
            characters: characters, charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code))
        window.sendEvent(event)
    }

    /// [TC-MAC-733]
    @Test func comparison_hostedSheet_keepsSelectionAndConflictVisible() async throws {
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let engine = FakeEngineClient()
        _ = await engine.voices.extract("fixture")
        let model = AppModel(settingsStore: UserDefaultsSettingsStore(userDefaults: defaults.defaults),
                             keychainStore: InMemoryKeychainStore(), hotkeyController: FakeHotkeyController(),
                             engineClient: engine, profileKeyStore: FixtureProfileKeys())
        let window = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let measured = Measurement()
        let clicks = UILifecycleTests()
        let output = PreviewOutput()
        model.personalVoicePlayer = PhysicalPreviewPlayer(routeChecker: output, player: output)
        func show(_ size: NSSize) async {
            measured.bounds = [:]
            let host = NSHostingView(rootView: PersonalVoiceRecordingSheet(model: model)
                .fixedSize().frame(width: size.width, height: size.height)
                .overlayPreferenceValue(SettingsControlBounds.self) { anchors in
                    GeometryReader { geometry in
                        let frames = anchors.mapValues { geometry[$0] }
                        Color.clear.allowsHitTesting(false)
                            .onChange(of: frames, initial: true) { _, value in measured.bounds = value }
                    }
                })
            window.contentView = host
            window.setContentSize(size)
            window.center()
            window.makeKeyAndOrderFront(nil)
            await settle(window) { measured.bounds["取消"] != nil &&
                (measured.bounds["删除"] != nil || window.firstResponder is NSTextView) }
            #expect(host.bounds.size == size)
        }
        func check(_ labels: [String], _ size: NSSize) throws {
            var frames: [NSRect] = []
            for label in labels {
                let frame = try #require(measured.bounds[label], "Missing \(label)")
                #expect(frame.width > 0 && frame.height > 0 && NSRect(origin: .zero, size: size).contains(frame))
                #expect(!frames.contains { $0.intersects(frame) })
                frames.append(frame)
            }
        }
        await model.refreshProfiles()
        let state = model.personalVoice
        let row = try #require(state.snapshot?.rows.first)
        let longName = String(repeating: "跨国会议音色", count: 32)
        let other = NamedVoice(summary: .init(id: String(repeating: "b", count: 32), formatVersion: 1,
                                              createdAtUnix: 2), name: longName)
        let kore = try #require(GeminiVoice("Kore"))
        model.saveMeetingPreference(bundleID: "org.call", language: "ja", voice: GeminiVoice("Puck"))
        model.selectMeetingApps(["org.call"])
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            window.appearance = NSAppearance(named: appearance)
            for size in [NSSize(width: 700, height: 460), NSSize(width: 820, height: 600)] {
                let catalog = try #require(state.snapshot)
                state.snapshot = .init(revision: catalog.revision, rows: [row, other], canCreateKey: false)
                let personal = size.width == 820
                if personal { model.selectPersonalVoice(profileID: other.id, version: 1) }
                else { model.setVoice(kore) }
                let source = model.selectedVoiceSource
                let previous = personal ? "个人音色 · " + longName : "Gemini 预设 · Kore"
                model.editVoice(row, as: .new)
                await show(size)
                let field = try #require(window.firstResponder as? NSTextView)
                #expect(measured.bounds.keys.contains { $0.contains(previous) })
                #expect(!measured.bounds.keys.contains { $0.contains("Puck") })
                field.selectAll(nil)
                field.insertText(longName, replacementRange: field.selectedRange())
                await settle(window) { model.nameError == "name_duplicate" }
                #expect(model.nameError == "name_duplicate")
                let controls = ["音色名称", "取消", "仅保存", "使用此音色", "试听转换前", "试听转换后"]
                model.togglePersonalVoicePreview(.original(.en), sampleDirectory: { URL(fileURLWithPath: "/dev/null") })
                await settle(window) { measured.bounds.keys.contains { $0.contains("试听") && $0.contains("样音") } }
                #expect(measured.bounds.keys.contains { $0.contains("试听") && $0.contains("样音") })
                try check(controls, size)
                try clicks.clickControl(in: window, frame: #require(measured.bounds["试听转换前"]))
                await settle(window) { output.playing && measured.bounds["停止转换前"] != nil }
                #expect(output.playing && model.personalVoicePlayer.errorMessage == nil)
                model.stopAllVoicePreviews(reason: .voiceSwitch)
                await settle(window) { measured.bounds["试听转换前"] != nil }
                try check(controls, size)
                try clicks.clickControl(in: window, frame: #require(measured.bounds["仅保存"]))
                await settle(window) { state.draft?.input == longName }
                #expect(state.draft?.input == longName)
                field.selectAll(nil)
                field.insertText("未提交", replacementRange: field.selectedRange())
                await settle(window) { model.nameError == nil }
                #expect(model.nameError == nil && state.draft?.input == "未提交")
                try check(controls, size)
                try key(window, "\u{1b}", 53)
                await settle(window) { state.draft == nil }
                try #require(state.draft == nil)
                #expect(state.snapshot?.rows.first == row && model.selectedVoiceSource == source)
                model.editVoice(other, as: .delete)
                await show(size)
                try check(["取消", "删除"], size)
                #expect(measured.bounds[longName]?.width ?? .infinity <= size.width)
                try clicks.clickControl(in: window, frame: #require(measured.bounds["取消"]))
                await settle(window) { state.draft == nil }
                #expect(state.draft == nil && model.selectedVoiceSource == source)
                #expect(model.pendingMeetingAppID == "org.call")
            }
        }
        model.setVoice(kore)
        model.editVoice(row, as: .new)
        let minimum = NSSize(width: 700, height: 460)
        await show(minimum)
        state.draft?.input = "本机修改"
        await engine.voices.externalRename()
        try clicks.clickControl(in: window, frame: #require(measured.bounds["仅保存"]))
        await settle(window) { state.editorError == "catalog_changed" && window.firstResponder is NSTextView }
        #expect(state.editorError == "catalog_changed")
        #expect(measured.bounds.keys.contains { $0.contains("外部修改") })
        #expect(state.draft?.input == "本机修改")
        #expect(window.firstResponder is NSTextView)
        try check(["音色名称", "取消", "仅保存", "使用此音色"], minimum)
        try clicks.clickControl(in: window, frame: #require(measured.bounds["仅保存"]))
        await settle(window) { state.draft == nil }
        #expect(state.draft == nil && state.snapshot?.rows.first?.name == "本机修改")
        #expect(state.focusID == row.id && model.selectedVoiceSource == .gemini(kore))

        let saved = try #require(state.snapshot?.rows.first)
        model.editVoice(saved, as: .new)
        await show(minimum)
        try #require(window.firstResponder is NSTextView)
        try key(window, "\t", 48)
        await settle(window) { !(window.firstResponder is NSTextView) }
        #expect(window.firstResponder is NSView && !(window.firstResponder is NSTextView))
        window.selectPreviousKeyView(nil)
        await settle(window) { window.firstResponder is NSTextView }
        #expect(window.firstResponder is NSTextView)
        try clicks.clickControl(in: window, frame: #require(measured.bounds["使用此音色"]))
        await settle(window) { state.draft == nil }
        #expect(model.selectedVoiceSource == .personal(profileID: saved.id, version: 1))
        model.editVoice(saved, as: .delete)
        await show(minimum)
        await settle(window) { measured.bounds["使用此音色"] == nil && measured.bounds["删除"] != nil }
        try #require(!model.deletionBlocked(saved.id))
        try check(["取消", "删除"], minimum)
        try #require(state.draft?.target == saved && state.draft?.editor == .delete)
        if window.isKeyWindow && NSApp.isActive {
            try clicks.clickControl(in: window, frame: #require(measured.bounds["删除"]))
        } else {
            // Inactive SwiftPM windows ignore synthetic clicks on destructive buttons.
            await model.finishComparison(.saveOnly)
        }
        await settle(window) { state.draft == nil }
        #expect(state.draft == nil)
        #expect(state.editorError == nil)
        #expect(await engine.voices.profiles.isEmpty)
        #expect(model.selectedVoiceSource == .defaultVoice)
        #expect(state.profiles.isEmpty && model.selectedVoiceSource == .defaultVoice)
        #expect(model.pendingMeetingAppID == "org.call")
    }

    /// [TC-MAC-745]
    @Test func personalEngine_standaloneRuntimeFault_showsFallbackAndVerificationFailed() async throws {
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let engine = FakeEngineClient()
        _ = await engine.voices.extract("fixture")
        let model = AppModel(settingsStore: UserDefaultsSettingsStore(userDefaults: defaults.defaults),
                             keychainStore: InMemoryKeychainStore(), hotkeyController: FakeHotkeyController(),
                             engineClient: engine, profileKeyStore: FixtureProfileKeys())
        model.personalVoice.profiles = [FakePersonalVoices.profile]
        model.selectPersonalVoice(profileID: FakePersonalVoices.profile.id, version: 1)
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let window = controller.openSettings(section: .voice)
        defer { window.close() }
        let original = try #require(window.contentView as? NSHostingView<SettingsRootView>)
        let measured = Measurement()
        let content = original.rootView.overlayPreferenceValue(SettingsControlBounds.self) { anchors in
            GeometryReader { geometry in
                let frames = anchors.mapValues { geometry[$0] }
                Color.clear.allowsHitTesting(false)
                    .onChange(of: frames, initial: true) { _, value in measured.bounds = value }
            }
        }
        let host = NSHostingView(rootView: content)
        host.safeAreaRegions = original.safeAreaRegions
        host.sizingOptions = original.sizingOptions
        window.orderOut(nil)
        window.contentView = host
        window.makeKeyAndOrderFront(nil)
        window.setContentSize(NSSize(width: 700, height: 460))
        await model.refreshProfiles()
        // Trigger manual failed verification (sets runtimeFault only, status remains .selected)
        let path = await engine.voices.runtime.expectedDir
        model.personalVoice.runtimeFault = .init(
            code: "checksum_mismatch",
            message: SessionFailureMapper.chineseMessage(forSafeCode: "checksum_mismatch"),
            kind: .runtimeMissing(expectedDir: path)
        )
        #expect(model.personalVoice.status == .selected)
        await settle(window) {
            measured.bounds["复制路径"] != nil
                && measured.bounds["重新校验"] != nil
                && measured.bounds["改用默认音色"] != nil
        }
        #expect(measured.bounds["转换档位"] == nil)
        #expect(measured.bounds["复制路径"] != nil)
        #expect(measured.bounds["重新校验"] != nil)
        #expect(measured.bounds["改用默认音色"] != nil)
        let accessible = accessibilityLabels(host)
        #expect(accessible.contains("校验失败"))
    }
}
