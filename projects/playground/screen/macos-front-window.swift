import AppKit
import AVFoundation
import CoreGraphics
import Foundation
import ImageIO
import ScreenCaptureKit
import UniformTypeIdentifiers

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(EXIT_FAILURE)
}

struct FrontWindow: Equatable {
    let owner: String
    let title: String
    let id: CGWindowID
    let pid: pid_t
}

@MainActor
func frontWindow() -> FrontWindow {
    guard let front = NSWorkspace.shared.frontmostApplication,
          let list = CGWindowListCopyWindowInfo(
            [.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID
          ) as? [[String: Any]],
          let window = list.first(where: {
              ($0[kCGWindowOwnerPID as String] as? Int32) == front.processIdentifier
              && ($0[kCGWindowLayer as String] as? Int) == 0
          })
    else {
        fail("no visible window in the frontmost application")
    }
    guard NSWorkspace.shared.frontmostApplication?.processIdentifier == front.processIdentifier else {
        fail("foreground application changed during the window probe")
    }
    guard let owner = window[kCGWindowOwnerName as String] as? String,
          let title = window[kCGWindowName as String] as? String,
          let id = window[kCGWindowNumber as String] as? UInt32,
          id != kCGNullWindowID,
          !owner.isEmpty, !title.isEmpty,
          owner.rangeOfCharacter(from: .controlCharacters) == nil,
          title.rangeOfCharacter(from: .controlCharacters) == nil
    else {
        if !CGPreflightScreenCaptureAccess() {
            fail("macOS Screen Recording permission is unavailable in this launch context")
        }
        fail("front window has no readable title or window identity")
    }
    return FrontWindow(owner: owner, title: title, id: id, pid: front.processIdentifier)
}

@available(macOS 14.0, *)
@MainActor
func captureWindow(id: CGWindowID, destination: URL, cropTopPixels: Int) async throws {
    guard CGPreflightScreenCaptureAccess() else {
        fail("macOS Screen Recording permission is unavailable in this launch context")
    }
    let expected = frontWindow()
    guard expected.id == id else {
        fail("requested window is no longer frontmost")
    }
    let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
    guard let window = content.windows.first(where: {
        $0.windowID == id && $0.owningApplication?.processID == expected.pid
    }), frontWindow() == expected else {
        fail("requested window changed before capture")
    }
    let filter = SCContentFilter(desktopIndependentWindow: window)
    let settings = SCStreamConfiguration()
    let size = filter.contentRect.size
    let nativeScale = CGFloat(filter.pointPixelScale)
    guard size.width.isFinite, size.height.isFinite, nativeScale.isFinite,
          size.width > 0, size.height > 0, nativeScale > 0 else {
        fail("invalid window dimensions")
    }
    let scale = min(nativeScale, 4096 / max(size.width, size.height))
    settings.width = max(1, Int((size.width * scale).rounded()))
    settings.height = max(1, Int((size.height * scale).rounded()))
    settings.ignoreShadowsSingleWindow = true
    settings.showsCursor = false
    let captured = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: settings)
    guard frontWindow() == expected else {
        fail("requested window changed during capture")
    }
    let image: CGImage
    if cropTopPixels == 0 {
        image = captured
    } else {
        guard cropTopPixels < captured.height,
              let cropped = captured.cropping(to: CGRect(
                x: 0, y: cropTopPixels, width: captured.width, height: captured.height - cropTopPixels
              )) else {
            fail("top crop must leave a nonempty window image")
        }
        image = cropped
    }
    let png = NSMutableData()
    guard let encoder = CGImageDestinationCreateWithData(png, UTType.png.identifier as CFString, 1, nil) else {
        fail("could not start PNG encoding")
    }
    CGImageDestinationAddImage(encoder, image, nil)
    guard CGImageDestinationFinalize(encoder) else {
        fail("could not encode window PNG")
    }
    try (png as Data).write(to: destination, options: .withoutOverwriting)
}

let arguments = Array(CommandLine.arguments.dropFirst())
if arguments == ["--check-microphone-permission"] || arguments == ["--request-microphone-permission"] {
    var authorization = AVCaptureDevice.authorizationStatus(for: .audio)
    if arguments == ["--request-microphone-permission"] && authorization == .notDetermined {
        guard let purpose = Bundle.main.object(forInfoDictionaryKey: "NSMicrophoneUsageDescription") as? String,
              !purpose.isEmpty else {
            fail("requesting microphone permission requires the CPT Window Capture app bundle")
        }
        if await AVCaptureDevice.requestAccess(for: .audio) {
            authorization = .authorized
        } else {
            authorization = AVCaptureDevice.authorizationStatus(for: .audio)
        }
    }
    let status: String
    switch authorization {
    case .authorized: status = "authorized"
    case .notDetermined: status = "not-determined"
    case .denied: status = "denied"
    case .restricted: status = "restricted"
    @unknown default: status = "unknown"
    }
    print(status)
    exit(status == "authorized" ? EXIT_SUCCESS : EXIT_FAILURE)
} else if arguments == ["--check-permission"] || arguments == ["--request-permission"] {
    let granted = CGPreflightScreenCaptureAccess()
        || (arguments == ["--request-permission"] && CGRequestScreenCaptureAccess())
    guard granted else {
        fail("macOS Screen Recording permission is unavailable in this launch context")
    }
    print("macOS Screen Recording permission is available")
} else if arguments.isEmpty {
    let window = frontWindow()
    print("\(window.owner)\t\(window.title)\t\(window.id)")
} else if (arguments.count == 3 || arguments.count == 5), arguments[0] == "--capture",
          let id = CGWindowID(arguments[1]), id != kCGNullWindowID, arguments[2].hasPrefix("/") {
    guard #available(macOS 14.0, *) else {
        fail("native window capture requires macOS 14 or later")
    }
    let cropTopPixels: Int
    if arguments.count == 5 {
        guard arguments[3] == "--crop-top-pixels", let pixels = Int(arguments[4]), pixels > 0 else {
            fail("--crop-top-pixels requires a positive integer")
        }
        cropTopPixels = pixels
    } else {
        cropTopPixels = 0
    }
    do {
        try await captureWindow(id: id, destination: URL(fileURLWithPath: arguments[2]),
                                cropTopPixels: cropTopPixels)
    } catch {
        fail("could not capture requested window: \(error.localizedDescription)")
    }
} else {
    fail("usage: cpt-macos-front-window [--check-permission | --request-permission | --check-microphone-permission | --request-microphone-permission | --capture <window-id> <absolute-output> [--crop-top-pixels <pixels>]]")
}
