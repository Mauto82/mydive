// mydive-listen: myDive's ears. Turns the microphone (or, for tests, an audio file) into text
// with Apple's on-device SpeechTranscriber (macOS 26+; DictationTranscriber where that is
// missing), and prints one JSON object per line:
//
//   {"kind":"ready"}                    the microphone is open
//   {"kind":"partial","text":"..."}     words heard so far in the current phrase (may change)
//   {"kind":"final","text":"..."}       a phrase, settled
//   {"kind":"engine","text":"..."}      which recognizer runs ("speech it_IT", "dictation it_IT")
//   {"kind":"status","text":"..."}      something to tell the user meanwhile (a model download)
//   {"kind":"level","text":"0.42"}      how loud the input is, 0 to 1, about 12 times a second
//   {"kind":"error","text":"..."}       nothing more will come
//   {"kind":"done"}                     the last line, after "stop" or the end of a file
//
// A line "stop" on stdin (or stdin closing) ends listening; what was said until then still comes
// out as final. A line "flush" makes the phrase so far final and keeps listening. SpeechAnalyzer is a Swift-only API, which is why this is a helper process and not
// part of the Rust app (experiments section 33).
//
//   mydive-listen [--locale it_IT] [--word myDive]... [--file clip.wav]

import AVFoundation
import Foundation
import Speech

/// Lines come from the audio thread (levels) and from the recognizer's task: one at a time.
let printing = NSLock()

func emit(_ kind: String, _ text: String? = nil) {
    var obj: [String: String] = ["kind": kind]
    if let text { obj["text"] = text }
    if let data = try? JSONSerialization.data(withJSONObject: obj),
       let line = String(data: data, encoding: .utf8) {
        printing.lock()
        print(line)
        fflush(stdout)
        printing.unlock()
    }
}

func fail(_ text: String) -> Never {
    emit("error", text)
    emit("done")
    exit(1)
}

var localeId = ""
var words: [String] = []
var file: String?
var args = CommandLine.arguments.dropFirst().makeIterator()
while let a = args.next() {
    switch a {
    case "--locale": localeId = args.next() ?? ""
    case "--word": if let w = args.next() { words.append(w) }
    case "--file": file = args.next()
    default: fail("unknown argument \(a)")
    }
}

/// Commands on stdin, read from the start: "stop" (or stdin closing) ends listening, "flush"
/// settles the phrase being spoken (it comes out as final) and listening goes on: always-listening
/// myDive looks for its name in settled phrases, since a partial can drop it ("ma Dive apri" was
/// "Dive apri" until it settled). A stop that comes before the microphone is open ends the helper
/// at once: whatever it waits for (the microphone permission, the speech model) may never come,
/// and the app must not stay listening, nor this process outlive it.
final class Commands: @unchecked Sendable {
    private let lock = NSLock()
    private var open = false
    private var stopped = false
    private var onStop: CheckedContinuation<Void, Never>?
    var onFlush: (() -> Void)?

    func start() {
        Thread.detachNewThread {
            while let line = readLine() {
                switch line.trimmingCharacters(in: .whitespaces) {
                case "stop": self.stop(); return
                case "flush": self.lock.withLock { self.onFlush }?()
                default: break
                }
            }
            self.stop()
        }
    }

    private func stop() {
        emit("stage", "stop")
        lock.lock()
        if !open {
            emit("done")
            exit(0)
        }
        stopped = true
        let c = onStop
        onStop = nil
        lock.unlock()
        c?.resume()
    }

    /// From now on a stop lets what was heard come out.
    func opened() { lock.withLock { open = true } }

    func waitForStop() async {
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            lock.lock()
            if stopped {
                lock.unlock()
                c.resume()
            } else {
                onStop = c
                lock.unlock()
            }
        }
    }
}
let commands = Commands()
commands.start()

/// Converts whatever the source gives into the format the transcriber wants.
final class Feeder {
    let target: AVAudioFormat
    let sink: AsyncStream<AnalyzerInput>.Continuation
    var converter: AVAudioConverter?

    init(target: AVAudioFormat, sink: AsyncStream<AnalyzerInput>.Continuation) {
        self.target = target
        self.sink = sink
    }

    var lastLevel = Date.distantPast

    /// How loud the input is, from -60 dBFS (0) to 0 dBFS (1): the HUD shows it, so the user
    /// sees whether the microphone hears them.
    func meter(_ buffer: AVAudioPCMBuffer) {
        guard Date().timeIntervalSince(lastLevel) >= 0.08,
              let samples = buffer.floatChannelData?[0], buffer.frameLength > 0 else { return }
        lastLevel = Date()
        var sum: Float = 0
        for i in 0..<Int(buffer.frameLength) { sum += samples[i] * samples[i] }
        let rms = (sum / Float(buffer.frameLength)).squareRoot()
        let db = 20 * log10(max(rms, 1e-7))
        emit("level", String(format: "%.2f", min(max((db + 60) / 60, 0), 1)))
    }

    func feed(_ buffer: AVAudioPCMBuffer) {
        meter(buffer)
        if buffer.format == target {
            sink.yield(AnalyzerInput(buffer: buffer))
            return
        }
        if converter == nil || converter!.inputFormat != buffer.format {
            converter = AVAudioConverter(from: buffer.format, to: target)
        }
        guard let converter else { return }
        let ratio = target.sampleRate / buffer.format.sampleRate
        let capacity = AVAudioFrameCount(Double(buffer.frameLength) * ratio) + 1024
        guard let out = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: capacity) else { return }
        var given = false
        var error: NSError?
        converter.convert(to: out, error: &error) { _, status in
            if given {
                status.pointee = .noDataNow
                return nil
            }
            given = true
            status.pointee = .haveData
            return buffer
        }
        if error == nil && out.frameLength > 0 {
            sink.yield(AnalyzerInput(buffer: out))
        }
    }
}

