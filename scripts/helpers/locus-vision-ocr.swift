import Foundation
import Vision
import ImageIO

guard CommandLine.arguments.count >= 2 else {
    fputs("usage: locus-vision-ocr <image-path>\n", stderr)
    exit(2)
}

let imageURL = URL(fileURLWithPath: CommandLine.arguments[1])
guard let source = CGImageSourceCreateWithURL(imageURL as CFURL, nil),
      let cgImage = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
    fputs("failed to load image\n", stderr)
    exit(1)
}

struct WordBox: Encodable {
    let text: String
    let x: Double
    let y: Double
    let w: Double
    let h: Double
}

var words: [WordBox] = []
var requestError: Error?

let request = VNRecognizeTextRequest { req, err in
    if let err = err {
        requestError = err
        return
    }
    guard let observations = req.results as? [VNRecognizedTextObservation] else {
        return
    }
    for obs in observations {
        guard let candidate = obs.topCandidates(1).first else { continue }
        let full = candidate.string
        var idx = full.startIndex
        while idx < full.endIndex {
            while idx < full.endIndex && full[idx].isWhitespace {
                idx = full.index(after: idx)
            }
            if idx >= full.endIndex { break }
            var end = idx
            while end < full.endIndex && !full[end].isWhitespace {
                end = full.index(after: end)
            }
            let token = String(full[idx..<end])
            let rect = (try? candidate.boundingBox(for: idx..<end))?.boundingBox ?? obs.boundingBox
            let x = max(0.0, min(1.0, Double(rect.origin.x)))
            let y = max(0.0, min(1.0, 1.0 - Double(rect.origin.y + rect.size.height)))
            let w = max(0.0, min(1.0 - x, Double(rect.size.width)))
            let h = max(0.0, min(1.0 - y, Double(rect.size.height)))
            words.append(WordBox(text: token, x: x, y: y, w: w, h: h))
            idx = end
        }
    }
}

request.recognitionLevel = .accurate
request.usesLanguageCorrection = true

let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
do {
    try handler.perform([request])
} catch {
    fputs("vision perform error: \(error)\n", stderr)
    exit(1)
}

if let err = requestError {
    fputs("vision request error: \(err)\n", stderr)
    exit(1)
}

do {
    let data = try JSONEncoder().encode(words)
    FileHandle.standardOutput.write(data)
} catch {
    fputs("json encode error: \(error)\n", stderr)
    exit(1)
}
