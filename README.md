# caption

Turn a video, podcast or lecture into a timestamped transcript, transcribed entirely on your Mac.

```sh
caption "https://www.youtube.com/watch?v=jNQXAC9IVRw"          # → Me at the zoo.srt
caption "https://www.youtube.com/watch?v=UF8uR6Z6KLc" -f txt   # → compact transcript for AI agents
caption lecture.mp4                                            # local audio or video files work too
```

`caption` gets the audio with [yt-dlp](https://github.com/yt-dlp/yt-dlp) (or ffmpeg for local files) and transcribes it with Apple's on-device speech model ([SpeechTranscriber](https://developer.apple.com/documentation/speech/speechtranscriber)). Your audio is never sent to a transcription service. A 15-minute talk takes about 40 seconds, download included.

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
caption [OPTIONS] [INPUT]

Arguments:
  [INPUT]  URL (YouTube, podcast or any other site yt-dlp supports) or a local audio/video file

Options:
  -f, --format <FORMAT>                      Output format: srt subtitles, or txt paragraphs with [m:ss] markers (compact, for AI agents) [default: srt] [possible values: srt, txt]
  -o, --output <OUTPUT>                      Output path, or "-" for stdout (default: "<title>.<format>" in the current directory)
  -l, --locale <LOCALE>                      Spoken language, as a locale identifier (see --list-locales) [default: en-US]
      --max-cue-secs <MAX_CUE_SECS>          Longest subtitle cue, in seconds [default: 6]
      --max-cue-chars <MAX_CUE_CHARS>        Longest subtitle cue, in characters (wrapped onto two lines) [default: 84]
      --max-paragraph-secs <MAX_PARAGRAPH_SECS>  Longest txt paragraph, in seconds [default: 60]
      --keep-audio                           Keep the extracted audio (.m4a) next to the output file
      --cookies-from-browser <BROWSER[:PROFILE]>  Download with the cookies of a browser you're signed in with, for sites that ask you to sign in (passed to yt-dlp; URLs only)
      --list-locales                         List the locales Apple's on-device speech model supports, then exit
  -v, --verbose                              Show yt-dlp's and ffmpeg's full output
```

Examples:

```sh
caption "<url>" -o talk.srt          # choose the output file
caption "<url>" -f txt -o -          # print a compact transcript to stdout
caption "<url>" -l hi-IN             # Hindi; see caption --list-locales
caption podcast.mp3 -f txt           # local file
```

When it runs without a terminal (for example under an AI agent), `caption` hides progress bars and prints only a few status lines on stderr and the output path on stdout.

### "Sign in to confirm you're not a bot"

YouTube sometimes refuses downloads that aren't signed in, and always does for age-restricted videos. Sign in to YouTube in your browser, then let `caption` use that browser's cookies:

```sh
caption "<url>" --cookies-from-browser chrome               # or safari, firefox, brave, edge…
caption "<url>" --cookies-from-browser "chrome:Profile 1"   # a specific browser profile
```

macOS may ask for your password so yt-dlp can decrypt Chrome's cookies; for Safari, your terminal needs Full Disk Access. The downloads then count as your account's, and YouTube can restrict accounts that download a lot, so use this only when you need it.

## Use with AI agents

The `txt` format is built for giving an agent the content of a video: one paragraph per idea, each starting with an `[m:ss]` time, with no subtitle numbering. It is about 40% smaller than the same transcript as SRT. Transcription runs locally, so it costs no tokens; the agent only pays to read the result.

This repo includes an [Agent Skill](skills/caption/SKILL.md) that teaches agents when and how to use `caption` and how to read long transcripts efficiently. Install it in Claude Code, Cursor, Codex, Grok, OpenCode and other agents that support skills with:

```sh
npx skills add pranav-singhal/caption
```

Or copy `skills/caption/` into your agent's skills folder, for example `~/.claude/skills/caption/` for Claude Code.

## Network use and privacy

| Step | Network |
|---|---|
| Downloading the audio (yt-dlp, URLs only) | Fetches the video from its site; with `--cookies-from-browser`, signed in as you |
| First use of a language | macOS downloads Apple's speech model for that language once |
| Transcription | None: runs on-device |
| Writing the `.srt` file | None |

The downloaded audio goes to a temporary folder and is deleted when `caption` finishes, unless you pass `--keep-audio`.

## How it works

1. yt-dlp extracts the audio track as `.m4a` (ffmpeg does this for local files).
2. A small Swift helper, compiled at build time and embedded in the `caption` binary, runs `SpeechAnalyzer` with a `SpeechTranscriber` module and prints each recognized word with its start and end time.
3. The Rust code groups words into subtitle cues, starting a new cue at a phrase end, a pause longer than one second, a sentence end, or the duration and length limits. It writes the cues as SRT, or joins them into timestamped paragraphs for `txt`.

To transcribe audio files you already have, see [yap](https://github.com/finnvoor/yap), which uses the same Apple speech model.

## License

[MIT](LICENSE)
