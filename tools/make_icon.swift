// ScriptMap v3.0.6 専用アプリアイコン生成スクリプト
// 案A：ダークスレート × 音声波形から分岐するマインドマップ（macOS 純正 squircle 規格準拠）
// 使い方: swift tools/make_icon.swift [<出力フォルダ: src-tauri/icons>]
import AppKit
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let args = CommandLine.arguments
let outDirPath = args.count > 1 ? args[1] : "src-tauri/icons"

let iconsetSizes: [(name: String, px: Int, simplified: Bool)] = [
    ("icon_16x16", 16, true),
    ("icon_16x16@2x", 32, false),
    ("icon_32x32", 32, true),
    ("icon_32x32@2x", 64, false),
    ("icon_128x128", 128, false),
    ("icon_128x128@2x", 256, false),
    ("icon_256x256", 256, false),
    ("icon_256x256@2x", 512, false),
    ("icon_512x512", 512, false),
    ("icon_512x512@2x", 1024, false),
]

/// Apple macOS 純正アイコン形状（連続曲率スクワークル：超楕円 n = 5、824×824 で rx ≈ 184px 相当）
func superellipsePath(in rect: CGRect, n: CGFloat = 5.0) -> CGPath {
    let path = CGMutablePath()
    let a = rect.width / 2.0
    let b = rect.height / 2.0
    let cx = rect.midX
    let cy = rect.midY
    let steps = 720
    for i in 0...steps {
        let t = CGFloat(i) / CGFloat(steps) * 2.0 * .pi
        let c = cos(t)
        let s = sin(t)
        let x = cx + a * copysign(pow(abs(c), 2.0 / n), c)
        let y = cy + b * copysign(pow(abs(s), 2.0 / n), s)
        if i == 0 {
            path.move(to: CGPoint(x: x, y: y))
        } else {
            path.addLine(to: CGPoint(x: x, y: y))
        }
    }
    path.closeSubpath()
    return path
}

func srgbColor(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat, _ a: CGFloat = 1.0) -> CGColor {
    let cs = CGColorSpace(name: CGColorSpace.sRGB)!
    return CGColor(colorSpace: cs, components: [r / 255.0, g / 255.0, b / 255.0, a])!
}

func hexColor(_ hex: UInt32, _ alpha: CGFloat = 1.0) -> CGColor {
    let r = CGFloat((hex >> 16) & 0xFF)
    let g = CGFloat((hex >> 8) & 0xFF)
    let b = CGFloat(hex & 0xFF)
    return srgbColor(r, g, b, alpha)
}

