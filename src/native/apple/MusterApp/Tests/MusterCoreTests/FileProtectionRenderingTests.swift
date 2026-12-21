#if os(macOS)
import AppKit
import SwiftUI
import XCTest
import MusterCore
@testable import MusterUI

final class FileProtectionRenderingTests: XCTestCase {
    /// A program's records fold to one line and open to every record, the
    /// way a conversation folds a run of tool calls (ADR 0023 §9).
    @MainActor
    func testRecordGroupFoldsToOneLine() throws {
        let process = "/Applications/Example.app/Contents/MacOS/Example"
        let group = Muster_App_FileGuardEventGroupView.with { group in
            group.key = "com.example.app"
            group.title = "Example"
            group.process = process
            group.signingID = "com.example.app"
            group.app = "/Applications/Example.app"
            group.summary = "9 blocked"
            group.denied = true
            group.time = "Just now"
            group.events = (0..<9).map { index in
                .with {
                    $0.time = "Just now"
                    $0.path = index.isMultiple(of: 2) ? "/Users/example/.codex/auth.json" : "/Users/example/.codex/config.toml"
                    $0.operation = "Read"
                    $0.process = process
                    $0.denied = true
                }
            }
        }
        func render(open: Bool) throws -> CGImage {
            let view = FileGuardEventGroup(group: group, open: .constant(open))
                .frame(width: 640).padding(12).environment(\.colorScheme, .dark)
                .background(Color(white: 0.15))
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            return try XCTUnwrap(renderer.cgImage)
        }
        let folded = try render(open: false)
        let opened = try render(open: true)
        XCTAssertLessThan(folded.height, 120, "folded to one line")
        XCTAssertGreaterThan(opened.height - folded.height, 300, "every record shows once open")
        for (name, image) in [("folded", folded), ("open", opened)] {
            try XCTUnwrap(NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]))
                .write(to: FileManager.default.temporaryDirectory.appendingPathComponent("muster-fileguard-group-\(name).png"))
        }
    }
}
#endif
