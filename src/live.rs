//! Speech recognised by Mistral while it is being spoken. The sound of the owner's turns leaves this Mac.

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use serde_json::{Value, json};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket, client::IntoClientRequest, stream::MaybeTlsStream};

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

/// How long the model waits for the following sounds before it writes a word.
/// `hurry` makes the end of a sentence just as quick with a long one, and the text is better.
const DELAY_MS: u32 = 960;
/// A server that does not answer must not hold a call back.
const LIMIT: Duration = Duration::from_secs(4);

#[derive(Default)]
struct Written {
    text: String,
    /// "Write everything you have" requests sent and answered.
    asked: u32,
    done: u32,
    broken: Option<String>,
    /// What the model makes of the voice and of the words: is the owner done? Nothing before it has noticed them.
    ended: Option<bool>,
    #[cfg(test)]
    turns: Vec<(Instant, String)>,
}

pub struct Live {
    out: Mutex<mpsc::Sender<Value>>,
    written: Arc<(Mutex<Written>, Condvar)>,
}

impl Live {
    pub fn connect(key: &str, model: &str, language: Option<&str>, vocabulary: &[String]) -> Result<Self> {
        Self::connect_with(key, model, language, vocabulary, DELAY_MS)
    }

    fn connect_with(key: &str, model: &str, language: Option<&str>, vocabulary: &[String], delay: u32) -> Result<Self> {
        let mut request = format!("wss://api.mistral.ai/v1/audio/transcriptions/realtime?model={model}").into_client_request()?;
        request.headers_mut().insert("Authorization", format!("Bearer {key}").parse().context("invalid key")?);
        let address = "api.mistral.ai:443".to_socket_addrs()?.next().context("no address for Mistral")?;
        let tcp = TcpStream::connect_timeout(&address, LIMIT)?;
        tcp.set_nodelay(true)?;
        tcp.set_read_timeout(Some(LIMIT))?;
        tcp.set_write_timeout(Some(LIMIT))?;
        let (mut socket, _) = tungstenite::client_tls(request, tcp).map_err(|e| anyhow!("no connection to Mistral: {e}"))?;
        let mut session = json!({"audio_format": {"encoding": "pcm_s16le", "sample_rate": 16_000}, "target_streaming_delay_ms": delay});
        // It would wait up to 3 s: our own limit comes first.
        session["turn_detection"] = json!({"min_silence_ms": 300});
        if let Some(language) = language.filter(|l| *l != "auto") {
            session["language"] = language.into();
        }
        if !vocabulary.is_empty() {
            session["context_bias"] = json!(vocabulary);
        }
        expect(&mut socket, "session.created")?;
        socket.send(Message::text(json!({"type": "session.update", "session": session}).to_string()))?;
        expect(&mut socket, "session.updated")?;
        if let MaybeTlsStream::Rustls(tls) = socket.get_ref() {
            tls.sock.set_read_timeout(Some(Duration::from_millis(5)))?;
        }
        let (tx, rx) = mpsc::channel();
        let written = Arc::<(Mutex<Written>, Condvar)>::default();
        let w = written.clone();
        std::thread::spawn(move || {
            let end = run(&mut socket, &rx, &w).map_or_else(|e| format!("{e:#}"), |()| "closed".into());
            w.0.lock().unwrap().broken = Some(end);
            w.1.notify_all();
        });
        Ok(Self { out: Mutex::new(tx), written })
    }

    fn send(&self, message: Value) {
        let _ = self.out.lock().unwrap().send(message);
    }

    /// 16 kHz samples, as they come.
    pub fn hear(&self, samples: &[i16]) {
        for part in samples.chunks(16_000) {
            let bytes: Vec<u8> = part.iter().flat_map(|s| s.to_le_bytes()).collect();
            self.send(json!({"type": "input_audio.append", "audio": base64::engine::general_purpose::STANDARD.encode(bytes)}));
        }
    }

    /// Asks for the last words without waiting for more sound.
    pub fn hurry(&self) {
        self.written.0.lock().unwrap().asked += 1;
        self.send(json!({"type": "input_audio.flush_now"}));
    }

    /// Everything said in this turn, once the last `hurry` has been answered.
    pub fn text(&self, limit: Duration) -> Result<String> {
        let written = self.written.0.lock().unwrap();
        let (written, late) = self.written.1.wait_timeout_while(written, limit, |w| w.done < w.asked && w.broken.is_none()).unwrap();
        if let Some(why) = &written.broken {
            bail!("live recognition stopped: {why}");
        }
        if late.timed_out() {
            bail!("live recognition is late");
        }
        Ok(written.text.trim().into())
    }

    /// What comes next is another sentence.
    pub fn next_turn(&self) {
        {
            let mut written = self.written.0.lock().unwrap();
            written.text.clear();
            written.ended = None;
        }
        self.send(json!({"type": "input_audio.flush"}));
    }

    pub fn ended(&self) -> Option<bool> {
        self.written.0.lock().unwrap().ended
    }

    pub fn broken(&self) -> bool {
        self.written.0.lock().unwrap().broken.is_some()
    }
}

fn expect(socket: &mut Socket, kind: &str) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Message::Text(text) = socket.read()? {
            let event: Value = serde_json::from_str(&text)?;
            match event["type"].as_str() {
                Some(t) if t == kind => return Ok(()),
                Some("error") => bail!("Mistral refused: {}", event["error"]),
                _ => {}
            }
        }
    }
    bail!("Mistral did not answer")
}

