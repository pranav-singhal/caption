// apple-transcribe <audio-file> <locale>
// apple-transcribe --list-locales
//
// Transcribes an audio file on-device with Apple's SpeechTranscriber (macOS 26+).
// stdout: one line per token as "start\tend\ttext" (seconds), and an empty line
// after each phrase. Errors go to stderr, and so does progress unless the
// CAPTION_PROGRESS environment variable is "0".

import AVFoundation
import Foundation
import Speech

struct Failure: Error, CustomStringConvertible {
    let description: String
    init(_ description: String) { self.description = description }
}

func log(_ message: String) {
    FileHandle.standardError.write(Data((message + "\n").utf8))
}

func clock(_ seconds: Double) -> String {
    let s = Int(seconds)
    return String(format: "%d:%02d:%02d", s / 3600, (s / 60) % 60, s % 60)
}

@main
struct AppleTranscribe {
    static func main() async {
        do {
            try await run()
        } catch {
            log("apple-transcribe: \(error)")
            exit(1)
        }
    }

    static func run() async throws {
        let args = CommandLine.arguments
        if args.count == 2 && args[1] == "--list-locales" {
            let installed = Set(await SpeechTranscriber.installedLocales.map { $0.identifier(.bcp47) })
            let ids = await SpeechTranscriber.supportedLocales.map { $0.identifier(.bcp47) }.sorted()
            for id in ids { print(installed.contains(id) ? "\(id)\t(installed)" : id) }
            return
        }
        guard args.count == 3 else { throw Failure("usage: apple-transcribe <audio-file> <locale>") }
        let progress = ProcessInfo.processInfo.environment["CAPTION_PROGRESS"] != "0"

        let requested = Locale(identifier: args[2])
        guard let locale = await SpeechTranscriber.supportedLocale(equivalentTo: requested) else {
            throw Failure("locale \(args[2]) is not supported by SpeechTranscriber")
        }

        let transcriber = SpeechTranscriber(
            locale: locale,
            transcriptionOptions: [],
            reportingOptions: [],
            attributeOptions: [.audioTimeRange]
        )

        if let request = try await AssetInventory.assetInstallationRequest(supporting: [transcriber]) {
            log("Downloading Apple speech model for \(locale.identifier) (one time)…")
            try await request.downloadAndInstall()
        }

        let file = try AVAudioFile(forReading: URL(fileURLWithPath: args[1]))
        let duration = Double(file.length) / file.processingFormat.sampleRate
        let analyzer = SpeechAnalyzer(modules: [transcriber])

        let reader = Task {
            for try await result in transcriber.results {
                var lines = ""
                for run in result.text.runs {
                    guard let range = run.audioTimeRange else { continue }
                    let text = String(result.text[run.range].characters)
                        .replacingOccurrences(of: "\t", with: " ")
                        .replacingOccurrences(of: "\n", with: " ")
                    if text.trimmingCharacters(in: .whitespaces).isEmpty { continue }
                    lines += "\(range.start.seconds)\t\(range.end.seconds)\t\(text)\n"
                }
                print(lines)
                if progress {
                    FileHandle.standardError.write(Data(
                        "\r  transcribed \(clock(result.range.end.seconds)) / \(clock(duration))".utf8))
                }
            }
            if progress { FileHandle.standardError.write(Data("\n".utf8)) }
        }

        if let last = try await analyzer.analyzeSequence(from: file) {
            try await analyzer.finalizeAndFinish(through: last)
        } else {
            await analyzer.cancelAndFinishNow()
        }
        try await reader.value
    }
}
