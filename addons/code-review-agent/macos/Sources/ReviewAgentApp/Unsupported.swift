// The app is macOS only; elsewhere the target builds to this stub, so
// `swift build` and `swift test` work on Linux for ReviewAgentCore.
#if !canImport(SwiftUI)
@main
enum Unsupported {
    static func main() {
        print("Review Agent is a macOS app; on Linux, run `review-agent app` for the web UI.")
    }
}
#endif
