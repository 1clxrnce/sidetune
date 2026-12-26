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

func place(_ from: String, _ x: Double, _ y: Double) -> CGPoint {
    let ours = windows().filter { $0.2 == 3 }.map { $0.1 }
    let panel = ours.first { $0.width == 300 && $0.height == 430 }
    let notch = ours.first { $0.width != 300 || $0.height != 430 }
    switch from {
    case "p": return CGPoint(x: (panel?.minX ?? 0) + x, y: (panel?.minY ?? 0) + y)
    case "n": return CGPoint(x: (notch?.midX ?? 0) + x, y: (notch?.midY ?? 0) + y)
    default: return CGPoint(x: x, y: y)
    }
}

func mouse(_ kind: CGEventType, _ at: CGPoint, _ button: CGMouseButton = .left, count: Int64 = 1) {
    let e = CGEvent(mouseEventSource: nil, mouseType: kind, mouseCursorPosition: at, mouseButton: button)!
    e.setIntegerValueField(.mouseEventClickState, value: count)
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
case "scroll":
    CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: Int32(a[1])!, wheel2: 0, wheel3: 0)!.post(tap: .cghidEventTap)
case "type":
    for c in a[1].utf16 {
        for down in [true, false] {
            let e = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: down)!
            var c = c
            e.keyboardSetUnicodeString(stringLength: 1, unicodeString: &c)
            e.post(tap: .cghidEventTap)
            usleep(12_000)
        }
    }
case "key":
    for down in [true, false] {
        let e = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(a[1])!, keyDown: down)!
        e.flags = a.count > 2 ? (a[2] == "ca" ? [.maskControl, .maskAlternate] : .maskCommand) : []
        e.post(tap: .cghidEventTap)
        usleep(20_000)
    }
case "sharp":
    // A screen with two pixels for each point, if there is one.
    let id = CGMainDisplayID()
    let all = CGDisplayCopyAllDisplayModes(id, [kCGDisplayShowDuplicateLowResolutionModes: true] as CFDictionary) as! [CGDisplayMode]
    let fit = all.filter { $0.pixelWidth == 2 * $0.width && $0.width >= 900 }.min { $0.width < $1.width }
    print(all.count, "modes;", fit.map { "\($0.width) x \($0.height)" } ?? "none is sharp")
    if let fit { print(CGDisplaySetDisplayMode(id, fit, nil).rawValue) }
    sleep(3)
default: print("what?")
}