/// Until the conversation drops its side.
fn run(socket: &mut Socket, out: &mpsc::Receiver<Value>, written: &(Mutex<Written>, Condvar)) -> Result<()> {
    loop {
        loop {
            match out.try_recv() {
                Ok(message) => socket.send(Message::text(message.to_string()))?,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    let _ = socket.send(Message::text(json!({"type": "input_audio.end"}).to_string()));
                    let _ = socket.close(None);
                    return Ok(());
                }
            }
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                written.0.lock().unwrap().event(&serde_json::from_str(&text)?)?;
                written.1.notify_all();
            }
            Ok(Message::Close(why)) => bail!("closed by Mistral: {why:?}"),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

impl Written {
    fn event(&mut self, event: &Value) -> Result<()> {
        #[cfg(test)]
        if let Some(turn) = event["type"].as_str().and_then(|t| t.strip_prefix("turn.")) {
            self.turns.push((Instant::now(), turn.into()));
        }
        match event["type"].as_str() {
            Some("turn.start" | "turn.resume") => self.ended = Some(false),
            // Without a beginning, this is about the previous turn.
            Some("turn.end") => self.ended = self.ended.map(|_| true),
            Some("transcription.text.delta") => self.text.push_str(event["text"].as_str().unwrap_or_default()),
            Some("transcription.flush_done") => self.done += 1,
            Some("error") => bail!("{}", event["error"]),
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_the_words_and_stops_on_an_error() {
        let mut w = Written::default();
        for e in [json!({"type": "transcription.text.delta", "text": "Oui"}), json!({"type": "transcription.text.delta", "text": " vas-y."}), json!({"type": "transcription.flush_done"}), json!({"type": "something.new"})] {
            w.event(&e).unwrap();
        }
        assert_eq!((w.text.as_str(), w.done), ("Oui vas-y.", 1));
        w.event(&json!({"type": "turn.end"})).unwrap();
        assert_eq!(w.ended, None, "the end of the previous turn, come late");
        for (kind, ended) in [("turn.start", false), ("turn.eager_end", false), ("turn.resume", false), ("turn.end", true)] {
            w.event(&json!({"type": kind})).unwrap();
            assert_eq!(w.ended, Some(ended), "{kind}");
        }
        assert!(w.event(&json!({"type": "error", "error": {"message": "no"}})).is_err());
    }

    /// Real service: when does it think that the owner has finished? Files hold a sentence, then a long silence, then maybe the rest.
    #[test]
    #[ignore]
    fn turn_events() {
        let key = crate::speaker::mistral_key().unwrap();
        let files = std::env::var("ERUDI_PHONE_WAVS").unwrap();
        let files: Vec<&str> = files.split(':').collect();
        std::thread::scope(|s| {
            for files in files.chunks(4) {
                let key = &key;
                s.spawn(move || for file in files {
                    let live = Live::connect_with(key, "voxtral-mini-transcribe-realtime-3-1", Some("fr"), &[], 960).unwrap();
                    let samples: Vec<i16> = hound::WavReader::open(file).unwrap().into_samples().map(Result::unwrap).collect();
                    let quiet = samples.windows(8000).step_by(160).position(|w| w.iter().all(|x| x.abs() < 60)).unwrap() * 160;
                    let start = Instant::now();
                    let pause = start + Duration::from_millis(quiet as u64 / 16);
                    let mut text = None;
                    for (i, part) in samples[..(quiet + 16 * 3300).min(samples.len())].chunks(320).enumerate() {
                        std::thread::sleep((start + Duration::from_millis(20 * i as u64)).saturating_duration_since(Instant::now()));
                        live.hear(part);
                        if i * 320 >= quiet + 3200 && text.is_none() {
                            live.hurry();
                            text = Some(live.text(Duration::from_secs(2)));
                        }
                    }
                    let events = live.written.0.lock().unwrap().turns.iter().map(|(at, what)| format!("{what} {:+.2}", if *at > pause { (*at - pause).as_secs_f32() } else { -(pause - *at).as_secs_f32() })).collect::<Vec<_>>();
                    println!("{} | {:?} | {}", file.rsplit('/').next().unwrap(), text.unwrap().unwrap_or_default(), events.join(", "));
                });
            }
        });
    }

    /// Real service, real time: ERUDI_PHONE_WAVS="a.wav:b.wav" (16 kHz mono) cargo test live_delay -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_delay() {
        let key = crate::speaker::mistral_key().unwrap();
        let files = std::env::var("ERUDI_PHONE_WAVS").unwrap();
        std::thread::scope(|s| {
            for delay in [240, 480, 960] {
                let (key, files) = (&key, &files);
                s.spawn(move || {
                    let start = Instant::now();
                    let live = Live::connect_with(key, "voxtral-mini-transcribe-realtime-3-1", Some("fr"), &["Alex".into(), "erudi-phone".into()], delay).unwrap();
                    println!("delay {delay}: connected in {:?}", start.elapsed());
                    if let Ok(idle) = std::env::var("ERUDI_PHONE_IDLE") {
                        std::thread::sleep(Duration::from_secs(idle.parse().unwrap()));
                        println!("delay {delay}: broken after {idle} s of silence: {}", live.broken());
                    }
                    for file in files.split(':') {
                        let samples: Vec<i16> = hound::WavReader::open(file).unwrap().into_samples().map(Result::unwrap).collect();
                        let start = Instant::now();
                        for (i, part) in samples.chunks(320).enumerate() {
                            std::thread::sleep((start + Duration::from_millis(20 * i as u64)).saturating_duration_since(Instant::now()));
                            live.hear(part);
                        }
                        let end = Instant::now();
                        live.hurry();
                        let text = live.text(Duration::from_secs(5));
                        live.next_turn();
                        println!("delay {delay}: {} ms after the pause: {text:?}", end.elapsed().as_millis());
                    }
                });
            }
        });
    }
}
