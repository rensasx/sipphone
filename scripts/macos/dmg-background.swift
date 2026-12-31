// Draws the picture behind the icons of the macOS install window.
// Usage: swift dmg-background.swift <app name> <width> <height> <icon y> <scale> <out.png>
import AppKit

let args = CommandLine.arguments
guard args.count == 7,
    let width = Double(args[2]), let height = Double(args[3]),
    let iconY = Double(args[4]), let scale = Double(args[5]),
    let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: Int(width * scale), pixelsHigh: Int(height * scale),
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)
else {
    FileHandle.standardError.write(Data("dmg-background: wrong arguments\n".utf8))
    exit(2)
}
let appName = args[1]
bitmap.size = NSSize(width: width, height: height)
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)

// Light in both themes: Finder writes the names of the icons in black over a picture.
NSGradient(
    starting: NSColor(red: 0.97, green: 0.98, blue: 1.0, alpha: 1),
    ending: NSColor(red: 0.86, green: 0.91, blue: 0.99, alpha: 1)
)?.draw(in: NSRect(x: 0, y: 0, width: width, height: height), angle: -90)

func write(_ text: String, size: CGFloat, weight: NSFont.Weight, gray: CGFloat, top: Double) {
    let line = NSAttributedString(
        string: text,
        attributes: [
            .font: NSFont.systemFont(ofSize: size, weight: weight),
            .foregroundColor: NSColor(white: gray, alpha: 1),
        ])
    let box = line.size()
    line.draw(at: NSPoint(x: (width - box.width) / 2, y: height - top - box.height))
}

write("Drag \(appName) to Applications", size: 20, weight: .semibold, gray: 0.15, top: 34)
write(
    "Updating? Quit \(appName) first, then choose Replace.",
    size: 12, weight: .regular, gray: 0.38, top: height - 62)

// The arrow between the two icons.
let middle = height - iconY
let arrow = NSBezierPath()
arrow.move(to: NSPoint(x: width / 2 - 36, y: middle))
arrow.line(to: NSPoint(x: width / 2 + 36, y: middle))
arrow.move(to: NSPoint(x: width / 2 + 18, y: middle + 18))
arrow.line(to: NSPoint(x: width / 2 + 36, y: middle))
arrow.line(to: NSPoint(x: width / 2 + 18, y: middle - 18))
arrow.lineWidth = 6
arrow.lineCapStyle = .round
arrow.lineJoinStyle = .round
NSColor(red: 0.04, green: 0.52, blue: 1.0, alpha: 1).setStroke()
arrow.stroke()

guard let png = bitmap.representation(using: .png, properties: [:]) else { exit(1) }
try png.write(to: URL(fileURLWithPath: args[6]))
