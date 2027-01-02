// The hands and eyes of scripts/macos/check-app.sh: reads the window of a program from a picture of
// it, clicks on words and types, as a person would. For development builds on a test Mac.
//
//   hand <pid|screen> shot <file.png>
//   hand <pid|screen> read
//   hand <pid|screen> wait  <seconds> <words>
//   hand <pid|screen> click <seconds> <words>
//   hand <pid|screen> tap <across> <down>       in hundredths of the window, for a button without words
//   hand <pid|screen> at <x> <y>               a place as "read" gives it
//   hand <pid|screen> hold <x> <y>             the same, with a finger that stays down for a while
//   hand <pid|screen> drag <from> <to>         a finger that moves up or down, in hundredths of the window
//   hand <pid> type <text>
//   hand <pid> return
//   hand <pid> turn <left|right>               the simulated iPhone
//   hand <pid> size <width> <height>            of the window, in points
//   hand screen larger                          at least 1440 x 900, if this screen can; says its size
//   hand <pid> picture <file.png> <width> <height>
//       the window in the middle of a plain picture of this size, as the store wants it
//
// <pid>:<words> is the window of that program with these words in its title.
import AppKit
import Vision

func fail(_ why: String) -> Never {
  FileHandle.standardError.write((why + "\n").data(using: .utf8)!)
  exit(1)
}

let args = CommandLine.arguments
guard args.count >= 3 else { fail("usage: hand <pid|screen> <what> ...") }
let whose = args[1].split(separator: ":", maxSplits: 1).map(String.init)
let pid = Int32(whose[0])
let what = args[2]

/// Number and place (in points, from the top left) of the largest window.
func window() -> (id: Int, frame: CGRect)? {
  guard let pid else { return (0, CGDisplayBounds(CGMainDisplayID())) }
  let all = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
  return all.compactMap { info -> (id: Int, frame: CGRect)? in
    guard info[kCGWindowOwnerPID as String] as? Int32 == pid,
      whose.count < 2 || (info[kCGWindowName as String] as? String ?? "").contains(whose[1]),
      let id = info[kCGWindowNumber as String] as? Int,
      let bounds = info[kCGWindowBounds as String] as? [String: Any],
      let frame = CGRect(dictionaryRepresentation: bounds as CFDictionary)
    else { return nil }
    return (id, frame)
  }.max { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }
}

func screencapture(_ how: [String], _ file: String) -> Bool {
  let run = Process()
  run.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
  run.arguments = ["-x"] + how + [file]
  try? run.run()
  run.waitUntilExit()
  return run.terminationStatus == 0
}

/// macOS sometimes gives no picture of a window ("could not create image from window"): then the
/// same place on the screen is taken.
func shot(_ file: String, _ id: Int, _ frame: CGRect) -> Bool {
  if id == 0 { return screencapture([], file) }
  let place = [frame.minX, frame.minY, frame.width, frame.height].map { String(Int($0)) }
  return screencapture(["-o", "-l\(id)"], file)
    || screencapture(["-R" + place.joined(separator: ",")], file)
}

/// Every line of text in the window, with its middle on the screen.
func read() -> [(text: String, at: CGPoint)] {
  let file = NSTemporaryDirectory() + "hand-\(getpid()).png"
  defer { try? FileManager.default.removeItem(atPath: file) }
  guard let (id, frame) = window(), shot(file, id, frame),
    let picture = NSImage(contentsOfFile: file)?.cgImage(forProposedRect: nil, context: nil, hints: nil)
  else { return [] }
  // White words on a blue button are often missed, but not in the negative of the picture.
  let whole = CIImage(cgImage: picture)
  let negative = CIContext().createCGImage(whole.applyingFilter("CIColorInvert"), from: whole.extent)
  var lines: [(text: String, at: CGPoint)] = []
  for one in [picture, negative].compactMap({ $0 }) {
    let ask = VNRecognizeTextRequest()
    ask.recognitionLevel = .accurate
    ask.usesLanguageCorrection = false
    try? VNImageRequestHandler(cgImage: one).perform([ask])
    for line in ask.results ?? [] {
      guard let text = line.topCandidates(1).first?.string else { continue }
      let box = line.boundingBox
      let at = CGPoint(x: frame.minX + box.midX * frame.width, y: frame.minY + (1 - box.midY) * frame.height)
      if !lines.contains(where: { $0.text == text && abs($0.at.x - at.x) < 9 && abs($0.at.y - at.y) < 9 }) {
        lines.append((text, at))
      }
    }
  }
  return lines
}

/// A whole line comes before a part of one.
func find(_ words: String, _ seconds: Double) -> CGPoint? {
  let end = Date().addingTimeInterval(seconds)
  let wanted = words.lowercased()
  repeat {
    let lines = read()
    if let line = lines.first(where: { $0.text.lowercased() == wanted })
      ?? lines.first(where: { $0.text.lowercased().contains(wanted) }) {
      return line.at
    }
    usleep(300_000)
  } while Date() < end
  return nil
}

