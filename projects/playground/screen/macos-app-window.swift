// cpt's `app-window` backend for macOS 14+: a picture of one window of an app, chosen by its
// bundle id and a part of its title, whether it is in front or not (ScreenCaptureKit with a
// single-window filter, so nothing in front of it shows).
//
//   cpt-macos-app-window <bundle-id> <title-part or ""> <absolute-output.png>
//
// Writes the PNG and prints the window it took: `bundle-id<TAB>title<TAB>window-id`. Of the
// app's windows on screen whose title holds the part, it takes the largest (a meeting's
// window over its chat list). Exit 3: no such window. Not tested in CI (no screen there):
// see projects/playground/README.md for the manual check.
import CoreGraphics
import Foundation
import ImageIO
import ScreenCaptureKit
import UniformTypeIdentifiers

func fail(_ message: String, _ code: Int32 = EXIT_FAILURE) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(code)
}

let arguments = Array(CommandLine.arguments.dropFirst())
guard arguments.count == 3, !arguments[0].isEmpty, arguments[2].hasPrefix("/") else {
    fail("usage: cpt-macos-app-window <bundle-id> <title-part or \"\"> <absolute-output.png>")
}
let (bundle, part, output) = (arguments[0], arguments[1], URL(fileURLWithPath: arguments[2]))
@available(macOS 14.0, *)
func capture(bundle: String, part: String, output: URL) async throws {
    let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
    let candidates = content.windows.filter {
        $0.owningApplication?.bundleIdentifier == bundle && $0.windowLayer == 0
            && ($0.title.map { !$0.isEmpty && (part.isEmpty || $0.contains(part)) } ?? false)
    }
    guard let window = candidates.max(by: { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }),
          let title = window.title, title.rangeOfCharacter(from: .controlCharacters) == nil else {
        fail("no window of \(bundle) on screen with that title", 3)
    }
    let filter = SCContentFilter(desktopIndependentWindow: window)
    let settings = SCStreamConfiguration()
    let size = filter.contentRect.size
    let scale = min(CGFloat(filter.pointPixelScale), 4096 / max(size.width, size.height, 1))
    settings.width = max(1, Int((size.width * scale).rounded()))
    settings.height = max(1, Int((size.height * scale).rounded()))
    settings.ignoreShadowsSingleWindow = true
    settings.showsCursor = false
    let image: CGImage = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: settings)
    let png = NSMutableData()
    guard let encoder = CGImageDestinationCreateWithData(png, UTType.png.identifier as CFString, 1, nil) else {
        fail("could not start PNG encoding")
    }
    CGImageDestinationAddImage(encoder, image, nil)
    guard CGImageDestinationFinalize(encoder) else { fail("could not encode the window's PNG") }
    try (png as Data).write(to: output, options: .withoutOverwriting)
    print("\(bundle)\t\(title)\t\(window.windowID)")
}

guard #available(macOS 14.0, *) else { fail("window capture requires macOS 14 or later") }
guard CGPreflightScreenCaptureAccess() else {
    fail("macOS Screen Recording permission is unavailable in this launch context")
}
do {
    try await capture(bundle: bundle, part: part, output: output)
} catch {
    fail("could not capture the window: \(error.localizedDescription)")
}
