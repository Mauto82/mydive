// mydive-listen: myDive's ears. Turns the microphone (or, for tests, an audio file) into text
// with Apple's on-device SpeechTranscriber (macOS 26+; DictationTranscriber where that is
// missing), and prints one JSON object per line:
//
//   {"kind":"ready"}                    the microphone is open
//   {"kind":"partial","text":"..."}     words heard so far in the current phrase (may change)
//   {"kind":"final","text":"...","pauses":[12]}  a phrase, settled, and at which characters a word
//                                       starts after a pause (PAUSE)
//   {"kind":"engine","text":"..."}      which recognizer runs ("speech it_IT", "dictation it_IT")
//   {"kind":"status","code":"..."}      something to tell the user meanwhile (a model download)
//   {"kind":"note","code":"..."}        something about the microphone (the one in use, a change)
//   {"kind":"stage","text":"..."}       where the helper is, for the log only
//   {"kind":"level","text":"0.42"}      how loud the input is, 0 to 1, about 12 times a second
//   {"kind":"silent"}                   instead of a level: the input is digital silence (a muted
//                                       microphone, input volume at zero), not a quiet room
//   {"kind":"talking"}, {"kind":"quiet"}  somebody began to speak, or stopped: at once, while the
//                                       first word comes out about 1.3 s after it starts
//   {"kind":"error","code":"..."}       nothing more will come; "text" instead: macOS's own words
//   {"kind":"done"}                     the last line, after "stop" or the end of a file
//
// What the user is told goes by "code", with its values in "args": the words are the app's, in
// English in app/src-tauri/src/notices.rs and translated in app/src/locales.
//
// A line "stop" on stdin (or stdin closing) ends listening; what was said until then still comes
// out as final. A line "flush" makes the phrase so far final and keeps listening. SpeechAnalyzer is a Swift-only API, which is why this is a helper process and not
// part of the Rust app (experiments section 33).
//
//   mydive-listen [--locale it_IT] [--word myDive]... [--file clip.wav]
//   mydive-listen --speak [--locale it_IT] [--file answer.caf]
//
// --speak is the other way round: it reads aloud the first line of stdin, with a voice of this Mac,
// prints {"kind":"speaking","text":"<the voice>"} when the sound starts and {"kind":"done"} after
// it, and stops when stdin closes. --file writes the sound there instead of playing it (tests).
//                 [--device <CoreAudio UID>] [--gain 1.5] [--engine speech|dictation]
//
// --device picks an input instead of the system's (gone: the system's, said in a note);
// --gain multiplies the samples before the meter and the recognizer, for a quiet microphone,
// without changing the system's input volume.

import AVFoundation
import CoreAudio
import Foundation
import NaturalLanguage
import Speech

/// Lines come from the audio thread (levels) and from the recognizer's task: one at a time.
let printing = NSLock()

func emit(_ kind: String, _ text: String? = nil, pauses: [Int] = [], code: String? = nil, _ args: [String: String] = [:]) {
    var obj: [String: Any] = ["kind": kind]
    if let code { obj["code"] = code }
    if !args.isEmpty { obj["args"] = args }
    if let text { obj["text"] = text }
    if !pauses.isEmpty { obj["pauses"] = pauses }
    if let data = try? JSONSerialization.data(withJSONObject: obj),
       let line = String(data: data, encoding: .utf8) {
        printing.lock()
        print(line)
        fflush(stdout)
        printing.unlock()
    }
}

func fail(_ text: String? = nil, code: String? = nil, _ args: [String: String] = [:]) -> Never {
    emit("error", text, code: code, args)
    emit("done")
    exit(1)
}

// --- input devices (CoreAudio) ---------------------------------------------------------------

func stringProperty(_ id: AudioObjectID, _ selector: AudioObjectPropertySelector) -> String {
    var addr = AudioObjectPropertyAddress(mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal,
                                          mElement: kAudioObjectPropertyElementMain)
    var value: Unmanaged<CFString>?
    var size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
    guard AudioObjectGetPropertyData(id, &addr, 0, nil, &size, &value) == noErr,
          let value else { return "" }
    return value.takeRetainedValue() as String
}