func renderIcon(px: Int, simplified: Bool) -> CGImage {
    let cs = CGColorSpace(name: CGColorSpace.sRGB)!
    let ctx = CGContext(
        data: nil,
        width: px,
        height: px,
        bitsPerComponent: 8,
        bytesPerRow: 0,
        space: cs,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    )!

    ctx.interpolationQuality = .high
    ctx.setAllowsAntialiasing(true)
    ctx.setShouldAntialias(true)

    let s = CGFloat(px) / 1024.0
    ctx.scaleBy(x: s, y: s)
    // 左上原点（1024×1024）へ座標系を反転
    ctx.translateBy(x: 0, y: 1024.0)
    ctx.scaleBy(x: 1.0, y: -1.0)

    let squircleRect = CGRect(x: 100, y: 100, width: 824, height: 824)
    let squircle = superellipsePath(in: squircleRect, n: 5.0)

    // 1) 座布団本体のドロップシャドウ付きベース描画
    ctx.saveGState()
    ctx.setShadow(
        offset: CGSize(width: 0, height: -14 * s),
        blur: 30 * s,
        color: srgbColor(0, 0, 0, 0.36)
    )
    ctx.addPath(squircle)
    ctx.setFillColor(hexColor(0x14161C))
    ctx.fillPath()
    ctx.restoreGState()

    // 2) ダークスレート・グラデーション（左上 #262A34 → 右下 #14161C）
    ctx.saveGState()
    ctx.addPath(squircle)
    ctx.clip()
    let bgColors = [hexColor(0x262A34), hexColor(0x14161C)] as CFArray
    let bgGrad = CGGradient(colorsSpace: cs, colors: bgColors, locations: [0.0, 1.0])!
    ctx.drawLinearGradient(
        bgGrad,
        start: CGPoint(x: 120, y: 120),
        end: CGPoint(x: 904, y: 904),
        options: [.drawsBeforeStartLocation, .drawsAfterEndLocation]
    )

    // 内周に控えめな 1.5px 相当のエッジ（#3A404E：1024px キャンバス上で 3px = 512pt 基準 1.5pt）
    let innerEdgeRect = squircleRect.insetBy(dx: 1.5, dy: 1.5)
    let innerSquircle = superellipsePath(in: innerEdgeRect, n: 5.0)
    ctx.addPath(innerSquircle)
    ctx.setStrokeColor(hexColor(0x3A404E, 0.92))
    ctx.setLineWidth(simplified ? 10.0 : 3.0)
    ctx.strokePath()
    ctx.restoreGState()

    // カラーパレット（案A 仕様通り）
    let waveLeftColor   = hexColor(0x6EA8FE) // 短め波形バー
    let waveMidColor    = hexColor(0x9EC5FE) // 長め波形バー＆上ノード枠
    let waveRightColor  = hexColor(0xF4F6FA) // 中程度波形バー＆中央分岐線
    let branchSubColor  = hexColor(0x9AA3B5) // 上下分岐線＆下ノード枠
    let nodeDarkFill    = hexColor(0x2F3542) // 上下ノード塗り
    let nodeAccentFill  = hexColor(0x3B82F6) // 中央ノード塗り

    // レイアウトパラメータ（1024×1024 座標系）
    let barWidth: CGFloat = simplified ? 64.0 : 48.0
    let barRadius: CGFloat = barWidth / 2.0
    let barSpecs: [(cx: CGFloat, h: CGFloat, color: CGColor)] = simplified
        ? [
            (250, 210, waveLeftColor),
            (334, 376, waveMidColor),
            (418, 274, waveRightColor),
          ]
        : [
            (248, 184, waveLeftColor),
            (324, 336, waveMidColor),
            (400, 240, waveRightColor),
          ]

    let branchStartX: CGFloat = simplified ? 430.0 : 416.0
    let nodeLeftX: CGFloat = simplified ? 574.0 : 588.0
    let nodeWidth: CGFloat = simplified ? 234.0 : 212.0
    let nodeHeight: CGFloat = simplified ? 120.0 : 102.0
    let nodeRadius: CGFloat = simplified ? 34.0 : 28.0
    let nodeCentersY: [CGFloat] = simplified ? [304.0, 512.0, 720.0] : [318.0, 512.0, 706.0]
    let branchWidthSub: CGFloat = simplified ? 34.0 : 22.0
    let branchWidthCenter: CGFloat = simplified ? 36.0 : 24.0
    let ctrl1X: CGFloat = simplified ? 506.0 : 508.0
    let ctrl2X: CGFloat = simplified ? 500.0 : 504.0

    // 3) 中央分岐線（上下 #9AA3B5 → 中央 #F4F6FA の順に描画し、丸端キャップで美しく接合）
    ctx.saveGState()
    ctx.setLineCap(.round)
    ctx.setLineJoin(.round)

    // 上・下のロジック分岐曲線
    for cy in [nodeCentersY[0], nodeCentersY[2]] {
        ctx.beginPath()
        ctx.move(to: CGPoint(x: branchStartX, y: 512.0))
        ctx.addCurve(
            to: CGPoint(x: nodeLeftX + 12.0, y: cy),
            control1: CGPoint(x: ctrl1X, y: 512.0),
            control2: CGPoint(x: ctrl2X, y: cy)
        )
        ctx.setStrokeColor(branchSubColor)
        ctx.setLineWidth(branchWidthSub)
        ctx.strokePath()
    }

    // 中央のメイン分岐線（#F4F6FA）
    ctx.beginPath()
    ctx.move(to: CGPoint(x: branchStartX, y: 512.0))
    ctx.addLine(to: CGPoint(x: nodeLeftX + 12.0, y: 512.0))
    ctx.setStrokeColor(waveRightColor)
    ctx.setLineWidth(branchWidthCenter)
    ctx.strokePath()
    ctx.restoreGState()

    // 4) 左側モチーフ：3本の縦カプセル波形バー
    for spec in barSpecs {
        let barRect = CGRect(
            x: spec.cx - barWidth / 2.0,
            y: 512.0 - spec.h / 2.0,
            width: barWidth,
            height: spec.h
        )
        let barPath = CGPath(roundedRect: barRect, cornerWidth: barRadius, cornerHeight: barRadius, transform: nil)
        ctx.saveGState()
        if !simplified {
            ctx.setShadow(offset: CGSize(width: 0, height: -4 * s), blur: 10 * s, color: srgbColor(0, 0, 0, 0.25))
        }
        ctx.addPath(barPath)
        ctx.setFillColor(spec.color)
        ctx.fillPath()
        ctx.restoreGState()
    }

    // 5) 右側モチーフ：3つの端正な角丸マインドマップノード
    let nodeStrokeWidth: CGFloat = simplified ? 20.0 : 13.0
    for (idx, cy) in nodeCentersY.enumerated() {
        let rect = CGRect(
            x: nodeLeftX,
            y: cy - nodeHeight / 2.0,
            width: nodeWidth,
            height: nodeHeight
        )
        let fillPath = CGPath(roundedRect: rect, cornerWidth: nodeRadius, cornerHeight: nodeRadius, transform: nil)

        ctx.saveGState()
        if !simplified {
            ctx.setShadow(offset: CGSize(width: 0, height: -5 * s), blur: 14 * s, color: srgbColor(0, 0, 0, 0.30))
        }
        ctx.addPath(fillPath)
        if idx == 1 {
            // 中央ノード：アクセントブルー塗り #3B82F6
            ctx.setFillColor(nodeAccentFill)
            ctx.fillPath()
            ctx.restoreGState()
        } else {
            // 上下ノード：ダーク塗り #2F3542 ＋ ライトブルー枠 #9EC5FE / スレート枠 #9AA3B5
            ctx.setFillColor(nodeDarkFill)
            ctx.fillPath()
            ctx.restoreGState()

            ctx.saveGState()
            let insetRect = rect.insetBy(dx: nodeStrokeWidth / 2.0, dy: nodeStrokeWidth / 2.0)
            let insetRadius = max(8.0, nodeRadius - nodeStrokeWidth / 2.0)
            let strokePath = CGPath(
                roundedRect: insetRect,
                cornerWidth: insetRadius,
                cornerHeight: insetRadius,
                transform: nil
            )
            ctx.addPath(strokePath)
            ctx.setStrokeColor(idx == 0 ? waveMidColor : branchSubColor)
            ctx.setLineWidth(nodeStrokeWidth)
            ctx.strokePath()
            ctx.restoreGState()
        }
    }

    return ctx.makeImage()!
}

