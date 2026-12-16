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
        .executable(
            name: "Sonlo",
            targets: ["Sonlo"]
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
        .executableTarget(
            name: "Sonlo",
            dependencies: ["SonloMacCore"],
            path: "Sources/Sonlo"
        ),
        .testTarget(
            name: "SonloMacTests",
            dependencies: ["SonloMacCore"],
            path: "Tests/SonloMacTests"
        ),
    ]
)