// No --locale: the user's first preferred language. Not Locale.current, which takes its language
// from this tool's own localizations (English only) and gave en_IT, heard as en_US, on an
// Italian Mac.
let wanted = Locale(identifier: localeId.isEmpty
    ? (Locale.preferredLanguages.first ?? Locale.current.identifier)
    : localeId)

/// The recognizer: SpeechTranscriber where the Mac has it (the newer model, measured in
/// experiments section 33), else DictationTranscriber, the dictation model, which also runs where
/// SpeechTranscriber does not (virtual machines, some older Macs).
let module: any SpeechModule
let locale: Locale
if SpeechTranscriber.isAvailable,
   let l = await SpeechTranscriber.supportedLocale(equivalentTo: wanted) {
    locale = l
    module = SpeechTranscriber(
        locale: l,
        transcriptionOptions: [],
        reportingOptions: [.volatileResults],
        attributeOptions: []
    )
} else if let l = await DictationTranscriber.supportedLocale(equivalentTo: wanted) {
    locale = l
    module = DictationTranscriber(locale: l, preset: .progressiveShortDictation)
} else {
    fail("Speech recognition does not support \(wanted.identifier) on this Mac.")
}
emit("engine", "\(module is SpeechTranscriber ? "speech" : "dictation") \(locale.identifier)")

// The language model comes with macOS but may still have to be downloaded once, and only for a
// language the app has reserved (an app gets a few: AssetInventory.maximumReservedLocales).
let language = Locale.current.localizedString(forIdentifier: locale.identifier) ?? locale.identifier
if await AssetInventory.status(forModules: [module]) != .installed,
   let request = try? await AssetInventory.assetInstallationRequest(supporting: [module]) {
    _ = try? await AssetInventory.reserve(locale: locale)
    emit("status", "Downloading the speech model for \(language), once…")
    do {
        let request = try await AssetInventory.assetInstallationRequest(supporting: [module]) ?? request
        try await request.downloadAndInstall()
    } catch {
        fail("The speech model for \(language) could not be downloaded: \(error.localizedDescription)")
    }
}
emit("stage", "starting the recognizer")
let analyzer = SpeechAnalyzer(modules: [module])
if !words.isEmpty {
    // Names the recognizer would not know, like myDive itself (the wake word).
    let context = AnalysisContext()
    context.contextualStrings[.general] = words
    try? await analyzer.setContext(context)
}
guard let format = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [module]) else {
    fail("no audio format for speech recognition")
}
let (stream, sink) = AsyncStream<AnalyzerInput>.makeStream()
let feeder = Feeder(target: format, sink: sink)

func say(_ text: AttributedString, final: Bool) {
    let t = String(text.characters).trimmingCharacters(in: .whitespacesAndNewlines)
    if !t.isEmpty { emit(final ? "final" : "partial", t) }
}
let results = Task {
    do {
        if let speech = module as? SpeechTranscriber {
            for try await r in speech.results { say(r.text, final: r.isFinal) }
        } else if let dictation = module as? DictationTranscriber {
            for try await r in dictation.results { say(r.text, final: r.isFinal) }
        }
    } catch {
        emit("error", error.localizedDescription)
    }
}
do { try await analyzer.start(inputSequence: stream) } catch { fail("Speech recognition did not start: \(error.localizedDescription)") }
commands.onFlush = { Task { try? await analyzer.finalize(through: nil) } }

if let file {
    // Tests: the file plays at its own pace, as if spoken, then listening waits for "stop".
    guard let audio = try? AVAudioFile(forReading: URL(fileURLWithPath: file)) else {
        fail("cannot read \(file)")
    }
    commands.opened()
    emit("ready")
    let chunk = AVAudioFrameCount(audio.processingFormat.sampleRate / 10)
    while let buf = AVAudioPCMBuffer(pcmFormat: audio.processingFormat, frameCapacity: chunk),
          (try? audio.read(into: buf)) != nil, buf.frameLength > 0 {
        feeder.feed(buf)
        try? await Task.sleep(nanoseconds: 100_000_000)
    }
    await commands.waitForStop()
} else {
    emit("stage", "asking for the microphone")
    // macOS asks the user now: a status, so the app waits for them (its OPEN_LIMIT does not run
    // while the helper is busy) and the HUD says what to do.
    if AVCaptureDevice.authorizationStatus(for: .audio) == .notDetermined {
        emit("status", "Allow myDive to use the microphone")
    }
    guard await AVCaptureDevice.requestAccess(for: .audio) else {
        fail("myDive may not use the microphone: allow it in System Settings > Privacy & Security > Microphone.")
    }
    let engine = AVAudioEngine()
    let input = engine.inputNode
    let inFormat = input.outputFormat(forBus: 0)
    guard inFormat.sampleRate > 0 else { fail("no microphone") }
    input.installTap(onBus: 0, bufferSize: 4096, format: inFormat) { buf, _ in feeder.feed(buf) }
    engine.prepare()
    do { try engine.start() } catch { fail("The microphone did not start: \(error.localizedDescription)") }
    commands.opened()
    emit("ready", inFormat.description)
    await commands.waitForStop()
    engine.stop()
    input.removeTap(onBus: 0)
}

emit("stage", "finishing")
sink.finish()
try? await analyzer.finalizeAndFinishThroughEndOfInput()
await results.value
emit("done")
