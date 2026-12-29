//! Whisper kept in memory for the length of a call. Everything stays on this Mac.

use crate::{config::Config, ear::for_recognition};
use anyhow::{Context, Result, bail};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub struct Recognizer {
    server: Child,
    port: u16,
}

impl Drop for Recognizer {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

impl Recognizer {
    pub fn start(config: &Config) -> Result<Self> {
        let model = config.whisper_model.as_ref().context("no whisper_model in the configuration")?;
        let program = ["/opt/homebrew/bin/whisper-server", "/usr/local/bin/whisper-server"].into_iter().find(|p| Path::new(p).exists())
            .context("whisper-server is not installed (brew install whisper-cpp)")?;
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let server = Command::new(program).arg("-m").arg(model)
            .args(["-l", config.language.as_deref().unwrap_or("auto"), "-t", "4", "-bs", "1", "-bo", "1", "-mc", "0", "-nf", "-nt", "--host", "127.0.0.1", "--port", &port.to_string()])
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        let mut this = Self { server, port };
        let deadline = Instant::now() + Duration::from_secs(20);
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            if this.server.try_wait()?.is_some() || Instant::now() > deadline {
                bail!("whisper-server did not start");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        this.recognize(&vec![0.0; 48_000])?; // the first request is the slow one
        Ok(this)
    }

    /// Text of a piece of 48 kHz speech.
    pub fn recognize(&self, samples: &[f32]) -> Result<String> {
        let pcm = for_recognition(samples);
        let context = context(pcm.len()).to_string();
        let mut body = Vec::new();
        for (name, value) in [("response_format", "text"), ("audio_ctx", context.as_str())] {
            write!(body, "--b\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")?;
        }
        body.extend(b"--b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n");
        body.extend(wav(&pcm)?);
        body.extend(b"\r\n--b--\r\n");
        let mut stream = TcpStream::connect(("127.0.0.1", self.port))?;
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        write!(stream, "POST /inference HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: multipart/form-data; boundary=b\r\nContent-Length: {}\r\n\r\n", body.len())?;
        stream.write_all(&body)?;
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer)?;
        let answer = String::from_utf8_lossy(&answer);
        let (head, text) = answer.split_once("\r\n\r\n").context("whisper-server sent no answer")?;
        if !head.starts_with("HTTP/1.1 200") {
            bail!("whisper-server: {}", head.lines().next().unwrap_or_default());
        }
        Ok(speech(text))
    }
}

/// How much of its 30-second window Whisper reads, 1500 being all of it. Half is twice as fast and as good;
/// below that it invents words, above all for short sentences (tried from 200 to 1500).
fn context(samples: usize) -> usize {
    (samples / 320 + 250).clamp(768, 1500)
}

pub fn wav(pcm: &[i16]) -> Result<Vec<u8>> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    let mut wav = hound::WavWriter::new(&mut bytes, hound::WavSpec { channels: 1, sample_rate: 16_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int })?;
    for s in pcm {
        wav.write_sample(*s)?;
    }
    wav.finalize()?;
    Ok(bytes.into_inner())
}

/// Whisper invents subtitles credits and sound descriptions when there is nothing to hear.
fn speech(text: &str) -> String {
    let text = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(['[', '(', '*', '♪'])).collect::<Vec<_>>().join(" ");
    let lower = text.to_lowercase();
    let invented = ["sous-titr", "amara.org", "merci d'avoir regardé", "thanks for watching", "radio-canada"].iter().any(|i| lower.contains(i));
    if !text.contains(char::is_alphanumeric) || (invented && text.chars().count() < 80) { String::new() } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_never_too_small() {
        assert_eq!([0, 16_000, 160_000, 320_000, 480_000].map(context), [768, 768, 768, 1250, 1500]);
    }

    #[test]
    fn keeps_only_what_was_said() {
        assert_eq!(speech(" Oui vas-y.\n Livre demain.\n"), "Oui vas-y. Livre demain.");
        for nothing in ["", "...", "[Musique]", "(rires)", " Sous-titrage ST' 501", "Merci d'avoir regardé cette vidéo !"] {
            assert_eq!(speech(nothing), "", "{nothing}");
        }
    }
}