func pngData(from image: CGImage) throws -> Data {
    let data = NSMutableData()
    guard let dest = CGImageDestinationCreateWithData(data as CFMutableData, UTType.png.identifier as CFString, 1, nil) else {
        throw NSError(domain: "MakeIcon", code: 1, userInfo: [NSLocalizedDescriptionKey: "PNG エンコーダを作成できません"])
    }
    CGImageDestinationAddImage(dest, image, nil)
    guard CGImageDestinationFinalize(dest) else {
        throw NSError(domain: "MakeIcon", code: 2, userInfo: [NSLocalizedDescriptionKey: "PNG データの書き出しに失敗しました"])
    }
    return data as Data
}

func savePNG(_ image: CGImage, to url: URL) throws {
    let data = try pngData(from: image)
    try data.write(to: url, options: .atomic)
}

/// Windows マルチサイズ ICO（16/32/48/64/128/256 px PNG 内包 ICO）を生成
func saveICO(_ entries: [(px: Int, png: Data)], to url: URL) throws {
    var out = Data()
    func appendLE16(_ v: UInt16) {
        var le = v.littleEndian
        withUnsafeBytes(of: &le) { out.append(contentsOf: $0) }
    }
    func appendLE32(_ v: UInt32) {
        var le = v.littleEndian
        withUnsafeBytes(of: &le) { out.append(contentsOf: $0) }
    }

    // ICONDIR ヘッダ (6 bytes)
    appendLE16(0) // reserved
    appendLE16(1) // type = 1 (ICO)
    appendLE16(UInt16(entries.count))

    // ICONDIRENTRY (16 bytes × N)
    var offset = UInt32(6 + entries.count * 16)
    for entry in entries {
        let dim: UInt8 = entry.px >= 256 ? 0 : UInt8(entry.px)
        out.append(dim) // width
        out.append(dim) // height
        out.append(0)   // colorCount
        out.append(0)   // reserved
        appendLE16(1)   // planes
        appendLE16(32)  // bitCount
        appendLE32(UInt32(entry.png.count))
        appendLE32(offset)
        offset += UInt32(entry.png.count)
    }

    for entry in entries {
        out.append(entry.png)
    }

    try out.write(to: url, options: .atomic)
}

