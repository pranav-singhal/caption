---
name: caption
description: Turn a YouTube video, podcast, lecture, talk, meeting recording, or any audio/video URL or local media file into a timestamped text transcript, transcribed locally on the user's Mac by Apple's on-device speech model, so you can read, summarize, quote, or answer questions about it without spending tokens or API calls on transcription. Use when the user shares a video or podcast link or a media file and asks what it says, wants a summary, notes, quotes or timestamps, or wants its content as context. Requires macOS 26 or later.
---

# caption: video and audio to transcript

`caption` runs on the user's Mac. It downloads the audio with yt-dlp (or reads a local file with ffmpeg) and transcribes it with Apple's on-device speech model. Transcription makes no API calls and spends no tokens; only reading the transcript uses context. Audio never leaves the machine, apart from the download from the source site.

## 1. Check that it is available

```sh
command -v caption || sw_vers -productVersion
```

If `caption` is missing, it needs macOS 26 or later. Ask the user before installing it with `brew install pranav-singhal/tap/caption`, which also installs yt-dlp and ffmpeg. It does not run on Linux or Windows.

## 2. Transcribe

```sh
caption "<url-or-file>" -f txt -o /tmp/caption-<short-name>.txt
```

- Always quote the URL.
- `-f txt` writes compact paragraphs, each starting with an `[m:ss]` marker. Use `-f srt` only when the user wants a subtitle file.
- stdout is the output file's path. stderr carries a few status lines and any error.
- Speed: a 15-minute talk takes about 40 seconds including the download. For recordings longer than an hour, use a long command timeout (10 minutes or more) or run the command in the background.
- Language: the default is `en-US`. For other languages, pass `-l <locale>`, for example `-l hi-IN` or `-l es-ES`. `caption --list-locales` lists the supported locales and marks the installed ones. The first run in a new language downloads Apple's model for it once.

## 3. Read the transcript without wasting context

Speech runs about 150 words a minute, so an hour of audio is roughly 9,000 words (about 12,000 tokens).

1. Check the size first: `wc -w /tmp/caption-<short-name>.txt`.
2. Up to about 15,000 words, read the whole file.
3. For longer files, search before reading: `grep -n -i "<topic>" <file>`, then read only the matching line ranges. Each line is one paragraph. For a full summary of a very long recording, summarize it in sections, or hand sections to subagents if your environment has them.
4. Cite times from the `[m:ss]` markers. For a YouTube link, a time is `<url>&t=<seconds>s`.

## Accuracy

This is automatic speech recognition. Names, jargon, and acronyms can be misheard (for example "Reed College" may come out as "Read College"). There are no speaker labels. Treat quotes as close but not verbatim, and say so when exact wording matters.

## Errors

- `yt-dlp failed`: the video is private, age-restricted, region-locked, or DRM-protected (Spotify, Netflix). Ask the user for a downloaded file.
- `Sign in to confirm you're not a bot`: YouTube is temporarily blocking downloads from this network, or the video is age-restricted (`Sign in to confirm your age`). Do not retry in a loop. Tell the user, and ask before using their browser's cookies: if they agree and are signed in to YouTube in that browser, add `--cookies-from-browser chrome` (or `safari`, `firefox`…). macOS may ask them for their password. Otherwise suggest trying again later or giving you the media file.
- `no speech was recognised`: the audio is music or silence, or the locale is wrong.
- `locale ... is not supported`: choose one from `caption --list-locales`.
- `ffmpeg could not read the audio`: the local file is not valid audio or video.