func inputChannels(_ id: AudioObjectID) -> Int {
    var a = AudioObjectPropertyAddress(mSelector: kAudioDevicePropertyStreamConfiguration,
                                       mScope: kAudioDevicePropertyScopeInput,
                                       mElement: kAudioObjectPropertyElementMain)
    var sz: UInt32 = 0
    guard AudioObjectGetPropertyDataSize(id, &a, 0, nil, &sz) == noErr, sz > 0 else { return 0 }
    let list = UnsafeMutableRawPointer.allocate(byteCount: Int(sz), alignment: 16)
    defer { list.deallocate() }
    guard AudioObjectGetPropertyData(id, &a, 0, nil, &sz, list) == noErr else { return 0 }
    let buffers = UnsafeMutableAudioBufferListPointer(list.assumingMemoryBound(to: AudioBufferList.self))
    return buffers.reduce(0) { $0 + Int($1.mNumberChannels) }
}

/// The devices with at least one input channel.
func inputDevices() -> [AudioObjectID] {
    var addr = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDevices,
                                          mScope: kAudioObjectPropertyScopeGlobal,
                                          mElement: kAudioObjectPropertyElementMain)
    var size: UInt32 = 0
    let system = AudioObjectID(kAudioObjectSystemObject)
    guard AudioObjectGetPropertyDataSize(system, &addr, 0, nil, &size) == noErr else { return [] }
    var ids = [AudioObjectID](repeating: 0, count: Int(size) / MemoryLayout<AudioObjectID>.size)
    guard AudioObjectGetPropertyData(system, &addr, 0, nil, &size, &ids) == noErr else { return [] }
    return ids.filter { inputChannels($0) > 0 }
}

func defaultInput() -> AudioObjectID {
    var addr = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDefaultInputDevice,
                                          mScope: kAudioObjectPropertyScopeGlobal,
                                          mElement: kAudioObjectPropertyElementMain)
    var id = AudioObjectID(0)
    var size = UInt32(MemoryLayout<AudioObjectID>.size)
    _ = AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, &size, &id)
    return id
}

func sampleRate(_ id: AudioObjectID) -> Double {
    var addr = AudioObjectPropertyAddress(mSelector: kAudioDevicePropertyNominalSampleRate,
                                          mScope: kAudioObjectPropertyScopeGlobal,
                                          mElement: kAudioObjectPropertyElementMain)
    var rate: Double = 0
    var size = UInt32(MemoryLayout<Double>.size)
    return AudioObjectGetPropertyData(id, &addr, 0, nil, &size, &rate) == noErr ? rate : 0
}

/// The microphone, read straight from its CoreAudio device. Not through AVAudioEngine: its input
/// node opens the system's default input first and only then moves to the chosen one, and that
/// move counts as a configuration change. With another device as the default (BlackHole after the
/// headphones came out, 2026-12-22) every restart caused the next, six a second, and no sound
/// came. Here nothing depends on the default input unless it is the one in use, nor on the output.
///
/// Changes are listened to, but they only make it look again: it reopens when the device it would
/// open now is not the one it has open (another device, rate or channel count), or when no sound
/// has come for STALLED. So a change it causes itself cannot start a loop.
final class Mic {
    struct Failure: LocalizedError {
        var errorDescription: String?
    }
    /// Told on its own: it has a notice, not a reason inside another one.
    struct NoMicrophone: Error {}

    /// What is open: a difference here is the only change that matters.
    private struct Source: Equatable {
        var id: AudioObjectID
        var rate: Double
        var channels: Int
    }

    /// Bluetooth microphones take a second or two to send their first buffer.
    private static let STALLED: TimeInterval = 3
    /// Devices come and go in bursts of notifications.
    private static let SETTLE: TimeInterval = 0.3
    /// Frames handed on at a time, about 85 ms at 48 kHz.
    private static let CHUNK = 4096

    /// Opening, closing and looking again, one at a time.
    private let control = DispatchQueue(label: "mydive.mic.control")
    /// The device's buffers.
    private let audio = DispatchQueue(label: "mydive.mic.audio", qos: .userInteractive)
    private var open: Source?
    private var proc: AudioDeviceIOProcID?
    private var timer: DispatchSourceTimer?
    private var pending = false
    private var closed = false
    private let clock = NSLock()
    private var lastSound = Date()

