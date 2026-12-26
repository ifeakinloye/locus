// Text on a picture, with where it is. `ocr image.png [query]` prints TSV rows:
// x, y, width, height (pixels, top-left origin), a match rank, the line.
// Rank 2: the query is the whole line. 1: same letter case. 0: any case.
// With a query, one row per place the query appears, matched on word boundaries, ignoring case.
import AppKit
import Vision

let args = CommandLine.arguments
guard args.count >= 2,
      let image = NSImage(contentsOfFile: args[1])?.cgImage(forProposedRect: nil, context: nil, hints: nil)
else {
    FileHandle.standardError.write("usage: ocr image.png [query]\n".data(using: .utf8)!)
    exit(2)
}

let request = VNRecognizeTextRequest()
request.recognitionLevel = .accurate
request.usesLanguageCorrection = false
try VNImageRequestHandler(cgImage: image).perform([request])

// OCR reads typographic punctuation inconsistently, so both sides are flattened the same way.
func flat(_ s: String) -> String {
    var out = s
    for (from, to) in [("\u{2019}", "'"), ("\u{2018}", "'"), ("\u{201C}", "\""), ("\u{201D}", "\""),
                       ("\u{2013}", "-"), ("\u{2014}", "-"),
                       // Vision cannot tell these apart in the system font ("AI" reads as "Al").
                       ("I", "l"), ("|", "l")] {
        out = out.replacingOccurrences(of: from, with: to)
    }
    return out
}

let width = Double(image.width), height = Double(image.height)
let query = args.count > 2 ? flat(args[2]) : nil

func emit(_ box: CGRect, _ rank: Int, _ line: String) {
    let row = [box.minX * width, (1 - box.maxY) * height, box.width * width, box.height * height]
        .map { String(format: "%.1f", $0) }
        .joined(separator: "\t")
    print("\(row)\t\(rank)\t\(line)")
}

for observation in request.results ?? [] {
    guard let candidate = observation.topCandidates(1).first else { continue }
    let line = candidate.string
    guard let query else {
        emit(observation.boundingBox, 0, line)
        continue
    }
    let pattern = "(?<![\\p{L}\\p{N}])" + NSRegularExpression.escapedPattern(for: query) + "(?![\\p{L}\\p{N}])"
    let regex = try NSRegularExpression(pattern: pattern, options: [.caseInsensitive])
    // Flattening swaps one character for one character, so ranges line up with the original.
    let haystack = flat(line)
    for match in regex.matches(in: haystack, range: NSRange(haystack.startIndex..., in: haystack)) {
        guard let range = Range(match.range, in: line) else { continue }
        let box = (try? candidate.boundingBox(for: range))?.boundingBox ?? observation.boundingBox
        let exact = haystack.trimmingCharacters(in: .whitespaces).caseInsensitiveCompare(query) == .orderedSame
        emit(box, exact ? 2 : (haystack[range] == query ? 1 : 0), line)
    }
}
