import AVFoundation
import Darwin
import Foundation
import Speech

// macOS judges mic and speech access by the process "responsible" for this one, normally the app
// or terminal that launched it, and kills us if that one declares no usage text. Re-executing in
// place as our own responsible process makes it read the embedded Info.plist instead.
func disclaimResponsibility() {
    guard !CommandLine.arguments.contains("--disclaimed"),
          let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2),
                             "responsibility_spawnattrs_setdisclaim")
    else { return }
    typealias Disclaim = @convention(c) (UnsafeMutablePointer<posix_spawnattr_t?>, Int32) -> Int32
    var attributes: posix_spawnattr_t?
    posix_spawnattr_init(&attributes)
    defer { posix_spawnattr_destroy(&attributes) }
    guard unsafeBitCast(symbol, to: Disclaim.self)(&attributes, 1) == 0 else { return }
    posix_spawnattr_setflags(&attributes, Int16(POSIX_SPAWN_SETEXEC))
    var size: UInt32 = 0
    _ = _NSGetExecutablePath(nil, &size)
    var path = [CChar](repeating: 0, count: Int(size))
    guard _NSGetExecutablePath(&path, &size) == 0 else { return }
    var argv: [UnsafeMutablePointer<CChar>?] = [strdup(path), strdup("--disclaimed"), nil]
    // Returns only on failure, and then we carry on as we are.
    _ = posix_spawn(nil, path, nil, &attributes, &argv, environ)
}

func emit(_ type: String, _ fields: [String: String] = [:]) {
    var line = fields
    line["type"] = type
    guard var data = try? JSONSerialization.data(withJSONObject: line) else { return }
    data.append(10)
    FileHandle.standardOutput.write(data)
}

// Every method runs on the main queue.
final class Dictation {
    let engine = AVAudioEngine()
    let request = SFSpeechAudioBufferRecognitionRequest()
    var recognizer: SFSpeechRecognizer?
    var task: SFSpeechRecognitionTask?
    var earlier = ""
    var transcript = ""
    var recording = false
    var stopping = false

    func start() {
        guard let recognizer = SFSpeechRecognizer()
                ?? SFSpeechRecognizer(locale: Locale(identifier: "en-US")),
              recognizer.isAvailable
        else { fail("Speech recognition isn't available") }
        self.recognizer = recognizer
        request.shouldReportPartialResults = true
        if recognizer.supportsOnDeviceRecognition {
            request.requiresOnDeviceRecognition = true
        }
        if #available(macOS 13, *) {
            request.addsPunctuation = true
        }
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else { fail("No microphone found") }
        input.installTap(onBus: 0, bufferSize: 1024, format: format) { [request] buffer, _ in
            request.append(buffer)
        }
        engine.prepare()
        do {
            try engine.start()
        } catch {
            fail("Could not start the microphone: \(error.localizedDescription)")
        }
        recording = true
        task = recognizer.recognitionTask(with: request) { [weak self] result, error in
            self?.handle(result, error)
        }
        emit("ready")
    }

    func handle(_ result: SFSpeechRecognitionResult?, _ error: Error?) {
        if let result = result {
            let heard = result.bestTranscription.formattedString
            // On-device recognition can start over after a pause, so keep what came before.
            if heard.isEmpty {
                transcript = earlier
            } else if earlier.isEmpty || heard.hasPrefix(earlier) {
                transcript = heard
            } else {
                transcript = earlier + " " + heard
            }
            if result.isFinal { finish() }
            emit("partial", ["text": transcript])
            if result.speechRecognitionMetadata != nil { earlier = transcript }
        }
        if let error = error {
            // Ending with nothing said is reported as an error too.
            if stopping { finish() }
            fail(error.localizedDescription)
        }
    }

    func stop() {
        if stopping { return }
        stopping = true
        guard recording else { finish() }
        engine.stop()
        engine.inputNode.removeTap(onBus: 0)
        request.endAudio()
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) { self.finish() }
    }

    // Exiting releases the microphone.
    func finish() -> Never {
        emit("final", ["text": transcript])
        exit(0)
    }

    func fail(_ message: String) -> Never {
        if !transcript.isEmpty { emit("final", ["text": transcript]) }
        emit("error", ["message": message])
        exit(1)
    }
}

disclaimResponsibility()

let dictation = Dictation()

let signals = [SIGINT, SIGTERM].map { number -> DispatchSourceSignal in
    signal(number, SIG_IGN)
    let source = DispatchSource.makeSignalSource(signal: number, queue: .main)
    source.setEventHandler { dictation.stop() }
    source.resume()
    return source
}

// Locus stops us by closing stdin, which also happens if it dies.
Thread.detachNewThread {
    while readLine() != nil {}
    DispatchQueue.main.async { dictation.stop() }
}

SFSpeechRecognizer.requestAuthorization { status in
    DispatchQueue.main.async {
        guard status == .authorized else {
            dictation.fail("Speech recognition permission denied")
        }
        AVCaptureDevice.requestAccess(for: .audio) { granted in
            DispatchQueue.main.async {
                guard granted else { dictation.fail("Microphone permission denied") }
                dictation.start()
            }
        }
    }
}

dispatchMain()
