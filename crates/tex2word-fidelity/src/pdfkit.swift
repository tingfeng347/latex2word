import AppKit
import Foundation
import PDFKit

struct Glyph: Encodable {
    let text: String
    let x_pt: Double
    let y_pt: Double
    let width_pt: Double
    let height_pt: Double
    let font: String?
    let font_size_pt: Double?
}

struct Page: Encodable {
    let index: Int
    let width_pt: Double
    let height_pt: Double
    let image: String
    let glyphs: [Glyph]
}

struct Layout: Encodable {
    let version: Int
    let pages: [Page]
}

func fail(_ message: String) -> Never {
    fputs("tex2word PDFKit: \(message)\n", stderr)
    exit(1)
}

guard CommandLine.arguments.count == 4 else {
    fail("usage: pdfkit.swift INPUT.pdf OUTPUT_DIR DPI")
}
let pdfURL = URL(fileURLWithPath: CommandLine.arguments[1])
let outputURL = URL(fileURLWithPath: CommandLine.arguments[2], isDirectory: true)
guard let dpi = Int(CommandLine.arguments[3]), (1...1200).contains(dpi) else {
    fail("DPI must be between 1 and 1200")
}
guard let document = PDFDocument(url: pdfURL) else {
    fail("cannot open PDF \(pdfURL.path)")
}
if document.pageCount == 0 {
    fail("PDF contains no pages")
}

let scale = CGFloat(dpi) / 72.0
var pages: [Page] = []
for pageIndex in 0..<document.pageCount {
    guard let page = document.page(at: pageIndex) else {
        fail("cannot read page \(pageIndex + 1)")
    }
    let rotation = ((page.rotation % 360) + 360) % 360
    guard rotation == 0 else {
        fail("page \(pageIndex + 1) has rotation \(rotation) degrees; rotated pages are not supported yet")
    }
    let bounds = page.bounds(for: .cropBox).standardized
    guard bounds.width > 0, bounds.height > 0 else {
        fail("page \(pageIndex + 1) has invalid media bounds")
    }

    let width = max(1, Int(ceil(bounds.width * scale)))
    let height = max(1, Int(ceil(bounds.height * scale)))
    guard let context = CGContext(
        data: nil,
        width: width,
        height: height,
        bitsPerComponent: 8,
        bytesPerRow: 0,
        space: CGColorSpaceCreateDeviceRGB(),
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else {
        fail("cannot allocate raster for page \(pageIndex + 1)")
    }
    context.setFillColor(NSColor.white.cgColor)
    context.fill(CGRect(x: 0, y: 0, width: width, height: height))
    context.saveGState()
    context.scaleBy(x: scale, y: scale)
    context.translateBy(x: -bounds.minX, y: -bounds.minY)
    page.draw(with: .cropBox, to: context)
    context.restoreGState()
    guard let cgImage = context.makeImage() else {
        fail("cannot encode raster for page \(pageIndex + 1)")
    }
    let bitmap = NSBitmapImageRep(cgImage: cgImage)
    guard let png = bitmap.representation(using: .png, properties: [:]) else {
        fail("cannot encode PNG for page \(pageIndex + 1)")
    }
    let imageName = String(format: "page-%04d.png", pageIndex + 1)
    do {
        try png.write(to: outputURL.appendingPathComponent(imageName), options: .atomic)
    } catch {
        fail("cannot write \(imageName): \(error.localizedDescription)")
    }

    var glyphs: [Glyph] = []
    if let attributed = page.attributedString {
        let nsText = attributed.string as NSString
        nsText.enumerateSubstrings(
            in: NSRange(location: 0, length: nsText.length),
            options: .byComposedCharacterSequences
        ) { text, range, _, _ in
            guard let text, !text.isEmpty else { return }
            var box = CGRect.null
            for characterIndex in range.location..<(range.location + range.length) {
                let characterBox = page.characterBounds(at: characterIndex)
                if !characterBox.isNull && !characterBox.isInfinite {
                    box = box.union(characterBox)
                }
            }
            guard !box.isNull && !box.isInfinite else { return }
            let localBox = box.offsetBy(dx: -bounds.minX, dy: -bounds.minY)
            let attrs = attributed.attributes(at: range.location, effectiveRange: nil)
            let font = (attrs[.font] as? NSFont)?.fontName
            let fontSize = (attrs[.font] as? NSFont).map { Double($0.pointSize) }
            glyphs.append(Glyph(
                text: text,
                x_pt: Double(localBox.minX),
                y_pt: Double(bounds.height - localBox.maxY),
                width_pt: Double(localBox.width),
                height_pt: Double(localBox.height),
                font: font,
                font_size_pt: fontSize
            ))
        }
    }

    pages.append(Page(
        index: pageIndex,
        width_pt: Double(bounds.width),
        height_pt: Double(bounds.height),
        image: imageName,
        glyphs: glyphs
    ))
}

let encoder = JSONEncoder()
encoder.outputFormatting = [.sortedKeys]
do {
    let data = try encoder.encode(Layout(version: 1, pages: pages))
    try data.write(to: outputURL.appendingPathComponent("layout.json"), options: .atomic)
} catch {
    fail("cannot write layout.json: \(error.localizedDescription)")
}
