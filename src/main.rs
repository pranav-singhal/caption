//! `caption <url>`: downloads the audio with yt-dlp, transcribes it on-device
//! with Apple's SpeechTranscriber, and writes a timestamped .srt file.

use anyhow::{Context, Result, bail};
use clap::Parser;
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// Swift helper compiled by build.rs.
const HELPER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/apple-transcribe"));

/// Turn a video URL into a timestamped .srt file, transcribed on-device.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Video URL: YouTube, or any other site yt-dlp supports.
    url: String,

    /// Output .srt path (default: "<video title>.srt" in the current directory).
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Spoken language, as a locale identifier.
    #[arg(short, long, default_value = "en-US")]
    locale: String,

    /// Longest subtitle cue, in seconds.
    #[arg(long, default_value_t = 6.0)]
    max_cue_secs: f64,

    /// Longest subtitle cue, in characters (wrapped onto two lines).
    #[arg(long, default_value_t = 84)]
    max_cue_chars: usize,

    /// Keep the downloaded audio next to the .srt file.
    #[arg(long)]
    keep_audio: bool,
}

struct Token {
    start: f64,
    end: f64,
    text: String,
}

struct Cue {
    start: f64,
    end: f64,
    text: String,
}

fn main() -> Result<()> {
    let args = Args::parse();

    let work = std::env::temp_dir().join(format!("caption-{}", std::process::id()));
    fs::create_dir_all(&work)?;
    let result = run(&args, &work);
    let _ = fs::remove_dir_all(&work);
    result
}

fn run(args: &Args, work: &Path) -> Result<()> {
    eprintln!("Downloading audio…");
    let audio = download_audio(&args.url, work)?;
    let title = audio.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let output = args.output.clone().unwrap_or_else(|| PathBuf::from(format!("{title}.srt")));

    eprintln!("Transcribing \"{title}\" on-device ({})…", args.locale);
    let phrases = transcribe(&audio, &args.locale)?;
    let cues = build_cues(&phrases, args.max_cue_secs, args.max_cue_chars);
    if cues.is_empty() {
        bail!("no speech was recognised");
    }

    fs::write(&output, to_srt(&cues)).with_context(|| format!("writing {}", output.display()))?;
    if args.keep_audio {
        let kept = output.with_extension("m4a");
        fs::copy(&audio, &kept)?;
        eprintln!("Audio kept at {}", kept.display());
    }
    eprintln!("Wrote {} cues to {}", cues.len(), output.display());
    Ok(())
}

/// Downloads the best audio track as .m4a and returns its path.
fn download_audio(url: &str, work: &Path) -> Result<PathBuf> {
    let template = work.join("%(title).200B.%(ext)s");
    let path_file = work.join("downloaded-path.txt");
    let status = Command::new("yt-dlp")
        .args(["--no-playlist", "-x", "--audio-format", "m4a", "--no-warnings", "-q", "--progress"])
        .args(["--print-to-file", "after_move:filepath"])
        .arg(&path_file)
        .arg("-o")
        .arg(&template)
        .arg(url)
        .stdout(Stdio::null())
        .status()
        .context("failed to run yt-dlp; install it with `brew install yt-dlp`")?;
    if !status.success() {
        bail!("yt-dlp failed for {url}");
    }
    let path = fs::read_to_string(&path_file).unwrap_or_default().trim().to_owned();
    if path.is_empty() || !Path::new(&path).exists() {
        bail!("yt-dlp did not report a downloaded file");
    }
    Ok(PathBuf::from(path))
}

/// Runs the Swift helper and parses its token stream into phrases.
fn transcribe(audio: &Path, locale: &str) -> Result<Vec<Vec<Token>>> {
    let helper = install_helper()?;
    let out = Command::new(&helper)
        .arg(audio)
        .arg(locale)
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("failed to run {}", helper.display()))?;
    if !out.status.success() {
        bail!("Apple transcription failed");
    }

    let mut phrases = vec![Vec::new()];
    for line in String::from_utf8(out.stdout)?.lines() {
        let mut fields = line.splitn(3, '\t');
        match (fields.next(), fields.next(), fields.next()) {
            (Some(start), Some(end), Some(text)) => phrases.last_mut().unwrap().push(Token {
                start: start.parse()?,
                end: end.parse()?,
                text: text.to_owned(),
            }),
            _ => phrases.push(Vec::new()),
        }
    }
    phrases.retain(|p| !p.is_empty());
    Ok(phrases)
}

/// Writes the embedded helper to the user cache directory once per build.
fn install_helper() -> Result<PathBuf> {
    let hash = HELPER.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3));
    let dir = PathBuf::from(std::env::var("HOME")?).join("Library/Caches/caption");
    let path = dir.join(format!("apple-transcribe-{hash:016x}"));
    if !path.exists() {
        fs::create_dir_all(&dir)?;
        let tmp = path.with_extension("tmp");
        fs::File::create(&tmp)?.write_all(HELPER)?;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))?;
        fs::rename(&tmp, &path)?;
    }
    Ok(path)
}

