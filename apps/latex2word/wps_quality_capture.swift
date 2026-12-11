// Capture one verified native WPS export window and recognize only its AX quality field.
import Foundation
import CoreGraphics
import ImageIO

struct Rect: Codable, Equatable {
    let x: Double; let y: Double; let width: Double; let height: Double
}
struct Request: Decodable {
    let pid: Int; let window: Rect; let control: Rect
    let image: String; let crop: String; let report: String
}
struct Report: Codable {
    let pid: Int; let windowId: UInt32; let windowName: String
    let window: Rect; let control: Rect; let windowStable: Bool
    let image: String; let crop: String; let pixelScale: Double
}
enum CaptureError: Error { case invalid(String) }
func require(_ condition: Bool, _ message: String) throws {
    if !condition { throw CaptureError.invalid(message) }
}
func matchingWindow(_ request: Request) throws -> UInt32 {
    let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
    guard let windows = info as? [[String: Any]] else {
        throw CaptureError.invalid("Cannot enumerate native windows")
    }
    let matches = windows.filter { item in
        guard (item[kCGWindowOwnerPID as String] as? NSNumber)?.intValue == request.pid,
              item[kCGWindowName as String] as? String == "输出为PDF",
              let bounds = item[kCGWindowBounds as String] as? [String: NSNumber],
              (item[kCGWindowAlpha as String] as? NSNumber)?.doubleValue == 1 else { return false }
        return bounds["X"]?.doubleValue == request.window.x
            && bounds["Y"]?.doubleValue == request.window.y
            && bounds["Width"]?.doubleValue == request.window.width
            && bounds["Height"]?.doubleValue == request.window.height
    }
    try require(matches.count == 1, "Expected one exact PID/title/AX-frame native export window")
    guard let id = (matches[0][kCGWindowNumber as String] as? NSNumber)?.uint32Value else {
        throw CaptureError.invalid("Missing native window ID")
    }
    return id
}
func savePNG(_ image: CGImage, _ path: String) throws {
    guard let destination = CGImageDestinationCreateWithURL(URL(fileURLWithPath: path) as CFURL, "public.png" as CFString, 1, nil) else {
        throw CaptureError.invalid("Cannot create evidence PNG")
    }
    CGImageDestinationAddImage(destination, image, nil)
    try require(CGImageDestinationFinalize(destination), "Cannot finalize evidence PNG")
}
func run() throws {
    try require(CommandLine.arguments.count == 2, "Expected a capture request JSON file")
    let request = try JSONDecoder().decode(Request.self, from: Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1])))
    for path in [request.image, request.crop, request.report] {
        try require(!FileManager.default.fileExists(atPath: path), "Refusing an existing capture artifact")
    }
    let id = try matchingWindow(request)
    let capture = Process()
    capture.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    capture.arguments = ["-x", "-o", "-l", String(id), request.image]
    try capture.run(); capture.waitUntilExit()
    try require(capture.terminationStatus == 0, "Native window capture failed")
    guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: request.image) as CFURL, nil),
          let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
        throw CaptureError.invalid("Cannot decode native window capture")
    }
    let sx = Double(image.width) / request.window.width
    let sy = Double(image.height) / request.window.height
    try require(sx.isFinite && sx >= 1 && sx <= 3 && abs(sx - sy) < 0.0001, "Native capture and AX window geometry disagree")
    let control = request.control
    let cropRect = CGRect(x: (control.x - request.window.x) * sx,
                          y: (control.y - request.window.y) * sy,
                          width: control.width * sx, height: control.height * sy)
    try require(cropRect.minX >= 0 && cropRect.minY >= 0 && cropRect.maxX <= Double(image.width) && cropRect.maxY <= Double(image.height), "Quality field is outside native image")
    guard let crop = image.cropping(to: cropRect) else { throw CaptureError.invalid("Cannot crop exact AX field") }
    try savePNG(crop, request.crop)
    let stable = try matchingWindow(request) == id
    try require(stable, "Native export window moved or changed during quality capture")
    let report = Report(pid: request.pid, windowId: id, windowName: "输出为PDF",
                        window: request.window, control: control, windowStable: stable,
                        image: request.image, crop: request.crop, pixelScale: sx)
    let encoder = JSONEncoder(); encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
    try encoder.encode(report).write(to: URL(fileURLWithPath: request.report))
}
do { try run() } catch { fputs("WPS quality capture failed: \(error)\n", stderr); exit(1) }
