# caption

Turn a video URL into a timestamped `.srt` subtitle file, transcribed entirely on your Mac.

```sh
caption "https://www.youtube.com/watch?v=jNQXAC9IVRw"
# → Me at the zoo.srt
```

`caption` downloads the audio with [yt-dlp](https://github.com/yt-dlp/yt-dlp) and transcribes it with Apple's on-device speech model ([SpeechTranscriber](https://developer.apple.com/documentation/speech/speechtranscriber)). Your audio is never sent to a transcription service.

## Install

```sh
brew install pranav-singhal/tap/caption
```

Or build from source with the Xcode command line tools and Rust installed:

```sh
cargo install --git https://github.com/pranav-singhal/caption
```

A source build also needs `yt-dlp` and `ffmpeg` on your `PATH` (`brew install yt-dlp ffmpeg`).

## Requirements

- macOS 26 (Tahoe) or later
- `yt-dlp` and `ffmpeg` (Homebrew installs both)

## Usage

```
caption [OPTIONS] <URL>

Arguments:
  <URL>  Video URL: YouTube, or any other site yt-dlp supports

Options:
  -o, --output <OUTPUT>                Output .srt path (default: "<video title>.srt" in the current directory)
  -l, --locale <LOCALE>                Spoken language, as a locale identifier [default: en-US]
      --max-cue-secs <MAX_CUE_SECS>    Longest subtitle cue, in seconds [default: 6]
      --max-cue-chars <MAX_CUE_CHARS>  Longest subtitle cue, in characters (wrapped onto two lines) [default: 84]
      --keep-audio                     Keep the downloaded audio next to the .srt file
```

Examples:

```sh
caption "<url>" -o talk.srt          # choose the output file
caption "<url>" -l en-GB             # British English
caption "<url>" --max-cue-secs 4     # shorter subtitle lines
```

## Network use and privacy

| Step | Network |
|---|---|
| Downloading the audio (yt-dlp) | Fetches the video from its site |
| First use of a language | macOS downloads Apple's speech model for that language once |
| Transcription | None: runs on-device |
| Writing the `.srt` file | None |

The downloaded audio goes to a temporary folder and is deleted when `caption` finishes, unless you pass `--keep-audio`.

## How it works

1. yt-dlp extracts the audio track as `.m4a`.
2. A small Swift helper, compiled at build time and embedded in the `caption` binary, runs `SpeechAnalyzer` with a `SpeechTranscriber` module and prints each recognized word with its start and end time.
3. The Rust code groups words into subtitle cues, starting a new cue at a phrase end, a pause longer than one second, a sentence end, or the duration and length limits, and writes SRT.

To transcribe audio files you already have, see [yap](https://github.com/finnvoor/yap), which uses the same Apple speech model.

## License

[MIT](LICENSE)
