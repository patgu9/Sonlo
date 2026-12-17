// swift-tools-version: 6.0

import PackageDescription

let package = Package(
    name: "Sonlo",
    defaultLocalization: "zh-Hans",
    platforms: [
        .macOS(.v14),
    ],
    products: [
        .library(
            name: "SonloMacCore",
            targets: ["SonloMacCore"]
        ),
        .library(
            name: "SonloXVCCore",
            targets: ["SonloXVCCore"]
        ),
        .executable(
            name: "Sonlo",
            targets: ["Sonlo"]
        ),
        .executable(
            name: "sonlo-xvc",
            targets: ["SonloXVC"]
        ),
    ],
    targets: [
        .target(
            name: "SonloMacCore",
            path: "Sources/SonloMacCore",
            resources: [.copy("Resources/voice-samples")],
            linkerSettings: [
                .linkedFramework("AppKit"),
                .linkedFramework("AVFoundation"),
                .linkedFramework("Carbon"),
                .linkedFramework("Security"),
                .linkedFramework("SwiftUI"),
            ]
        ),
        .target(
            name: "SonloXVCCore",
            path: "Sources/SonloXVCCore",
            linkerSettings: [
                .linkedFramework("Accelerate"),
                .linkedFramework("CoreML"),
            ]
        ),
        .executableTarget(
            name: "Sonlo",
            dependencies: ["SonloMacCore"],
            path: "Sources/Sonlo"
        ),
        .executableTarget(
            name: "SonloXVC",
            dependencies: ["SonloXVCCore"],
            path: "Sources/SonloXVC"
        ),
        .testTarget(
            name: "SonloMacTests",
            dependencies: ["SonloMacCore", "SonloXVCCore"],
            path: "Tests/SonloMacTests"
        ),
    ]
)
