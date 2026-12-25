//! `caption <url-or-file>`: gets the audio (yt-dlp for URLs, ffmpeg for local
//! files), transcribes it on-device with Apple's SpeechTranscriber, and writes
//! a timestamped .srt file or a compact .txt transcript.

use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use std::{
    fs,
    io::{BufRead, BufReader, IsTerminal, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// Swift helper compiled by build.rs.
const HELPER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/apple-transcribe"));

/// Transcribe a video or audio URL, or a local file, on-device with Apple's speech model.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// URL (YouTube, podcast or any other site yt-dlp supports) or a local audio/video file.
    #[arg(required_unless_present = "list_locales")]
    input: Option<String>,

    /// Output format: srt subtitles, or txt paragraphs with [m:ss] markers (compact, for AI agents).
    #[arg(short, long, value_enum, default_value_t = Format::Srt)]
    format: Format,

    /// Output path, or "-" for stdout (default: "<title>.<format>" in the current directory).
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Spoken language, as a locale identifier (see --list-locales).
    #[arg(short, long, default_value = "en-US")]
    locale: String,

    /// Longest subtitle cue, in seconds.
    #[arg(long, default_value_t = 6.0)]
    max_cue_secs: f64,

    /// Longest subtitle cue, in characters (wrapped onto two lines).
    #[arg(long, default_value_t = 84)]
    max_cue_chars: usize,

    /// Longest txt paragraph, in seconds.
    #[arg(long, default_value_t = 60.0)]
    max_paragraph_secs: f64,

    /// Keep the extracted audio (.m4a) next to the output file.
    #[arg(long)]
    keep_audio: bool,

    /// Download with the cookies of a browser you're signed in with, for sites that ask you to
    /// sign in, e.g. chrome, safari, firefox or "chrome:Profile 1" (passed to yt-dlp; URLs only).
    #[arg(long, value_name = "BROWSER[:PROFILE]")]
    cookies_from_browser: Option<String>,

    /// List the locales Apple's on-device speech model supports, then exit.
    #[arg(long)]
    list_locales: bool,

    /// Show yt-dlp's and ffmpeg's full output.
    #[arg(short, long)]
    verbose: bool,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Format {
    Srt,
    Txt,
}

impl Format {
    fn extension(self) -> &'static str {
        match self {
            Format::Srt => "srt",
            Format::Txt => "txt",
        }
    }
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
    if args.list_locales {
        let status = Command::new(install_helper()?).arg("--list-locales").status()?;
        std::process::exit(status.code().unwrap_or(1));
    }

    let work = std::env::temp_dir().join(format!("caption-{}", std::process::id()));
    fs::create_dir_all(&work)?;
    let result = run(&args, &work);
    let _ = fs::remove_dir_all(&work);
    result
}

fn run(args: &Args, work: &Path) -> Result<()> {
    let input = args.input.as_deref().expect("clap requires input unless --list-locales");
    let interactive = std::io::stderr().is_terminal();

    let (audio, title) = if Path::new(input).is_file() {
        eprintln!("Extracting audio from {input}…");
        extract_audio(Path::new(input), work, interactive, args.verbose)?
    } else {
        eprintln!("Looking up {input} (this can take a few seconds)…");
        download_audio(input, work, args.cookies_from_browser.as_deref(), interactive, args.verbose)?
    };

    eprintln!("Transcribing \"{title}\" on-device ({})…", args.locale);
    let phrases = transcribe(&audio, &args.locale, interactive)?;
    let cues = build_cues(&phrases, args.max_cue_secs, args.max_cue_chars);
    if cues.is_empty() {
        bail!("no speech was recognised");
    }

    let body = match args.format {
        Format::Srt => to_srt(&cues),
        Format::Txt => to_txt(&cues, &title, input, &args.locale, args.max_paragraph_secs),
    };

    let output = args
        .output
        .clone()
        .unwrap_or_else(|| PathBuf::from(format!("{title}.{}", args.format.extension())));
    if output.as_os_str() == "-" {
        std::io::stdout().write_all(body.as_bytes())?;
        return Ok(());
    }

    fs::write(&output, body).with_context(|| format!("writing {}", output.display()))?;
    if args.keep_audio {
        let kept = output.with_extension("m4a");
        fs::copy(&audio, &kept)?;
        eprintln!("Audio kept at {}", kept.display());
    }
    eprintln!("Wrote {} ({} cues, {})", output.display(), cues.len(), clock(cues.last().unwrap().end));
    println!("{}", output.display());
    Ok(())
}

/// Downloads the best audio track as .m4a and returns its path and title.
/// Progress goes to stderr (yt-dlp's stdout is redirected there too), so
/// stdout stays clean for `-o -`.
fn download_audio(
    url: &str,
    work: &Path,
    cookies_from_browser: Option<&str>,
    progress: bool,
    verbose: bool,
) -> Result<(PathBuf, String)> {
    let template = work.join("%(title).200B.%(ext)s");
    let path_file = work.join("downloaded-path.txt");
    let mut cmd = Command::new("yt-dlp");
    cmd.args(["--no-playlist", "-x", "--audio-format", "m4a"]);
    // With --verbose, yt-dlp's own log names each step instead.
    if !verbose {
        // --print implies --quiet and --simulate; --no-simulate keeps the download.
        cmd.args(["--no-warnings", "--no-simulate"])
            .args(["-O", r#"video:Found "%(title)s" by %(channel,uploader|an unknown channel)s (%(duration>%H:%M:%S|unknown length)s)"#])
            .args(["-O", "video:Downloading audio (%(filesize,filesize_approx|unknown size)#DB)…"])
            .args(["-O", "post_process:Converting audio to m4a…"])
            .args(progress.then_some("--progress"));
    }
    if let Some(browser) = cookies_from_browser {
        cmd.args(["--cookies-from-browser", browser]);
    }
    let mut child = cmd
        .args(["--print-to-file", "after_move:filepath"])
        .arg(&path_file)
        .arg("-o")
        .arg(&template)
        .arg(url)
        .stdout(Stdio::from(std::io::stderr()))
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to run yt-dlp; install it with `brew install yt-dlp`")?;

    // Pass yt-dlp's errors through as they arrive, noting whether one asks for a sign-in.
    let mut sign_in = false;
    let mut errors = BufReader::new(child.stderr.take().expect("stderr is piped"));
    let mut line = Vec::new();
    while errors.read_until(b'\n', &mut line)? > 0 {
        std::io::stderr().write_all(&line)?;
        sign_in |= asks_for_sign_in(&String::from_utf8_lossy(&line));
        line.clear();
    }
    if !child.wait()?.success() {
        if sign_in {
            bail!("yt-dlp failed for {url}\n\n{}", sign_in_hint(cookies_from_browser));
        }
        bail!("yt-dlp failed for {url}");
    }
    let path = PathBuf::from(fs::read_to_string(&path_file).unwrap_or_default().trim());
    if !path.is_file() {
        bail!("yt-dlp did not report a downloaded file");
    }
    let title = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    Ok((path, title))
}

/// Whether a line of yt-dlp's output is an error that signing in could fix: YouTube's bot and
/// age checks, or any site's error where yt-dlp itself suggests using cookies.
fn asks_for_sign_in(line: &str) -> bool {
    line.contains("ERROR:") && (line.contains("Sign in to confirm") || line.contains("--cookies-from-browser"))
}

/// What to try when the site wants a sign-in.
fn sign_in_hint(cookies_from_browser: Option<&str>) -> String {
    match cookies_from_browser {
        None => "The site wants you to sign in. Sign in to it in your browser, then run the same command with \
                 --cookies-from-browser chrome (or safari, firefox, brave, edge…)."
            .to_owned(),
        Some(browser) => format!(
            "The site still wants a sign-in with the cookies from {browser}. Check that you're signed in to it there. \
             If that browser has several profiles, name the one to use, e.g. --cookies-from-browser \"chrome:Profile 1\"."
        ),
    }
}

/// Converts a local audio or video file's audio track to .m4a and returns its path and title.
fn extract_audio(file: &Path, work: &Path, progress: bool, verbose: bool) -> Result<(PathBuf, String)> {
    let out = work.join("audio.m4a");
    let status = Command::new("ffmpeg")
        .args(["-nostdin", "-hide_banner", "-loglevel", if verbose { "info" } else { "error" }])
        .arg(if progress || verbose { "-stats" } else { "-nostats" })
        .arg("-i")
        .arg(file)
        .args(["-vn", "-c:a", "aac", "-b:a", "128k"])
        .arg(&out)
        .status()
        .context("failed to run ffmpeg; install it with `brew install ffmpeg`")?;
    if !status.success() {
        bail!("ffmpeg could not read the audio in {}", file.display());
    }
    let title = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    Ok((out, title))
}

/// Runs the Swift helper and parses its token stream into phrases.
fn transcribe(audio: &Path, locale: &str, progress: bool) -> Result<Vec<Vec<Token>>> {
    let helper = install_helper()?;
    let out = Command::new(&helper)
        .arg(audio)
        .arg(locale)
        .env("CAPTION_PROGRESS", if progress { "1" } else { "0" })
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

fn ends_sentence(text: &str) -> bool {
    text.trim_end().ends_with(['.', '?', '!'])
}

/// Groups word tokens into cues, breaking at phrase ends, pauses, sentence
/// ends, and the duration and length limits. Cue text is a single line.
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
            if ends_sentence(&c.text) && c.text.trim().len() >= max_chars / 3 {
                cues.push(cue.take().unwrap());
            }
        }
        cues.extend(cue);
    }
    for c in &mut cues {
        c.text = c.text.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    cues.retain(|c| !c.text.is_empty());
    cues
}

/// Splits text longer than `width` onto two lines at the space nearest the middle.
fn wrap(text: &str, width: usize) -> String {
    if text.len() <= width {
        return text.to_owned();
    }
    let mid = text.len() / 2;
    match text.match_indices(' ').map(|(i, _)| i).min_by_key(|i| i.abs_diff(mid)) {
        Some(i) => format!("{}\n{}", &text[..i], &text[i + 1..]),
        None => text.to_owned(),
    }
}

fn to_srt(cues: &[Cue]) -> String {
    let mut out = String::new();
    for (i, c) in cues.iter().enumerate() {
        out += &format!("{}\n{} --> {}\n{}\n\n", i + 1, timestamp(c.start), timestamp(c.end), wrap(&c.text, 42));
    }
    out
}

/// Joins cues into paragraphs that each start with a [m:ss] marker. A new
/// paragraph starts after a pause over two seconds, at a sentence end once the
/// paragraph is half of `max_secs` long, or when it reaches `max_secs`.
fn to_txt(cues: &[Cue], title: &str, source: &str, locale: &str, max_secs: f64) -> String {
    let duration = cues.last().map_or(0.0, |c| c.end);
    let mut out = format!(
        "# {title}\nSource: {source}\nDuration: {}\nTranscribed on-device (Apple SpeechTranscriber, {locale}); each paragraph starts at its [m:ss] time.",
        clock(duration)
    );
    let mut para_start: Option<f64> = None;
    let mut prev: Option<&Cue> = None;
    for cue in cues {
        let new_para = match (para_start, prev) {
            (Some(start), Some(p)) => {
                let length = cue.end - start;
                cue.start - p.end > 2.0 || length > max_secs || (length > max_secs / 2.0 && ends_sentence(&p.text))
            }
            _ => true,
        };
        if new_para {
            out += &format!("\n\n[{}] ", clock(cue.start));
            para_start = Some(cue.start);
        } else {
            out.push(' ');
        }
        out += &cue.text;
        prev = Some(cue);
    }
    out.push('\n');
    out
}

/// Formats seconds as m:ss, or h:mm:ss from one hour.
fn clock(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Formats seconds as an SRT timestamp, HH:MM:SS,mmm.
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

    fn cue(start: f64, end: f64, text: &str) -> Cue {
        Cue { start, end, text: text.to_owned() }
    }

    #[test]
    fn sign_in_errors_are_recognised() {
        // YouTube's bot check uses a curly apostrophe.
        assert!(asks_for_sign_in(
            "ERROR: [youtube] -5gmLoBnfWw: Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies for the authentication."
        ));
        assert!(asks_for_sign_in("ERROR: [youtube] abc: Sign in to confirm your age."));
        assert!(asks_for_sign_in("ERROR: [vimeo] 1: Use --cookies-from-browser or --cookies for the authentication"));
        assert!(!asks_for_sign_in("ERROR: [youtube] abc: Video unavailable"));
        assert!(!asks_for_sign_in("[debug] Command-line config: ['--cookies-from-browser', 'chrome']"));
    }

    #[test]
    fn sign_in_hint_depends_on_whether_cookies_were_used() {
        assert!(sign_in_hint(None).contains("--cookies-from-browser chrome"));
        assert!(sign_in_hint(Some("safari")).contains("cookies from safari"));
    }

    #[test]
    fn timestamp_formats_hours_minutes_seconds_millis() {
        assert_eq!(timestamp(0.0), "00:00:00,000");
        assert_eq!(timestamp(3725.4567), "01:02:05,457");
        assert_eq!(timestamp(-1.0), "00:00:00,000");
    }

    #[test]
    fn clock_adds_hours_only_when_needed() {
        assert_eq!(clock(5.9), "0:05");
        assert_eq!(clock(754.0), "12:34");
        assert_eq!(clock(3725.0), "1:02:05");
    }

    #[test]
    fn wrap_splits_long_text_at_the_space_nearest_the_middle() {
        assert_eq!(wrap("short line", 42), "short line");
        let wrapped = wrap("Cool thing about these guys, is that they have really long", 42);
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
        let phrase = vec![tok(0.0, 0.5, "This is a complete sentence."), tok(0.5, 1.0, " And another one.")];
        let texts: Vec<_> = build_cues(&[phrase], 6.0, 84).into_iter().map(|c| c.text).collect();
        assert_eq!(texts, ["This is a complete sentence.", "And another one."]);
    }

    #[test]
    fn srt_numbers_cues_from_one_and_wraps_long_lines() {
        assert_eq!(to_srt(&[cue(1.02, 3.42, "Hi")]), "1\n00:00:01,020 --> 00:00:03,420\nHi\n\n");
        let long = to_srt(&[cue(0.0, 1.0, "Cool thing about these guys, is that they have really long")]);
        assert!(long.ends_with("Cool thing about these guys,\nis that they have really long\n\n"));
    }

    #[test]
    fn txt_has_a_header_and_timestamped_paragraphs() {
        let cues = [
            cue(1.0, 3.0, "First sentence."),
            cue(3.0, 5.0, "Same paragraph."),
            cue(9.0, 10.0, "After a pause."),
        ];
        let txt = to_txt(&cues, "Talk", "https://example.com/v", "en-US", 60.0);
        assert!(txt.starts_with("# Talk\nSource: https://example.com/v\nDuration: 0:10\n"));
        assert!(txt.ends_with("\n[0:01] First sentence. Same paragraph.\n\n[0:09] After a pause.\n"));
    }

    #[test]
    fn txt_paragraphs_break_at_sentences_after_half_the_limit() {
        let cues = [
            cue(0.0, 10.0, "Opening."),
            cue(10.0, 20.0, "Second."),
            cue(20.0, 40.0, "Third."),
            cue(40.0, 45.0, "Fourth"),
        ];
        let txt = to_txt(&cues, "T", "s", "en-US", 60.0);
        assert!(txt.ends_with("\n[0:00] Opening. Second.\n\n[0:20] Third. Fourth\n"));
    }
}
