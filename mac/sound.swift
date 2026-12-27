// The speakers and headphones of this Mac, for trying what the app does when they change.
//   list                    what there is, with a star at the one that's used
//   use NAME                sound comes out there from now on
//   make NAME RATE          a made-up one, on top of the first that's there
//   drop NAME               takes it away again, like headphones going back in their case
//   who PID                 where that app's sound comes out right now
import CoreAudio
import Foundation

let system = AudioObjectID(kAudioObjectSystemObject)

func about(_ what: AudioObjectPropertySelector, _ scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress(mSelector: what, mScope: scope, mElement: kAudioObjectPropertyElementMain)
}

func one<T>(_ id: AudioObjectID, _ what: AudioObjectPropertySelector, _ none: T) -> T {
    var a = about(what), out = none, size = UInt32(MemoryLayout<T>.size)
    return withUnsafeMutablePointer(to: &out) { AudioObjectGetPropertyData(id, &a, 0, nil, &size, $0) } == noErr ? out : none
}

func many(_ id: AudioObjectID, _ what: AudioObjectPropertySelector, _ scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal) -> [AudioObjectID] {
    var a = about(what, scope), size: UInt32 = 0
    guard AudioObjectGetPropertyDataSize(id, &a, 0, nil, &size) == noErr, size > 0 else { return [] }
    var out = [AudioObjectID](repeating: 0, count: Int(size) / MemoryLayout<AudioObjectID>.size)
    guard AudioObjectGetPropertyData(id, &a, 0, nil, &size, &out) == noErr else { return [] }
    return out
}

func text(_ id: AudioObjectID, _ what: AudioObjectPropertySelector) -> String {
    var a = about(what), size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
    var out: Unmanaged<CFString>? = nil
    guard AudioObjectGetPropertyData(id, &a, 0, nil, &size, &out) == noErr, let out else { return "?" }
    return out.takeRetainedValue() as String
}

func name(_ id: AudioObjectID) -> String { text(id, kAudioObjectPropertyName) }

func outputs() -> [AudioObjectID] {
    many(system, kAudioHardwarePropertyDevices).filter { !many($0, kAudioDevicePropertyStreams, kAudioObjectPropertyScopeOutput).isEmpty }
}

func find(_ n: String) -> AudioObjectID {
    guard let id = outputs().first(where: { name($0) == n }) else {
        print("no \(n)")
        exit(1)
    }
    return id
}

func check(_ what: String, _ status: OSStatus) {
    print(status == noErr ? what : "\(what): FAILED \(status)")
}

let a = Array(CommandLine.arguments.dropFirst())
switch a[0] {
case "list":
    let now: AudioObjectID = one(system, kAudioHardwarePropertyDefaultOutputDevice, 0)
    for d in outputs() {
        let range = one(d, kAudioDevicePropertyBufferFrameSizeRange, AudioValueRange())
        let rate: Double = one(d, kAudioDevicePropertyNominalSampleRate, 0)
        print(d == now ? "*" : " ", name(d), "- \(rate) Hz, buffers of \(range.mMinimum) to \(range.mMaximum)")
    }
case "use":
    var id = find(a[1]), at = about(kAudioHardwarePropertyDefaultOutputDevice)
    check("sound goes to \(a[1])", AudioObjectSetPropertyData(system, &at, 0, nil, 4, &id))
case "make":
    let on = text(outputs()[0], kAudioDevicePropertyDeviceUID)
    let how: [String: Any] = [
        kAudioAggregateDeviceNameKey: a[1], kAudioAggregateDeviceUIDKey: "test.\(a[1])",
        kAudioAggregateDeviceSubDeviceListKey: [[kAudioSubDeviceUIDKey: on]], kAudioAggregateDeviceMainSubDeviceKey: on,
    ]
    var id: AudioObjectID = 0
    check("made \(a[1])", AudioHardwareCreateAggregateDevice(how as CFDictionary, &id))
    usleep(500_000)
    if a.count > 2 {
        var rate = Double(a[2])!, at = about(kAudioDevicePropertyNominalSampleRate)
        check("at \(a[2]) Hz", AudioObjectSetPropertyData(id, &at, 0, nil, 8, &rate))
    }
case "drop":
    check("\(a[1]) is gone", AudioHardwareDestroyAggregateDevice(find(a[1])))
case "who":
    var pid = pid_t(a[1])!, app: AudioObjectID = 0, size: UInt32 = 4, at = about(kAudioHardwarePropertyTranslatePIDToProcessObject)
    AudioObjectGetPropertyData(system, &at, UInt32(MemoryLayout<pid_t>.size), &pid, &size, &app)
    let on: UInt32 = one(app, kAudioProcessPropertyIsRunningOutput, 0)
    print("    the app \(on == 0 ? "is SILENT" : "plays") on:", many(app, kAudioProcessPropertyDevices, kAudioObjectPropertyScopeOutput).map(name))
default: print("what?")
}