/// Groups word tokens into subtitle cues, breaking at phrase ends, pauses,
/// sentence ends, and the duration and length limits.
fn build_cues(phrases: &[Vec<Token>], max_secs: f64, max_chars: usize) -> Vec<Cue> {
    let mut cues = Vec::new();
    for phrase in phrases {
        let mut cue: Option<Cue> = None;
        for token in phrase {
            if let Some(c) = &cue {
                let next_len = c.text.len() + token.text.len();
                let pause = token.start - c.end > 1.0;
                if pause || token.end - c.start > max_secs || next_len > max_chars {
                    cues.push(cue.take().unwrap());
                }
            }
            let c = cue.get_or_insert(Cue { start: token.start, end: token.end, text: String::new() });
            c.text.push_str(&token.text);
            c.end = token.end;
            let sentence_end = c.text.trim_end().ends_with(['.', '?', '!']);
            if sentence_end && c.text.trim().len() >= max_chars / 3 {
                cues.push(cue.take().unwrap());
            }
        }
        cues.extend(cue);
    }
    for c in &mut cues {
        c.text = wrap(c.text.split_whitespace().collect::<Vec<_>>().join(" "), 42);
    }
    cues.retain(|c| !c.text.is_empty());
    cues
}

/// Splits text longer than `width` onto two lines at the space nearest the middle.
fn wrap(text: String, width: usize) -> String {
    if text.len() <= width {
        return text;
    }
    let mid = text.len() / 2;
    match text.match_indices(' ').map(|(i, _)| i).min_by_key(|i| i.abs_diff(mid)) {
        Some(i) => format!("{}\n{}", &text[..i], &text[i + 1..]),
        None => text,
    }
}

fn to_srt(cues: &[Cue]) -> String {
    let mut out = String::new();
    for (i, c) in cues.iter().enumerate() {
        out += &format!("{}\n{} --> {}\n{}\n\n", i + 1, timestamp(c.start), timestamp(c.end), c.text);
    }
    out
}

fn timestamp(secs: f64) -> String {
    let ms = (secs.max(0.0) * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tok(start: f64, end: f64, text: &str) -> Token {
        Token { start, end, text: text.to_owned() }
    }

    #[test]
    fn timestamp_formats_hours_minutes_seconds_millis() {
        assert_eq!(timestamp(0.0), "00:00:00,000");
        assert_eq!(timestamp(3725.4567), "01:02:05,457");
        assert_eq!(timestamp(-1.0), "00:00:00,000");
    }

    #[test]
    fn wrap_splits_long_text_at_the_space_nearest_the_middle() {
        assert_eq!(wrap("short line".into(), 42), "short line");
        let wrapped = wrap("Cool thing about these guys, is that they have really long".into(), 42);
        assert_eq!(wrapped, "Cool thing about these guys,\nis that they have really long");
    }

    #[test]
    fn cues_break_at_phrase_ends_and_pauses() {
        let phrases = vec![
            vec![tok(0.0, 0.5, "Hello"), tok(0.5, 1.0, " there"), tok(3.0, 3.5, " friend")],
            vec![tok(4.0, 4.5, "Next"), tok(4.5, 5.0, " phrase")],
        ];
        let cues = build_cues(&phrases, 6.0, 84);
        let texts: Vec<_> = cues.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["Hello there", "friend", "Next phrase"]);
        assert_eq!((cues[1].start, cues[1].end), (3.0, 3.5));
    }

    #[test]
    fn cues_respect_the_duration_limit() {
        let words: Vec<_> = (0..10).map(|i| tok(i as f64, i as f64 + 0.9, " word")).collect();
        let cues = build_cues(&[words], 3.0, 84);
        assert!(cues.iter().all(|c| c.end - c.start <= 3.0));
        assert_eq!(cues.iter().map(|c| c.text.split(' ').count()).sum::<usize>(), 10);
    }

    #[test]
    fn cues_end_at_a_sentence_once_long_enough() {
        let phrase = vec![
            tok(0.0, 0.5, "This is a complete sentence."),
            tok(0.5, 1.0, " And another one."),
        ];
        let texts: Vec<_> = build_cues(&[phrase], 6.0, 84).into_iter().map(|c| c.text).collect();
        assert_eq!(texts, ["This is a complete sentence.", "And another one."]);
    }

    #[test]
    fn srt_numbers_cues_from_one() {
        let cues = [Cue { start: 1.02, end: 3.42, text: "Hi".into() }];
        assert_eq!(to_srt(&cues), "1\n00:00:01,020 --> 00:00:03,420\nHi\n\n");
    }
}