    private static let systemEvents = [kAudioHardwarePropertyDevices, kAudioHardwarePropertyDefaultInputDevice]
    private static let deviceEvents = [kAudioDevicePropertyNominalSampleRate, kAudioDevicePropertyDeviceIsAlive,
                                       kAudioDevicePropertyStreamConfiguration]
    /// A C function, not a block: Swift wraps a block anew at each call, so removing it fails.
    private static let changed: AudioObjectPropertyListenerProc = { _, _, _, me in
        if let me { Unmanaged<Mic>.fromOpaque(me).takeUnretainedValue().lookSoon() }
        return noErr
    }

    private func listen(_ on: Bool, _ id: AudioObjectID, _ selectors: [AudioObjectPropertySelector]) {
        let me = Unmanaged.passUnretained(self).toOpaque()
        for selector in selectors {
            var addr = AudioObjectPropertyAddress(mSelector: selector, mScope: kAudioObjectPropertyScopeWildcard,
                                                  mElement: kAudioObjectPropertyElementWildcard)
            if on {
                AudioObjectAddPropertyListener(id, &addr, Mic.changed, me)
            } else {
                AudioObjectRemovePropertyListener(id, &addr, Mic.changed, me)
            }
        }
    }

    /// The chosen microphone if it is connected, else the system's.
    private func wanted() -> Source? {
        let inputs = inputDevices()
        let chosen = deviceUID.isEmpty ? nil
            : inputs.first { stringProperty($0, kAudioDevicePropertyDeviceUID) == deviceUID }
        let id = chosen ?? defaultInput()
        guard inputs.contains(id) else { return nil }
        return Source(id: id, rate: sampleRate(id), channels: inputChannels(id))
    }

    func start() throws -> String {
        try control.sync {
            listen(true, AudioObjectID(kAudioObjectSystemObject), Mic.systemEvents)
            try openWanted()
            let t = DispatchSource.makeTimerSource(queue: control)
            t.schedule(deadline: .now() + 1, repeating: 1)
            t.setEventHandler { [weak self] in self?.look() }
            t.resume()
            timer = t
            return open.map(describe) ?? ""
        }
    }

    func stop() {
        control.sync {
            closed = true
            timer?.cancel()
            listen(false, AudioObjectID(kAudioObjectSystemObject), Mic.systemEvents)
            close()
        }
    }

    private func describe(_ s: Source) -> String {
        "\(stringProperty(s.id, kAudioObjectPropertyName)), \(s.channels) ch, \(Int(s.rate)) Hz"
    }

    private func openWanted() throws {
        guard let source = wanted() else { throw NoMicrophone() }
        if !deviceUID.isEmpty, stringProperty(source.id, kAudioDevicePropertyDeviceUID) != deviceUID {
            emit("note", code: "mic_fallback")
        }
        guard source.channels > 0, let mono = AVAudioFormat(standardFormatWithSampleRate: source.rate, channels: 1) else {
            throw Failure(errorDescription: "the microphone has no usable format")
        }
        // Kept from here, also if opening fails: the same device is tried again after STALLED, not
        // at each notification.
        open = source
        clock.withLock { lastSound = Date() }
        listen(true, source.id, Mic.deviceEvents)
        var chunk: AVAudioPCMBuffer?
        let err = AudioDeviceCreateIOProcIDWithBlock(&proc, source.id, audio) { [weak self] _, input, _, _, _ in
            self?.take(input, into: &chunk, format: mono)
        }
        guard err == noErr, let proc else { throw Failure(errorDescription: "CoreAudio error \(err)") }
        let started = AudioDeviceStart(source.id, proc)
        guard started == noErr else { throw Failure(errorDescription: "CoreAudio error \(started)") }
        emit("note", code: "mic_in_use", ["mic": describe(source)])
    }

    private func close() {
        guard let source = open else { return }
        listen(false, source.id, Mic.deviceEvents)
        if let proc {
            AudioDeviceStop(source.id, proc)
            AudioDeviceDestroyIOProcID(source.id, proc)
        }
        proc = nil
        open = nil
    }

