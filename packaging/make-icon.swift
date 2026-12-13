// Draws ebrowser's app icon: swift packaging/make-icon.swift <out.iconset>, then iconutil.
// A plain squircle with a gradient and a lowercase "e": ebrowser's own, not Cra's or Arc's.
import AppKit

let out = URL(fileURLWithPath: CommandLine.arguments[1])
try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)

func draw(_ px: Int) -> Data {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8,
                               samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                               colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let s = CGFloat(px)
    // Apple's grid: the shape fills 824 of 1024, centred.
    let inset = s * 100 / 1024
    let box = NSRect(x: inset, y: inset, width: s - 2 * inset, height: s - 2 * inset)
    let shape = NSBezierPath(roundedRect: box, xRadius: box.width * 0.225, yRadius: box.width * 0.225)
    NSGradient(colors: [NSColor(srgbRed: 0.33, green: 0.62, blue: 0.98, alpha: 1),
                        NSColor(srgbRed: 0.38, green: 0.30, blue: 0.86, alpha: 1)])!
        .draw(in: shape, angle: -60)
    let font = NSFont.systemFont(ofSize: box.width * 0.70, weight: .bold)
    let rounded = font.fontDescriptor.withDesign(.rounded).flatMap { NSFont(descriptor: $0, size: font.pointSize) } ?? font
    let text = NSAttributedString(string: "e", attributes: [.font: rounded, .foregroundColor: NSColor.white])
    let size = text.size()
    text.draw(at: NSPoint(x: box.midX - size.width / 2, y: box.midY - size.height / 2 + box.height * 0.03))
    NSGraphicsContext.restoreGraphicsState()
    return rep.representation(using: .png, properties: [:])!
}

for pt in [16, 32, 128, 256, 512] {
    try! draw(pt).write(to: out.appendingPathComponent("icon_\(pt)x\(pt).png"))
    try! draw(pt * 2).write(to: out.appendingPathComponent("icon_\(pt)x\(pt)@2x.png"))
}