do {
    let fm = FileManager.default
    let outDir = URL(fileURLWithPath: outDirPath, isDirectory: true)
    try fm.createDirectory(at: outDir, withIntermediateDirectories: true)

    let iconsetDir = outDir.appendingPathComponent("AppIcon.iconset", isDirectory: true)
    if fm.fileExists(atPath: iconsetDir.path) {
        try fm.removeItem(at: iconsetDir)
    }
    try fm.createDirectory(at: iconsetDir, withIntermediateDirectories: true)

    var cacheByPx: [Int: CGImage] = [:]
    for spec in iconsetSizes {
        let img = renderIcon(px: spec.px, simplified: spec.simplified)
        let pngURL = iconsetDir.appendingPathComponent("\(spec.name).png")
        try savePNG(img, to: pngURL)
        // 標準解像度版を優先キャッシュ（32px のみ simplified ではなく非 simplified が先に来る）
        if cacheByPx[spec.px] == nil || !spec.simplified {
            cacheByPx[spec.px] = img
        }
    }

    // Tauri 規定 PNG 群を書き出し
    if let img1024 = cacheByPx[1024] {
        try savePNG(img1024, to: outDir.appendingPathComponent("icon.png"))
    }
    if let img256 = cacheByPx[256] {
        try savePNG(img256, to: outDir.appendingPathComponent("128x128@2x.png"))
    }
    if let img128 = cacheByPx[128] {
        try savePNG(img128, to: outDir.appendingPathComponent("128x128.png"))
    }
    if let img32 = cacheByPx[32] {
        try savePNG(img32, to: outDir.appendingPathComponent("32x32.png"))
    }

    // macOS icon.icns 生成
    let icnsURL = outDir.appendingPathComponent("icon.icns")
    let proc = Process()
    proc.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
    proc.arguments = ["-c", "icns", iconsetDir.path, "-o", icnsURL.path]
    try proc.run()
    proc.waitUntilExit()
    guard proc.terminationStatus == 0 else {
        throw NSError(domain: "MakeIcon", code: 3, userInfo: [NSLocalizedDescriptionKey: "iconutil が終了コード \(proc.terminationStatus) で失敗しました"])
    }

    // Windows マルチサイズ icon.ico 生成（16, 32, 48, 64, 128, 256）
    let icoSizes: [(px: Int, simplified: Bool)] = [
        (16, true),
        (32, false),
        (48, false),
        (64, false),
        (128, false),
        (256, false),
    ]
    var icoEntries: [(px: Int, png: Data)] = []
    for s in icoSizes {
        let img = cacheByPx[s.px] ?? renderIcon(px: s.px, simplified: s.simplified)
        icoEntries.append((s.px, try pngData(from: img)))
    }
    try saveICO(icoEntries, to: outDir.appendingPathComponent("icon.ico"))

    // 一時 iconset はクリーンアップ
    try? fm.removeItem(at: iconsetDir)
    print("アプリアイコン一式を生成しました: \(outDir.path)")
} catch {
    fputs("アイコン生成エラー: \(error.localizedDescription)\n", stderr)
    exit(1)
}