    /// Adds the device's buffers up to one channel: an interface may carry the microphone on any of
    /// its channels, and the recognizer wants one.
    private func take(_ input: UnsafePointer<AudioBufferList>, into chunk: inout AVAudioPCMBuffer?, format: AVAudioFormat) {
        let buffers = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: input))
        let frames = buffers.compactMap { b -> Int? in
            guard b.mData != nil, b.mNumberChannels > 0 else { return nil }
            return Int(b.mDataByteSize) / (MemoryLayout<Float>.size * Int(b.mNumberChannels))
        }.min() ?? 0
        guard frames > 0 else { return }
        clock.withLock { lastSound = Date() }
        for i in 0..<frames {
            if chunk == nil { chunk = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(Mic.CHUNK)) }
            guard let c = chunk, let out = c.floatChannelData?[0] else { return }
            var sum: Float = 0
            for b in buffers {
                guard let data = b.mData?.assumingMemoryBound(to: Float.self) else { continue }
                let n = Int(b.mNumberChannels)
                for ch in 0..<n { sum += data[i * n + ch] }
            }
            out[Int(c.frameLength)] = min(max(sum, -1), 1)
            c.frameLength += 1
            if c.frameLength == c.frameCapacity {
                feeder.feed(c)
                chunk = nil
            }
        }
    }

    private func lookSoon() {
        control.async {
            guard !self.pending else { return }
            self.pending = true
            self.control.asyncAfter(deadline: .now() + Mic.SETTLE) {
                self.pending = false
                self.look()
            }
        }
    }

    /// If it fails, the next look tries again; the app hears no level lines and tells the user.
    private func look() {
        guard !closed else { return }
        let stalled = Date().timeIntervalSince(clock.withLock { lastSound }) >= Mic.STALLED
        guard stalled || (wanted().map { $0 != open } ?? false) else { return }
        if stalled {
            emit("stage", "no sound for \(Int(Mic.STALLED)) s: opening the microphone again")
        } else {
            emit("note", code: "mic_changed")
        }
        close()
        do { try openWanted() } catch {
            clock.withLock { lastSound = Date() }
            if error is NoMicrophone {
                emit("note", code: "mic_none")
            } else {
                emit("note", code: "mic_not_reopened", ["detail": error.localizedDescription])
            }
        }
    }
}

var localeId = ""
var words: [String] = []
var file: String?
var deviceUID = ""
var gain: Float = 1
/// "speech", "dictation" or "" (speech where the Mac has it).
var engine = ""
var speaks = false
var args = CommandLine.arguments.dropFirst().makeIterator()
while let a = args.next() {
    switch a {
    case "--locale": localeId = args.next() ?? ""
    case "--word": if let w = args.next() { words.append(w) }
    case "--file": file = args.next()
    case "--device": deviceUID = args.next() ?? ""
    case "--engine": engine = args.next() ?? ""
    case "--speak": speaks = true
    case "--gain": gain = min(max(Float(args.next() ?? "") ?? 1, 0.1), 8)
    default: fail("unknown argument \(a)")
    }
}

// --- speaking ----------------------------------------------------------------------------------

/// The language of a sentence: the expected one unless it is surely English (an English task on an
/// Italian Mac). Names of files and apps are English everywhere: they do not count.
func language(of text: String, expected: String) -> String {
    let likely = String(expected.prefix(2)).lowercased()
    let plain = text.split(separator: " ").filter { word in
        !word.contains { "._/\\0123456789".contains($0) } || word.last == "." && word.dropLast().allSatisfy(\.isLetter)
    }
    let recognizer = NLLanguageRecognizer()
    recognizer.processString(plain.joined(separator: " "))
    let sure = recognizer.languageHypotheses(withMaximum: 1).first
    guard plain.count >= 3, let sure, sure.value >= 0.8, sure.key == .english else { return likely }
    return "en"
}

/// The best voice of this Mac for a language: the one macOS gives for it, unless a better one was
/// downloaded (enhanced, premium). Never a joke one (Bells, Bad News).
func voice(for language: String, expected: String) -> AVSpeechSynthesisVoice? {
    // "it_IT" says which Italian, or which English, when it is that language.
    let region = expected.replacingOccurrences(of: "_", with: "-")
    let wanted = region.hasPrefix(language) && region.count > 2 ? region : language == "en" ? "en-US" : language
    let usual = AVSpeechSynthesisVoice(language: wanted)
        ?? AVSpeechSynthesisVoice.speechVoices().first { $0.language.hasPrefix(language) }
    let better = AVSpeechSynthesisVoice.speechVoices()
        .filter { $0.language.hasPrefix(language) && !$0.voiceTraits.contains(.isNoveltyVoice) }
        .filter { $0.quality.rawValue > (usual?.quality.rawValue ?? 0) }
        .max { ($0.quality.rawValue, $0.language == usual?.language ? 1 : 0)
            < ($1.quality.rawValue, $1.language == usual?.language ? 1 : 0) }
    return better ?? usual
}

