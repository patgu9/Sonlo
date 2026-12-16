import Foundation
import Testing

@Suite("Packaged App Smoke Check")
struct PackagingSmokeTests {
    private static var repoRoot: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }

    private static var buildScriptURL: URL {
        repoRoot.appendingPathComponent("apps/macos/build.sh")
    }

    private static var manifestSourceURL: URL {
        repoRoot.appendingPathComponent("drivers/macos-blackhole/generated/device-manifest.json")
    }

    private static var infoPlistURL: URL {
        repoRoot.appendingPathComponent("apps/macos/Info.plist")
    }

    private static let validHelper = Result { try compileHelper(failDevices: false) }
    private static let failingDevicesHelper = Result { try compileHelper(failDevices: true) }

    private static let legacyHelper = Result { try compileHelper(failDevices: false, legacy: true) }

    private static func compileHelper(failDevices: Bool, legacy: Bool = false) throws -> Data {
        let source = #"""
        import Foundation

        let failure = #"{"failure":"audio_error"}"#
        #if FAIL_DEVICES
        let response = failure
        #else
        if let path = ProcessInfo.processInfo.environment["SONLO_DEVICE_MANIFEST_PATH"], !path.isEmpty {
            FileHandle.standardError.write(Data("SONLO_DEVICE_MANIFEST_PATH should be unset during smoke check\n".utf8))
            exit(1)
        }
        let manifest = URL(fileURLWithPath: CommandLine.arguments[0]).resolvingSymlinksInPath()
            .deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Resources/device-manifest.json")
        guard (try? manifest.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) == true else {
            print(failure)
            exit(0)
        }
        let response = #"{"devices":{"platform":"mac_os","physical_mics":[],"virtual_mic_ready":false,"default_mic_loopback":false,"output_route":"built_in_speaker","aec_capability":"mac_os_voice_processing_io"}}"#
        #endif

        func expectRequest(_ expected: NSDictionary) throws {
            guard let line = readLine(),
                  let request = try JSONSerialization.jsonObject(with: Data(line.utf8)) as? NSDictionary,
                  request == expected else { exit(1) }
        }
        try expectRequest(["id": 1, "req": ["cmd": "hello", "version": 1]])
        #if LEGACY
        print(#"{"id":1,"reply":{"hello":{"version":1,"capabilities":["devices","personal_voice"]}}}"#)
        #else
        print(#"{"id":1,"reply":{"hello":{"version":1,"capabilities":["devices","personal_voice","personal_voice_names_v1"]}}}"#)
        #endif
        fflush(stdout)
        try expectRequest(["id": 2, "req": ["cmd": "devices"]])
        print(#"{"id":2,"reply":"# + response + "}")
        """#
        let fm = FileManager.default
        let directory = fm.temporaryDirectory.appendingPathComponent("sonlo-helper-\(UUID().uuidString)")
        try fm.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: directory) }
        let input = directory.appendingPathComponent("main.swift")
        let output = directory.appendingPathComponent("sonlo-engine")
        try source.write(to: input, atomically: true, encoding: .utf8)
        let flags = failDevices ? ["-D", "FAIL_DEVICES"] : (legacy ? ["-D", "LEGACY"] : [])
        let result = try Self.runProcess("/usr/bin/swiftc", arguments: flags + [input.path, "-o", output.path])
        try #require(result.status == 0, "swiftc failed: \(result.stderr)")
        return try Data(contentsOf: output)
    }

    private static func runProcess(_ executable: String, arguments: [String]) throws -> (status: Int32, stdout: String, stderr: String) {
        let process = Process()
        let stdoutPipe = Pipe()
        let stderrPipe = Pipe()
        process.executableURL = URL(fileURLWithPath: executable)
        process.arguments = arguments
        process.standardOutput = stdoutPipe
        process.standardError = stderrPipe
        try process.run()
        let stdoutData = (try? stdoutPipe.fileHandleForReading.readToEnd()) ?? Data()
        let stderrData = (try? stderrPipe.fileHandleForReading.readToEnd()) ?? Data()
        process.waitUntilExit()
        return (
            process.terminationStatus,
            String(decoding: stdoutData, as: UTF8.self),
            String(decoding: stderrData, as: UTF8.self)
        )
    }

    private func makeSignedBundle(
        in tempDir: URL,
        manifestData: Data?,
        helper: Data,
        missingSample: String? = nil, forbidden: String? = nil,
        includeXVCHelper: Bool = true,
        tamperBundleAfterSigning: Bool = false
    ) throws -> URL {
        let fm = FileManager.default
        let bundleURL = tempDir.appendingPathComponent("Sonlo.app")
        let contentsDir = bundleURL.appendingPathComponent("Contents")
        let macOSDir = contentsDir.appendingPathComponent("MacOS")
        let resourcesDir = contentsDir.appendingPathComponent("Resources")
        try fm.createDirectory(at: macOSDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: resourcesDir, withIntermediateDirectories: true)

        try fm.copyItem(at: Self.infoPlistURL, to: contentsDir.appendingPathComponent("Info.plist"))
        let appExecURL = macOSDir.appendingPathComponent("Sonlo")
        try fm.copyItem(at: URL(fileURLWithPath: "/bin/echo"), to: appExecURL)
        try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: appExecURL.path)

        let helperURL = macOSDir.appendingPathComponent("sonlo-engine")
        try helper.write(to: helperURL)
        try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: helperURL.path)

        var signTargets = [helperURL.path]
        if includeXVCHelper {
            let xvcHelperURL = macOSDir.appendingPathComponent("sonlo-xvc")
            try fm.copyItem(at: URL(fileURLWithPath: "/bin/echo"), to: xvcHelperURL)
            try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: xvcHelperURL.path)
            signTargets.append(xvcHelperURL.path)
        }
        signTargets.append(appExecURL.path)

        let samples = resourcesDir.appendingPathComponent("voice-samples")
        try fm.createDirectory(at: samples, withIntermediateDirectories: true)
        for name in ["en.wav", "ja.wav", "zh.wav"] where name != missingSample {
            let source = Self.repoRoot.appendingPathComponent("apps/macos/Sources/SonloMacCore/Resources/voice-samples")
            try fm.copyItem(at: source.appendingPathComponent(name), to: samples.appendingPathComponent(name))
        }
        if let forbidden { try Data([1]).write(to: resourcesDir.appendingPathComponent(forbidden)) }

        let manifestDestURL = resourcesDir.appendingPathComponent("device-manifest.json")
        if let manifestData {
            try manifestData.write(to: manifestDestURL)
        }

        for target in signTargets {
            let result = try Self.runProcess("/usr/bin/codesign", arguments: ["--force", "--sign", "-", target])
            #expect(result.status == 0, "codesign failed on \(target): \(result.stderr)")
        }
        let deepResult = try Self.runProcess("/usr/bin/codesign", arguments: ["--force", "--deep", "--sign", "-", bundleURL.path])
        #expect(deepResult.status == 0, "codesign --deep failed: \(deepResult.stderr)")

        if tamperBundleAfterSigning {
            try Data("unsigned-tamper\n".utf8).write(to: resourcesDir.appendingPathComponent("tampered.txt"))
        }

        return bundleURL
    }

    private func runSmokeCheck(bundleURL: URL) throws -> (status: Int32, stdout: String, stderr: String) {
        try Self.runProcess("/usr/bin/env", arguments: ["bash", Self.buildScriptURL.path, "--smoke-only", bundleURL.path])
    }

    @Test(arguments: ["en.wav", "ja.wav", "zh.wav", "legacy", "missing_xvc_helper", ".intent", ".profile-stage", "names.svpn", "names.initialized", "voice-profiles", "model.safetensors", "worker.py", "recording.wav", "python3", "xvc.mlmodelc", "xvc.mlpackage"])
    func smokeRejectsMissingSamplesLegacyEngineAndPrivateAssets(_ defect: String) throws {
        let fm = FileManager.default
        let dir = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? fm.removeItem(at: dir) }
        let missing = ["en.wav", "ja.wav", "zh.wav"].contains(defect)
        let bundle = try makeSignedBundle(in: dir, manifestData: Data(contentsOf: Self.manifestSourceURL),
            helper: (defect == "legacy" ? Self.legacyHelper : Self.validHelper).get(),
            missingSample: missing ? defect : nil,
            forbidden: missing || defect == "legacy" || defect == "missing_xvc_helper" ? nil : defect,
            includeXVCHelper: defect != "missing_xvc_helper")
        let result = try runSmokeCheck(bundleURL: bundle)
        #expect(result.status != 0)
    }

    @Test func smokeCheckPassesForValidSignedBundleAndRejectsBrokenManifestSignatureOrDevices() throws {
        let fm = FileManager.default
        let manifestData = try Data(contentsOf: Self.manifestSourceURL)

        do {
            let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-smoke-valid-\(UUID().uuidString)")
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: tempDir) }

            let bundle = try makeSignedBundle(
                in: tempDir,
                manifestData: manifestData,
                helper: Self.validHelper.get()
            )
            let result = try runSmokeCheck(bundleURL: bundle)
            #expect(result.status == 0, "Expected valid bundle smoke check to pass, stderr: \(result.stderr)")
        }

        do {
            let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-smoke-missing-\(UUID().uuidString)")
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: tempDir) }

            let bundle = try makeSignedBundle(
                in: tempDir,
                manifestData: nil,
                helper: Self.validHelper.get()
            )
            let result = try runSmokeCheck(bundleURL: bundle)
            #expect(result.status != 0)
        }

        do {
            let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-smoke-mismatch-\(UUID().uuidString)")
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: tempDir) }

            let bundle = try makeSignedBundle(
                in: tempDir,
                manifestData: Data("{\"schema_version\":999}\n".utf8),
                helper: Self.validHelper.get()
            )
            let result = try runSmokeCheck(bundleURL: bundle)
            #expect(result.status != 0)
        }

        do {
            let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-smoke-tampered-\(UUID().uuidString)")
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: tempDir) }

            let bundle = try makeSignedBundle(
                in: tempDir,
                manifestData: manifestData,
                helper: Self.validHelper.get(),
                tamperBundleAfterSigning: true
            )
            let result = try runSmokeCheck(bundleURL: bundle)
            #expect(result.status != 0)
        }

        do {
            let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-smoke-devices-fail-\(UUID().uuidString)")
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: tempDir) }

            let bundle = try makeSignedBundle(
                in: tempDir,
                manifestData: manifestData,
                helper: Self.failingDevicesHelper.get()
            )
            let result = try runSmokeCheck(bundleURL: bundle)
            #expect(result.status != 0)
        }
    }

    @Test func smokeCheckAcceptsValidSignedBundleWithFinderInfoDetritusAndStillRejectsTampering() throws {
        let fm = FileManager.default
        let manifestData = try Data(contentsOf: Self.manifestSourceURL)
        let finderInfoHex = "0000000000000000200000000000000000000000000000000000000000000000"

        do {
            let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-smoke-finderinfo-valid-\(UUID().uuidString)")
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: tempDir) }

            let bundle = try makeSignedBundle(
                in: tempDir,
                manifestData: manifestData,
                helper: Self.validHelper.get()
            )
            let xattrResult = try Self.runProcess(
                "/usr/bin/xattr",
                arguments: ["-wx", "com.apple.FinderInfo", finderInfoHex, bundle.path]
            )
            #expect(xattrResult.status == 0, "xattr failed: \(xattrResult.stderr)")

            let result = try runSmokeCheck(bundleURL: bundle)
            #expect(result.status == 0, "Expected valid signed bundle with FinderInfo detritus to pass smoke check, stderr: \(result.stderr)")
        }

        do {
            let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-smoke-finderinfo-tampered-\(UUID().uuidString)")
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: tempDir) }

            let bundle = try makeSignedBundle(
                in: tempDir,
                manifestData: manifestData,
                helper: Self.validHelper.get(),
                tamperBundleAfterSigning: true
            )
            let xattrResult = try Self.runProcess(
                "/usr/bin/xattr",
                arguments: ["-wx", "com.apple.FinderInfo", finderInfoHex, bundle.path]
            )
            #expect(xattrResult.status == 0, "xattr failed: \(xattrResult.stderr)")

            let result = try runSmokeCheck(bundleURL: bundle)
            #expect(result.status != 0)
        }
    }
}
