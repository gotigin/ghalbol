// The hands and eyes of scripts/macos/check-app.sh: reads the window of a program from a picture of
// it, clicks on words and types, as a person would. For development builds on a test Mac.
//
//   hand <pid|screen> shot <file.png>
//   hand <pid|screen> read
//   hand <pid|screen> wait  <seconds> <words>
//   hand <pid|screen> click <seconds> <words>
//   hand <pid> type <text>
//   hand <pid> return
import AppKit
import Vision

func fail(_ why: String) -> Never {
  FileHandle.standardError.write((why + "\n").data(using: .utf8)!)
  exit(1)
}

let args = CommandLine.arguments
guard args.count >= 3 else { fail("usage: hand <pid|screen> <what> ...") }
let pid = Int32(args[1])
let what = args[2]

/// Number and place (in points, from the top left) of the largest window.
func window() -> (id: Int, frame: CGRect)? {
  guard let pid else { return (0, CGDisplayBounds(CGMainDisplayID())) }
  let all = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
  return all.compactMap { info -> (id: Int, frame: CGRect)? in
    guard info[kCGWindowOwnerPID as String] as? Int32 == pid,
      let id = info[kCGWindowNumber as String] as? Int,
      let bounds = info[kCGWindowBounds as String] as? [String: Any],
      let frame = CGRect(dictionaryRepresentation: bounds as CFDictionary)
    else { return nil }
    return (id, frame)
  }.max { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }
}

func shot(_ file: String, _ id: Int) -> Bool {
  let run = Process()
  run.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
  run.arguments = (id == 0 ? ["-x"] : ["-x", "-o", "-l\(id)"]) + [file]
  try? run.run()
  run.waitUntilExit()
  return run.terminationStatus == 0
}

/// Every line of text in the window, with its middle on the screen.
func read() -> [(text: String, at: CGPoint)] {
  let file = NSTemporaryDirectory() + "hand-\(getpid()).png"
  defer { try? FileManager.default.removeItem(atPath: file) }
  guard let (id, frame) = window(), shot(file, id),
    let picture = NSImage(contentsOfFile: file)?.cgImage(forProposedRect: nil, context: nil, hints: nil)
  else { return [] }
  let ask = VNRecognizeTextRequest()
  ask.recognitionLevel = .accurate
  ask.usesLanguageCorrection = false
  try? VNImageRequestHandler(cgImage: picture).perform([ask])
  return (ask.results ?? []).compactMap { line in
    guard let text = line.topCandidates(1).first?.string else { return nil }
    let box = line.boundingBox
    return (text, CGPoint(x: frame.minX + box.midX * frame.width, y: frame.minY + (1 - box.midY) * frame.height))
  }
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

func toFront() {
  guard let pid else { return }
  NSRunningApplication(processIdentifier: pid)?.activate(options: [.activateIgnoringOtherApps])
  usleep(400_000)
}

func click(_ at: CGPoint) {
  for kind in [CGEventType.mouseMoved, .leftMouseDown, .leftMouseUp] {
    CGEvent(mouseEventSource: nil, mouseType: kind, mouseCursorPosition: at, mouseButton: .left)?
      .post(tap: .cghidEventTap)
    usleep(80_000)
  }
}

func press(_ key: CGKeyCode, _ text: String?) {
  for down in [true, false] {
    let event = CGEvent(keyboardEventSource: nil, virtualKey: key, keyDown: down)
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
  guard let (id, _) = window(), shot(args[3], id) else { fail("no window") }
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
case "type":
  toFront()
  args[3].forEach { press(0, String($0)) }
  usleep(300_000)
case "return":
  toFront()
  press(36, nil)
  usleep(300_000)
default:
  fail("unknown: \(what)")
}