final class Speaker: NSObject, AVSpeechSynthesizerDelegate, @unchecked Sendable {
    private let synthesizer = AVSpeechSynthesizer()
    private var written: AVAudioFile?

    func say(_ text: String, expected: String, to file: String?) {
        let utterance = AVSpeechUtterance(string: text)
        utterance.voice = voice(for: language(of: text, expected: expected), expected: expected)
        synthesizer.delegate = self
        emit("speaking", "\(utterance.voice?.name ?? "none") \(utterance.voice?.language ?? "")")
        guard let file else { return synthesizer.speak(utterance) }
        synthesizer.write(utterance) { buffer in
            guard let pcm = buffer as? AVAudioPCMBuffer, pcm.frameLength > 0 else { return }
            do {
                if self.written == nil {
                    self.written = try AVAudioFile(
                        forWriting: URL(fileURLWithPath: file), settings: pcm.format.settings,
                        commonFormat: pcm.format.commonFormat, interleaved: pcm.format.isInterleaved)
                }
                try self.written?.write(from: pcm)
            } catch { fail(error.localizedDescription) }
        }
    }

    static func end() -> Never {
        emit("done")
        exit(0)
    }
    func speechSynthesizer(_: AVSpeechSynthesizer, didFinish _: AVSpeechUtterance) { Self.end() }
    func speechSynthesizer(_: AVSpeechSynthesizer, didCancel _: AVSpeechUtterance) { Self.end() }
}

