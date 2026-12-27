// A hand for trying the app: it moves the mouse and presses keys.
// Places are in points from the panel's top left corner ("p"), the notch's middle ("n"), or the
// screen's corner.
import AppKit

func windows() -> [(String, CGRect, Int)] {
    let all = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
    return all.filter { ($0[kCGWindowOwnerName as String] as? String) == "SideTune" }.map {
        let r = CGRect(dictionaryRepresentation: $0[kCGWindowBounds as String] as! CFDictionary)!
        return ("layer \($0[kCGWindowLayer as String]!) alpha \($0[kCGWindowAlpha as String]!)", r, $0[kCGWindowLayer as String] as! Int)
    }
}

// The one in the menu bar, on Macs where it's ours. (The notch lies on the menu bar too.)
func isIcon(_ r: CGRect) -> Bool { r.width < 60 && r.minY < 5 }

func place(_ from: String, _ x: Double, _ y: Double) -> CGPoint {
    let panel = windows().first { $0.2 == 3 && $0.1.width == 300 && $0.1.height == 430 }?.1
    let notch = windows().first { ($0.2 == 25 && !isIcon($0.1)) || ($0.2 == 3 && $0.1 != panel) }?.1
    if (from == "p" && panel == nil) || (from == "n" && notch == nil) { print("NOT THERE:", from) }
    switch from {
    case "p": return CGPoint(x: (panel?.minX ?? 0) + x, y: (panel?.minY ?? 0) + y)
    case "n": return CGPoint(x: (notch?.midX ?? 0) + x, y: (notch?.midY ?? 0) + y)
    default: return CGPoint(x: x, y: y)
    }
}

func mouse(_ kind: CGEventType, _ at: CGPoint, _ button: CGMouseButton = .left, count: Int64 = 1) {
    let e = CGEvent(mouseEventSource: nil, mouseType: kind, mouseCursorPosition: at, mouseButton: button)!
    e.setIntegerValueField(.mouseEventClickState, value: count)
    // (Or it's as if the last shortcut's keys were still held.)
    e.flags = []
    e.post(tap: .cghidEventTap)
    usleep(30_000)
}

func here() -> CGPoint { CGEvent(source: nil)!.location }

func glide(_ to: CGPoint, _ kind: CGEventType = .mouseMoved) {
    let from = here()
    for i in 1...10 {
        let t = Double(i) / 10
        mouse(kind, CGPoint(x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t))
    }
}

let a = Array(CommandLine.arguments.dropFirst())
let at = a.count >= 4 ? place(a[1], Double(a[2])!, Double(a[3])!) : here()
switch a[0] {
case "windows":
    for w in windows() { print(w.0, w.1) }
    for s in NSScreen.screens { print("screen", s.frame, "free", s.visibleFrame, "x\(s.backingScaleFactor)") }
    print("mouse", here(), "may post:", CGPreflightPostEventAccess())
case "move": glide(at)
case "click", "rclick":
    glide(at)
    let right = a[0] == "rclick"
    mouse(right ? .rightMouseDown : .leftMouseDown, at, right ? .right : .left)
    mouse(right ? .rightMouseUp : .leftMouseUp, at, right ? .right : .left)
case "drag":
    // From where the mouse is.
    mouse(.leftMouseDown, here())
    glide(at, .leftMouseDragged)
    mouse(.leftMouseUp, at)
case "icon":
    // The one in the menu bar. (With anything after it, the right button.)
    // From macOS 26 on they're all the system's own windows, and the newest is the one furthest left.
    var r: CGRect? = nil
    for w in windows() where w.2 == 25 && isIcon(w.1) { r = w.1 }
    if r == nil {
        let all = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
        for w in all {
            let layer = w[kCGWindowLayer as String] as? Int ?? 0
            if layer != 25 { continue }
            let b = CGRect(dictionaryRepresentation: w[kCGWindowBounds as String] as! CFDictionary)!
            let left = r?.minX ?? CGFloat.infinity
            if b.width < 60 && b.minY < 5 && b.minX < left { r = b }
        }
    }
    guard let found = r else {
        print("no icon")
        exit(1)
    }
    let at = CGPoint(x: found.midX, y: found.midY)
    glide(at)
    let right = a.count > 1
    mouse(right ? .rightMouseDown : .leftMouseDown, at, right ? .right : .left)
    mouse(right ? .rightMouseUp : .leftMouseUp, at, right ? .right : .left)
case "bar":
    for w in CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? [] where (w["kCGWindowLayer"] as! Int) >= 0 {
        print(w["kCGWindowLayer"]!, w["kCGWindowOwnerName"] ?? "?", CGRect(dictionaryRepresentation: w["kCGWindowBounds"] as! CFDictionary)!)
    }
case "behind", "full":
    // Another app, for so many seconds: something bright and colourful, perhaps as a full screen.
    let app = NSApplication.shared
    app.setActivationPolicy(.regular)
    let w = NSWindow(contentRect: NSScreen.main!.visibleFrame, styleMask: [.titled, .resizable], backing: .buffered, defer: false)
    w.title = "Something else"
    w.collectionBehavior = .fullScreenPrimary
    let rows = NSStackView()
    rows.orientation = .vertical
    rows.spacing = 0
    rows.distribution = .fillEqually
    for color in [NSColor.white, .systemOrange, .white, .systemTeal, .black, .systemGreen, .white] {
        let v = NSView()
        v.wantsLayer = true
        v.layer!.backgroundColor = color.cgColor
        rows.addArrangedSubview(v)
        v.widthAnchor.constraint(equalTo: rows.widthAnchor).isActive = true
    }
    w.contentView = rows
    w.setFrame(NSScreen.main!.visibleFrame, display: true)
    w.makeKeyAndOrderFront(nil)
    app.activate(ignoringOtherApps: true)
    if a[0] == "full" { DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { w.toggleFullScreen(nil) } }
    DispatchQueue.main.asyncAfter(deadline: .now() + Double(a[1])!) { exit(0) }
    app.run()
case "scroll":
    CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: Int32(a[1])!, wheel2: 0, wheel3: 0)!.post(tap: .cghidEventTap)
case "flick":
    // Two fingers on a trackpad, down a list and up again.
    for by in [-1, 1] {
        for i in 0..<70 {
            CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: Int32(by * (4 + i % 9)), wheel2: 0, wheel3: 0)!.post(tap: .cghidEventTap)
            usleep(8_000)
        }
        print("flick \(Int(Date().timeIntervalSince1970 * 1e6)) 0")
        usleep(700_000)
    }
case "type":
    for c in a[1].utf16 {
        for down in [true, false] {
            let e = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: down)!
            var c = c
            e.flags = []
            e.keyboardSetUnicodeString(stringLength: 1, unicodeString: &c)
            e.post(tap: .cghidEventTap)
            usleep(12_000)
        }
    }
case "key":
    for down in [true, false] {
        let e = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(a[1])!, keyDown: down)!
        e.flags = a.count > 2 ? (a[2] == "ca" ? [.maskControl, .maskAlternate] : .maskCommand) : []
        // As the arrows of a real keyboard have it.
        if (123...126).contains(Int(a[1])!) { e.flags.formUnion([.maskSecondaryFn, .maskNumericPad]) }
        e.post(tap: .cghidEventTap)
        usleep(20_000)
    }
default: print("what?")
}
