// Draws the app icons: a word as three bars, its focal letter red, between two guide marks.
// Run from this folder: swift icon.swift
import AppKit

func draw(_ name: String, back: CGColor?, bar: CGColor, mark: CGColor, focal: CGColor) {
    let size = 1024
    let space = CGColorSpace(name: CGColorSpace.sRGB)!
    let alpha = back == nil ? CGImageAlphaInfo.premultipliedLast : .noneSkipLast
    let g = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0, space: space, bitmapInfo: alpha.rawValue)!
    if let back { g.setFillColor(back); g.fill(CGRect(x: 0, y: 0, width: size, height: size)) }
    func pill(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ c: CGColor) {
        let r = min(w, h) / 2
        g.setFillColor(c)
        g.addPath(CGPath(roundedRect: CGRect(x: x, y: y, width: w, height: h), cornerWidth: r, cornerHeight: r, transform: nil))
        g.fillPath()
    }
    pill(172, 462, 188, 100, bar)
    pill(404, 392, 100, 240, focal)
    pill(548, 462, 304, 100, bar)
    pill(440, 724, 28, 112, mark)
    pill(440, 188, 28, 112, mark)
    let png = NSBitmapImageRep(cgImage: g.makeImage()!).representation(using: .png, properties: [:])!
    try! png.write(to: URL(fileURLWithPath: name))
}

func rgb(_ hex: Int) -> CGColor {
    CGColor(srgbRed: CGFloat(hex >> 16 & 255) / 255, green: CGFloat(hex >> 8 & 255) / 255, blue: CGFloat(hex & 255) / 255, alpha: 1)
}
let white = rgb(0xFFFFFF)
draw("../assets/icon.png", back: rgb(0xFAF8F4), bar: rgb(0x1C1C1E), mark: rgb(0xC9C5BD), focal: rgb(0xFF3B30))
draw("../assets/icon-dark.png", back: rgb(0x161618), bar: rgb(0xF2F2F7), mark: rgb(0x55555A), focal: rgb(0xFF453A))
draw("../assets/icon-mono.png", back: nil, bar: white.copy(alpha: 0.6)!, mark: white.copy(alpha: 0.3)!, focal: white)