if speaks {
    guard let text = readLine(), !text.isEmpty else { Speaker.end() }
    let speaker = Speaker()
    speaker.say(text, expected: localeId.isEmpty ? Locale.preferredLanguages.first ?? "en" : localeId, to: file)
    // The app went away, or wants silence: nobody is left talking.
    Thread.detachNewThread {
        while readLine() != nil {}
        exit(0)
    }
    while true { try? await Task.sleep(nanoseconds: 3_600_000_000_000) }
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

    func stop() {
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

/// How long the sound drops for a pause between words: longer than a comma, shorter than the
/// app's SILENCE, which ends the phrase.
let PAUSE = 0.5

/// The same pause between the recognizer's word times, which run a little into it: a pause of
/// 0.8 s left 0.6 s or more between them, a comma less than 0.3 s (experiments section 61).
let WORD_GAP = 0.4

/// Where the sound pauses, in seconds of the audio given to the recognizer. The recognizer's word
/// times show most pauses too, also in noise that hides them here, but sometimes count a pause in
/// the word after it: pausesIn takes either.
final class Pauses: @unchecked Sendable {
    private let lock = NSLock()
    private var now = 0.0
    /// The voice's level, in dBFS: it falls slowly, so one loud noise does not make the rest quiet.
    private var voice: Float = -50
    /// The levels of the last 5 s: the quietest tenth is the room's noise.
    private var recent: [(at: Double, db: Float)] = []
    private var quietSince: Double?
    private var spans: [(from: Double, to: Double)] = []

    func heard(_ db: Float, for seconds: Double) {
        lock.withLock {
            let start = now
            now += seconds
            voice = max(db, voice - 3 * Float(seconds), -50)
            recent.append((now, db))
            recent.removeFirst(recent.firstIndex { $0.at > now - 5 } ?? 0)
            let room = recent.map(\.db).sorted()[recent.count / 10]
            // 20 dB under the voice, or down to the room's noise where that is louder.
            if db < min(max(voice - 20, room + 4), voice - 6) {
                if quietSince == nil { quietSince = start }
                return
            }
            if let q = quietSince, start - q >= PAUSE {
                spans.append((q, start))
                if spans.count > 200 { spans.removeFirst(100) }
            }
            quietSince = nil
        }
    }

    /// Nobody is speaking now.
    var quiet: Bool { lock.withLock { quietSince.map { now - $0 >= 0.25 } ?? false } }

    /// The sound paused after `from` and before `to`.
    func between(_ from: Double, _ to: Double) -> Bool {
        lock.withLock { spans.contains { $0.from >= from && $0.to <= to } }
    }
}
let pauses = Pauses()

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
    /// Whether somebody was speaking at the last look: told when it changes.
    var talking = false

    /// How loud the input is, from -60 dBFS (0) to 0 dBFS (1): the HUD shows it, so the user
    /// sees whether the microphone hears them.
    func meter(_ buffer: AVAudioPCMBuffer) {
        guard let samples = buffer.floatChannelData?[0], buffer.frameLength > 0 else { return }
        var sum: Float = 0
        for i in 0..<Int(buffer.frameLength) { sum += samples[i] * samples[i] }
        let rms = (sum / Float(buffer.frameLength)).squareRoot()
        let db = 20 * log10(max(rms, 1e-7))
        pauses.heard(db, for: Double(buffer.frameLength) / buffer.format.sampleRate)
        if talking == pauses.quiet {
            talking.toggle()
            emit(talking ? "talking" : "quiet")
        }
        guard Date().timeIntervalSince(lastLevel) >= 0.08 else { return }
        lastLevel = Date()
        // Below -120 dBFS no microphone hears a room, however quiet: it is muted or at zero.
        // Every channel: an interface may carry the microphone on another one than the first.
        if isDigitalSilence(buffer) {
            emit("silent")
            return
        }
        emit("level", String(format: "%.2f", min(max((db + 60) / 60, 0), 1)))
    }

    /// Every channel below -120 dBFS (RMS 1e-6): a quiet room measured -70 dBFS on file and
    /// still sends levels (experiments section 47).
    func isDigitalSilence(_ buffer: AVAudioPCMBuffer) -> Bool {
        guard let channels = buffer.floatChannelData else { return false }
        let n = Int(buffer.frameLength)
        for c in 0..<Int(buffer.format.channelCount) {
            var sum: Float = 0
            for i in 0..<n { sum += channels[c][i] * channels[c][i] }
            if (sum / Float(n)).squareRoot() >= 1e-6 { return false }
        }
        return true
    }

    func feed(_ buffer: AVAudioPCMBuffer) {
        if gain != 1, let channels = buffer.floatChannelData {
            for c in 0..<Int(buffer.format.channelCount) {
                for i in 0..<Int(buffer.frameLength) {
                    channels[c][i] = min(max(channels[c][i] * gain, -1), 1)
                }
            }
        }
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
/// SpeechTranscriber does not (virtual machines, some older Macs). --engine dictation asks for the
/// dictation model: on macOS 27.4 SpeechTranscriber gave no result until the input ended, so
/// always mode never saw a phrase settle (experiments section 51).
let module: any SpeechModule
let locale: Locale
if engine != "dictation", SpeechTranscriber.isAvailable,
   let l = await SpeechTranscriber.supportedLocale(equivalentTo: wanted) {
    locale = l
    module = SpeechTranscriber(
        locale: l,
        transcriptionOptions: [],
        reportingOptions: [.volatileResults],
        attributeOptions: [.audioTimeRange]
    )
} else if let l = await DictationTranscriber.supportedLocale(equivalentTo: wanted) {
    locale = l
    var preset = DictationTranscriber.Preset.progressiveShortDictation
    preset.attributeOptions.insert(.audioTimeRange)
    module = DictationTranscriber(locale: l, preset: preset)
} else {
    fail(code: "speech_language", ["language": wanted.identifier])
}
emit("engine", "\(module is SpeechTranscriber ? "speech" : "dictation") \(locale.identifier)")

// The language model comes with macOS but may still have to be downloaded once, and only for a
// language the app has reserved (an app gets a few: AssetInventory.maximumReservedLocales).
let language = Locale.current.localizedString(forIdentifier: locale.identifier) ?? locale.identifier
if await AssetInventory.status(forModules: [module]) != .installed,
   let request = try? await AssetInventory.assetInstallationRequest(supporting: [module]) {
    _ = try? await AssetInventory.reserve(locale: locale)
    emit("status", code: "speech_download", ["language": language])
    do {
        let request = try await AssetInventory.assetInstallationRequest(supporting: [module]) ?? request
        try await request.downloadAndInstall()
    } catch {
        fail(code: "speech_download_failed", ["language": language, "detail": error.localizedDescription])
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

/// The results so far: how many, and where the last recognized word ends in the audio.
final class Spoken: @unchecked Sendable {
    private let lock = NSLock()
    private var results = 0
    private var end: CMTime?
    func heard(_ text: AttributedString) {
        let e = text.runs.compactMap { $0.audioTimeRange?.end }.max()
        lock.withLock {
            results += 1
            if let e { end = e }
        }
    }
    var state: (results: Int, end: CMTime?) { lock.withLock { (results, end) } }
}
let spoken = Spoken()

/// The characters of a phrase (its spaces at the start not counted) where a word starts after a
/// pause.
func pausesIn(_ text: AttributedString) -> [Int] {
    var found: [Int] = []
    var at = 0
    var previous: CMTimeRange?
    for run in text.runs {
        let part = String(text[run.range].characters)
        if let time = run.audioTimeRange, let word = part.firstIndex(where: \.isLetter) {
            if let previous, time.start.seconds - previous.end.seconds >= WORD_GAP
                || pauses.between(previous.start.seconds, time.end.seconds) {
                found.append(at + part[..<word].unicodeScalars.count)
            }
            previous = time
        }
        at += part.unicodeScalars.count
    }
    let spaces = String(text.characters).prefix(while: \.isWhitespace).unicodeScalars.count
    return found.map { $0 - spaces }
}

func say(_ text: AttributedString, final: Bool) {
    spoken.heard(text)
    let t = String(text.characters).trimmingCharacters(in: .whitespacesAndNewlines)
    if !t.isEmpty { emit(final ? "final" : "partial", t, pauses: final ? pausesIn(text) : []) }
}

/// Settles the phrase so far. Not while someone is speaking: a word being spoken has no result
/// yet, and settling lost it, so "Computer, apri le note" a moment after other talk came out as
/// "apri le note" (experiments section 58). It waits for the pause, or for a new word, and then
/// the phrase goes on. Among other voices it is never quiet: it waits 1.5 s at most, since a word
/// comes out about 1.3 s after it starts (experiments section 61).
func flush() async {
    let before = spoken.state
    for _ in 0..<30 where !pauses.quiet {
        try? await Task.sleep(nanoseconds: 50_000_000)
        if spoken.state.results != before.results { return }
    }
    guard spoken.state.results == before.results else { return }
    try? await analyzer.finalize(through: before.end)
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
do { try await analyzer.start(inputSequence: stream) } catch { fail(code: "speech_not_started", ["detail": error.localizedDescription]) }
commands.onFlush = { Task { await flush() } }

if let file {
    // Tests: the file plays at its own pace, as if spoken. Then listening waits for "stop", or
    // ends by itself 4 s later, time for the app to settle the last phrase (its SILENCE and
    // a flush): each file is one listening, so the next file plays in the next one.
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
    Task {
        try? await Task.sleep(nanoseconds: 4_000_000_000)
        commands.stop()
    }
    await commands.waitForStop()
} else {
    emit("stage", "asking for the microphone")
    // macOS asks the user now: a status, so the app waits for them (its OPEN_LIMIT does not run
    // while the helper is busy) and the HUD says what to do.
    if AVCaptureDevice.authorizationStatus(for: .audio) == .notDetermined {
        emit("status", code: "mic_ask")
    }
    guard await AVCaptureDevice.requestAccess(for: .audio) else {
        fail(code: "mic_denied")
    }
    // Allowed: if the microphone still does not open, the app knows it is not the permission.
    emit("note", code: "mic_allowed")
    let mic = Mic()
    let opened: String
    do { opened = try mic.start() } catch {
        if error is Mic.NoMicrophone { fail(code: "mic_none") }
        fail(code: "mic_not_started", ["detail": error.localizedDescription])
    }
    commands.opened()
    emit("ready", opened)
    await commands.waitForStop()
    mic.stop()
}

emit("stage", "finishing")
sink.finish()
try? await analyzer.finalizeAndFinishThroughEndOfInput()
await results.value
emit("done")
