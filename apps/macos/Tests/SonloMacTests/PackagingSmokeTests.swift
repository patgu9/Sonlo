import Foundation
import Testing

@Suite("Packaged App Smoke Check")
struct PackagingSmokeTests {
    private static var repoRoot: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // SonloMacTests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // macos
            .deletingLastPathComponent() // apps
            .deletingLastPathComponent() // repo root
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

    private static let validHelperScript = """
    #!/usr/bin/env python3
    import json, os, pathlib, sys
    if os.environ.get("SONLO_DEVICE_MANIFEST_PATH"):
        sys.exit("SONLO_DEVICE_MANIFEST_PATH should be unset during smoke check")
    manifest = pathlib.Path(__file__).resolve().parent.parent / "Resources" / "device-manifest.json"
    if not manifest.is_file():
        print(json.dumps({"failure": "audio_error"}))
        sys.exit(0)
    for raw in sys.stdin:
        msg = json.loads(raw)
        if msg.get("cmd") == "devices":
            print(json.dumps({"devices": {
                "platform": "mac_os",
                "physical_mics": [],
                "virtual_mic_ready": False,
                "default_mic_loopback": False,
                "output_route": "built_in_speaker",
                "aec_capability": "mac_os_voice_processing_io"
            }}))
            break
    """

    private static let failingDevicesHelperScript = """
    #!/usr/bin/env python3
    import json, sys
    for raw in sys.stdin:
        msg = json.loads(raw)
        if msg.get("cmd") == "devices":
            print(json.dumps({"failure": "audio_error"}))
            break
    """

    private func runProcess(_ executable: String, arguments: [String]) throws -> (status: Int32, stdout: String, stderr: String) {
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
        helperScript: String,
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
        try Data(helperScript.utf8).write(to: helperURL)
        try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: helperURL.path)

        let manifestDestURL = resourcesDir.appendingPathComponent("device-manifest.json")
        if let manifestData {
            try manifestData.write(to: manifestDestURL)
        }

        for target in [helperURL.path, appExecURL.path] {
            let result = try runProcess("/usr/bin/codesign", arguments: ["--force", "--sign", "-", target])
            #expect(result.status == 0, "codesign failed on \(target): \(result.stderr)")
        }
        let deepResult = try runProcess("/usr/bin/codesign", arguments: ["--force", "--deep", "--sign", "-", bundleURL.path])
        #expect(deepResult.status == 0, "codesign --deep failed: \(deepResult.stderr)")

        if tamperBundleAfterSigning {
            try Data("unsigned-tamper\n".utf8).write(to: resourcesDir.appendingPathComponent("tampered.txt"))
        }

        return bundleURL
    }

    private func runSmokeCheck(bundleURL: URL) throws -> (status: Int32, stdout: String, stderr: String) {
        try runProcess("/usr/bin/env", arguments: ["bash", Self.buildScriptURL.path, "--smoke-only", bundleURL.path])
    }

    @Test func smokeCheckPassesForValidSignedBundleAndRejectsBrokenManifestSignatureOrDevices() throws {
        let fm = FileManager.default
        let manifestData = try Data(contentsOf: Self.manifestSourceURL)

        // 1. Valid signed bundle with identical manifest and working devices query passes
        do {
            let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-smoke-valid-\(UUID().uuidString)")
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: tempDir) }

            let bundle = try makeSignedBundle(
                in: tempDir,
                manifestData: manifestData,
                helperScript: Self.validHelperScript
            )
            let result = try runSmokeCheck(bundleURL: bundle)
            #expect(result.status == 0, "Expected valid bundle smoke check to pass, stderr: \(result.stderr)")
        }

        // 2. Missing device-manifest.json fails
        do {
            let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-smoke-missing-\(UUID().uuidString)")
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: tempDir) }

            let bundle = try makeSignedBundle(
                in: tempDir,
                manifestData: nil,
                helperScript: Self.validHelperScript
            )
            let result = try runSmokeCheck(bundleURL: bundle)
            #expect(result.status != 0)
        }

        // 3. Mismatched device-manifest.json (even when validly signed) fails
        do {
            let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-smoke-mismatch-\(UUID().uuidString)")
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: tempDir) }

            let bundle = try makeSignedBundle(
                in: tempDir,
                manifestData: Data("{\"schema_version\":999}\n".utf8),
                helperScript: Self.validHelperScript
            )
            let result = try runSmokeCheck(bundleURL: bundle)
            #expect(result.status != 0)
        }

        // 4. Tampered bundle after signing fails signature verification even with identical manifest
        do {
            let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-smoke-tampered-\(UUID().uuidString)")
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: tempDir) }

            let bundle = try makeSignedBundle(
                in: tempDir,
                manifestData: manifestData,
                helperScript: Self.validHelperScript,
                tamperBundleAfterSigning: true
            )
            let result = try runSmokeCheck(bundleURL: bundle)
            #expect(result.status != 0)
        }

        // 5. Failing devices query fails even when manifest and signature are valid
        do {
            let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-smoke-devices-fail-\(UUID().uuidString)")
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: tempDir) }

            let bundle = try makeSignedBundle(
                in: tempDir,
                manifestData: manifestData,
                helperScript: Self.failingDevicesHelperScript
            )
            let result = try runSmokeCheck(bundleURL: bundle)
            #expect(result.status != 0)
        }
    }

    @Test func smokeCheckAcceptsValidSignedBundleWithFinderInfoDetritusAndStillRejectsTampering() throws {
        let fm = FileManager.default
        let manifestData = try Data(contentsOf: Self.manifestSourceURL)
        let finderInfoHex = "0000000000000000200000000000000000000000000000000000000000000000"

        // Valid signed bundle that gains com.apple.FinderInfo detritus after signing
        // must still pass --smoke-only when verified via a clean relocated copy.
        do {
            let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-smoke-finderinfo-valid-\(UUID().uuidString)")
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: tempDir) }

            let bundle = try makeSignedBundle(
                in: tempDir,
                manifestData: manifestData,
                helperScript: Self.validHelperScript
            )
            let xattrResult = try runProcess(
                "/usr/bin/xattr",
                arguments: ["-wx", "com.apple.FinderInfo", finderInfoHex, bundle.path]
            )
            #expect(xattrResult.status == 0, "xattr failed: \(xattrResult.stderr)")

            let result = try runSmokeCheck(bundleURL: bundle)
            #expect(result.status == 0, "Expected valid signed bundle with FinderInfo detritus to pass smoke check, stderr: \(result.stderr)")
        }

        // Tampered bundle with the same FinderInfo detritus must still fail signature verification.
        do {
            let tempDir = fm.temporaryDirectory.appendingPathComponent("sonlo-smoke-finderinfo-tampered-\(UUID().uuidString)")
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: tempDir) }

            let bundle = try makeSignedBundle(
                in: tempDir,
                manifestData: manifestData,
                helperScript: Self.validHelperScript,
                tamperBundleAfterSigning: true
            )
            let xattrResult = try runProcess(
                "/usr/bin/xattr",
                arguments: ["-wx", "com.apple.FinderInfo", finderInfoHex, bundle.path]
            )
            #expect(xattrResult.status == 0, "xattr failed: \(xattrResult.stderr)")

            let result = try runSmokeCheck(bundleURL: bundle)
            #expect(result.status != 0)
        }
    }
}
