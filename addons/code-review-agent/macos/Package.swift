// swift-tools-version: 5.10
// Review Agent for macOS (ADR 0530): a native SwiftUI shell around the
// review engine. The engine is the bundled Python program
// (`review-agent app --shell`); the app starts it, talks to its local API,
// and decides nothing about reviews itself.
//
// ReviewAgentCore is Foundation only, so it builds and tests on Linux too.
// The ReviewAgent app target is SwiftUI and AppKit; on Linux it builds to a
// stub that says so. packaging/build_app.py turns the release build into
// "Review Agent.app" with the engine inside.
import PackageDescription

let package = Package(
    name: "ReviewAgent",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "ReviewAgentCore", targets: ["ReviewAgentCore"]),
        .executable(name: "ReviewAgent", targets: ["ReviewAgent"]),
    ],
    targets: [
        .target(name: "ReviewAgentCore"),
        .executableTarget(name: "ReviewAgent", dependencies: ["ReviewAgentCore"], path: "Sources/ReviewAgentApp"),
        // API answers captured from the engine and a fake engine live in
        // Tests/Fixtures, read by path (no resource bundle to set up).
        .testTarget(name: "ReviewAgentCoreTests", dependencies: ["ReviewAgentCore"]),
    ],
    swiftLanguageVersions: [.v5]
)
