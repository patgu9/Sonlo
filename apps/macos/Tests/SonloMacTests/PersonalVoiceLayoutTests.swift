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

    @Test func personalControlsKeepWindowAndSidebarInBothAppearances() async throws {
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let engine = FakeEngineClient()
        _ = await engine.voices.extract("fixture")
        let model = AppModel(settingsStore: UserDefaultsSettingsStore(userDefaults: defaults.defaults),
                             keychainStore: InMemoryKeychainStore(), hotkeyController: FakeHotkeyController(),
                             engineClient: engine)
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
        await model.refreshPersonalVoice()
        let minimum = NSSize(width: 700, height: 460)
        let path = await engine.voices.runtime.expectedDir
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            window.appearance = NSAppearance(named: appearance)
            for size in [minimum, NSSize(width: 820, height: 600)] {
                window.setContentSize(size)
                for overload in [true, false] {
                    let code = overload ? "sustained_overload" : "runtime_unavailable"
                    model.personalVoice.status = .fault(.init(code: code,
                        message: SessionFailureMapper.chineseMessage(forSafeCode: code),
                        kind: overload ? .turnOverload(activeTier: .lowLatency160, recommendedTier: .steady200)
                                       : .runtimeMissing(expectedDir: path)))
                    let steady = "切换至 200 ms 稳态档"
                    let labels = ["转换延迟档位", "我的音色 aaaaaa", "删除我的音色 aaaaaa", "录制新音色",
                                  "试听语种", "试听原声", "试听我的音色", "重试个人音色", "改用默认音色"]
                        + (overload ? [steady] : [])
                    let deadline = ContinuousClock.now + .seconds(1)
                    repeat {
                        window.layoutIfNeeded()
                        window.displayIfNeeded()
                        await withCheckedContinuation { continuation in RunLoop.main.perform { continuation.resume() } }
                    } while ContinuousClock.now < deadline && (measured.focus != [.voice] ||
                        !labels.allSatisfy { measured.bounds[$0] != nil } || (measured.bounds[steady] != nil) != overload)
                    #expect(window.frame.size == size && host.bounds.size == size)
                    #expect(window.minSize == minimum && window.contentMinSize == minimum)
                    #expect(measured.focus == [.voice])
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
    }
}
