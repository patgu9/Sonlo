// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "LocalInference",
    platforms: [.macOS(.v14)],
    targets: [
        .executableTarget(name: "LocalInference"),
        .testTarget(name: "ProbeTests", dependencies: ["LocalInference"])
    ]
)