/// macOS leaves it to the program in front whether another one may come before it, so this asks the
/// way that screen readers do.
func toFront() {
  guard let pid else { return }
  let app = AXUIElementCreateApplication(pid)
  for _ in 1...10 where NSWorkspace.shared.frontmostApplication?.processIdentifier != pid {
    AXUIElementSetAttributeValue(app, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
    NSRunningApplication(processIdentifier: pid)?.activate()
    RunLoop.current.run(until: Date().addingTimeInterval(0.4))
  }
  if NSWorkspace.shared.frontmostApplication?.processIdentifier != pid {
    print("not in front: \(pid), but \(NSWorkspace.shared.frontmostApplication?.localizedName ?? "nothing")")
  }
}

/// Without transparency: the store refuses it.
func picture(_ file: String, _ width: Int, _ height: Int) -> Bool {
  let raw = NSTemporaryDirectory() + "hand-\(getpid()).png"
  defer { try? FileManager.default.removeItem(atPath: raw) }
  guard let (id, frame) = window(), shot(raw, id, frame),
    let seen = NSImage(contentsOfFile: raw)?.cgImage(forProposedRect: nil, context: nil, hints: nil)
  else { return false }
  // Two on a screen with fine dots.
  let dots = CGFloat(seen.width) / frame.width
  let whole = CGRect(x: 0, y: 0, width: CGFloat(width) * dots, height: CGFloat(height) * dots)
  guard let paper = CGContext(data: nil, width: Int(whole.width), height: Int(whole.height), bitsPerComponent: 8,
    bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
  else { return false }
  paper.setFillColor(CGColor(srgbRed: 0.60, green: 0.73, blue: 0.90, alpha: 1))
  paper.fill(whole)
  let place = CGRect(x: ((whole.width - CGFloat(seen.width)) / 2).rounded(),
    y: ((whole.height - CGFloat(seen.height)) / 2).rounded(), width: CGFloat(seen.width), height: CGFloat(seen.height))
  paper.setShadow(offset: CGSize(width: 0, height: -8 * dots), blur: 24 * dots, color: CGColor(gray: 0, alpha: 0.35))
  paper.draw(seen, in: place)
  guard let done = paper.makeImage(),
    let png = NSBitmapImageRep(cgImage: done).representation(using: .png, properties: [:])
  else { return false }
  return (try? png.write(to: URL(fileURLWithPath: file))) != nil
}

func larger() {
  let screen = CGMainDisplayID()
  let all = CGDisplayCopyAllDisplayModes(screen, [kCGDisplayShowDuplicateLowResolutionModes: true] as CFDictionary) as? [CGDisplayMode] ?? []
  // Fine dots first, then the smallest that is large enough.
  let fit = all.filter { $0.width >= 1440 && $0.height >= 900 }
    .min { ($0.width == $0.pixelWidth ? 1 : 0, $0.width) < ($1.width == $1.pixelWidth ? 1 : 0, $1.width) }
  var change: CGDisplayConfigRef?
  if let fit, CGBeginDisplayConfiguration(&change) == .success {
    CGConfigureDisplayWithDisplayMode(change, screen, fit, nil)
    CGCompleteDisplayConfiguration(change, .forSession)
    sleep(3)
  }
}

func click(_ at: CGPoint) {
  for kind in [CGEventType.mouseMoved, .leftMouseDown, .leftMouseUp] {
    CGEvent(mouseEventSource: nil, mouseType: kind, mouseCursorPosition: at, mouseButton: .left)?
      .post(tap: .cghidEventTap)
    usleep(80_000)
  }
}

/// The simulated iPhone sees which key goes down, not the letter that belongs to it.
let keys: [Character: CGKeyCode] = [
  "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9, "b": 11, "q": 12,
  "w": 13, "e": 14, "r": 15, "y": 16, "t": 17, "1": 18, "2": 19, "3": 20, "4": 21, "6": 22, "5": 23,
  "=": 24, "9": 25, "7": 26, "-": 27, "8": 28, "0": 29, "o": 31, "u": 32, "i": 34, "p": 35, "l": 37,
  "j": 38, "k": 40, ",": 43, "/": 44, "n": 45, "m": 46, ".": 47, " ": 49,
]
let shifted: [Character: Character] = ["_": "-", "?": "/", ":": ";", "!": "1", "#": "3", "&": "7", "+": "="]

func type(_ letter: Character) {
  let small = shifted[letter] ?? Character(letter.lowercased())
  press(small == ";" ? 41 : keys[small] ?? 0, String(letter), shift: small != letter)
}

func press(_ key: CGKeyCode, _ text: String?, shift: Bool = false) {
  for down in [true, false] {
    let event = CGEvent(keyboardEventSource: nil, virtualKey: key, keyDown: down)
    event?.flags = shift ? .maskShift : []
    if let text {
      let units = Array(text.utf16)
      event?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
    }
    event?.post(tap: .cghidEventTap)
    usleep(12_000)
  }
}

switch what {
case "shot":
  guard let (id, frame) = window(), shot(args[3], id, frame) else { fail("no window") }
case "read":
  read().forEach { print("\(Int($0.at.x)) \(Int($0.at.y)) \($0.text)") }
case "wait", "click":
  let words = args[4]
  guard let at = find(words, Double(args[3])!) else {
    fail("\"\(words)\" is not there. There is:\n" + read().map { "  " + $0.text }.joined(separator: "\n"))
  }
  print("\(Int(at.x)) \(Int(at.y))")
  if what == "click" {
    toFront()
    click(at)
    usleep(500_000)
  }
case "at":
  guard let x = Double(args[3]), let y = Double(args[4]) else { fail("at <x> <y>, as \"read\" gives them") }
  toFront()
  click(CGPoint(x: x, y: y))
  usleep(500_000)
case "hold":
  guard let x = Double(args[3]), let y = Double(args[4]) else { fail("hold <x> <y>, as \"read\" gives them") }
  toFront()
  for kind in [CGEventType.leftMouseDown, .leftMouseUp] {
    CGEvent(mouseEventSource: nil, mouseType: kind, mouseCursorPosition: CGPoint(x: x, y: y), mouseButton: .left)?
      .post(tap: .cghidEventTap)
    usleep(1_500_000)
  }
case "tap":
  guard let frame = window()?.frame, let across = Double(args[3]), let down = Double(args[4]) else { fail("no window") }
  toFront()
  click(CGPoint(x: frame.minX + frame.width * across / 100, y: frame.minY + frame.height * down / 100))
  usleep(500_000)
case "drag":
  guard let frame = window()?.frame, let from = Double(args[3]), let to = Double(args[4]) else { fail("no window") }
  toFront()
  for step in 0...22 {
    // It lies still in the end: otherwise the page would glide on.
    let down = from + (to - from) * Double(min(step, 20)) / 20
    let kind: CGEventType = step == 0 ? .leftMouseDown : step == 22 ? .leftMouseUp : .leftMouseDragged
    CGEvent(mouseEventSource: nil, mouseType: kind,
      mouseCursorPosition: CGPoint(x: frame.midX, y: frame.minY + frame.height * down / 100), mouseButton: .left)?
      .post(tap: .cghidEventTap)
    usleep(step == 21 ? 300_000 : 30_000)
  }
  usleep(500_000)
case "type":
  toFront()
  args[3].forEach { type($0) }
  usleep(300_000)
case "return":
  toFront()
  press(36, nil)
  usleep(300_000)
case "turn":
  toFront()
  for down in [true, false] {
    let event = CGEvent(keyboardEventSource: nil, virtualKey: args[3] == "left" ? 123 : 124, keyDown: down)
    event?.flags = [.maskCommand, .maskNumericPad, .maskSecondaryFn]
    event?.post(tap: .cghidEventTap)
    usleep(50_000)
  }
  usleep(500_000)
case "scroll":
  guard let frame = window()?.frame, let lines = Int32(args[3]) else { fail("no window") }
  toFront()
  CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: CGPoint(x: frame.midX, y: frame.midY), mouseButton: .left)?
    .post(tap: .cghidEventTap)
  usleep(100_000)
  for _ in 0..<abs(lines) {
    CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: lines < 0 ? -40 : 40, wheel2: 0, wheel3: 0)?
      .post(tap: .cghidEventTap)
    usleep(20_000)
  }
  usleep(500_000)
case "larger":
  larger()
  let now = CGDisplayBounds(CGMainDisplayID())
  print("\(Int(now.width)) \(Int(now.height))")
case "size":
  guard let pid, let width = Double(args[3]), let height = Double(args[4]) else { fail("no window") }
  var found: CFTypeRef?
  AXUIElementCopyAttributeValue(AXUIElementCreateApplication(pid), kAXWindowsAttribute as CFString, &found)
  guard let first = (found as? [AXUIElement])?.first else { fail("no window") }
  var corner = CGPoint(x: 10, y: 30)
  var size = CGSize(width: width, height: height)
  AXUIElementSetAttributeValue(first, kAXPositionAttribute as CFString, AXValueCreate(.cgPoint, &corner)!)
  AXUIElementSetAttributeValue(first, kAXSizeAttribute as CFString, AXValueCreate(.cgSize, &size)!)
  usleep(1_500_000)
  print(window().map { "\($0.frame)" } ?? "no window")
case "picture":
  guard args.count > 5, let width = Int(args[4]), let height = Int(args[5]), picture(args[3], width, height)
  else { fail("no picture") }
case "escape":
  toFront()
  press(53, nil)
  usleep(500_000)
default:
  fail("unknown: \(what)")
}
