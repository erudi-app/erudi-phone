//! Turns voice messages into text, one at a time, never next to another local model.

use crate::{config::Config, core::Core, process};
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// How long to wait before asking again for the model lock.
const LOCK_RETRY: Duration = Duration::from_secs(5);
/// Seconds given to Whisper to become available before Apple's transcript is used. Below `core::ANNOUNCE_AFTER`,
/// so that the message is still reported only once.
const PATIENCE: f64 = 20.0;

/// Runs for the life of the service.
pub fn run(core: &Core, config: &Config) {
    loop {
        let pause = match next(core, |file| transcribe(config, file)) {
            Ok(Some(pause)) => pause,
            Ok(None) => Duration::from_secs(1),
            Err(e) => {
                eprintln!("voice messages: {e:#}");
                Duration::from_secs(10)
            }
        };
        std::thread::sleep(pause);
    }
}

/// Handles at most one voice message. Whisper reads it; Apple's transcript, much weaker on long or fast speech, only
/// steps in when Whisper cannot. Returns a longer pause when another model is running.
fn next(core: &Core, whisper: impl Fn(&Path) -> Result<Option<String>>) -> Result<Option<Duration>> {
    let Some(guid) = core.next_voice()? else { return Ok(None) };
    let (apple, file, age) = match core.voice(&guid) {
        Ok(voice) => voice,
        Err(e) => return core.transcription_failed(&guid, &format!("{e:#}")).map(|()| None),
    };
    let result = file.as_deref().map(whisper);
    if let Some(Ok(Some(text))) = &result
        && !text.is_empty()
    {
        return core.transcribed(&guid, text, "whisper").map(|()| None);
    }
    let busy = matches!(result, Some(Ok(None)));
    let give_up = if busy || result.is_none() { age >= PATIENCE } else { true };
    if let Some(text) = apple.filter(|_| give_up) {
        return core.transcribed(&guid, &text, "apple").map(|()| None);
    }
    match result {
        None => core.voice_missing(&guid)?,
        Some(Ok(None)) => return Ok(Some(LOCK_RETRY)),
        Some(Ok(Some(_))) => core.transcription_failed(&guid, "no speech found")?,
        Some(Err(e)) => core.transcription_failed(&guid, &format!("{e:#}"))?,
    }
    Ok(None)
}

/// None when another program holds the model lock.
fn transcribe(config: &Config, file: &Path) -> Result<Option<String>> {
    let model = config.whisper_model.as_ref().context("no whisper_model in the configuration")?;
    if !lock(config, "acquire")? {
        return Ok(None);
    }
    let result = whisper(file, model, config.language.as_deref().unwrap_or("auto"));
    release(config);
    result.map(Some)
}

/// After a crash or before leaving. The service is the only user of this lock name; when another program holds the lock, this does nothing.
pub fn clean_up(config: &Config) {
    let _ = lock(config, "release");
}

fn release(config: &Config) {
    match lock(config, "release") {
        Ok(true) => (),
        Ok(false) => eprintln!("the model lock was not released"),
        Err(e) => eprintln!("the model lock was not released: {e:#}"),
    }
}

fn lock(config: &Config, action: &str) -> Result<bool> {
    let Some([program, args @ ..]) = config.model_lock.as_deref() else { return Ok(true) };
    Ok(process::run(Command::new(program).args(args).args([action, "erudi-phone"]), Duration::from_secs(10))?.ok)
}

/// A separate process, so that the memory comes back as soon as it is done.
fn whisper(file: &Path, model: &Path, language: &str) -> Result<String> {
    let wav = std::env::temp_dir().join(format!("erudi-phone-{}.wav", std::process::id()));
    let result = (|| {
        must_run(Command::new("/usr/bin/afconvert").args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"]).arg(file).arg(&wav), 60)?;
        let program = ["/opt/homebrew/bin/whisper-cli", "/usr/local/bin/whisper-cli"].into_iter().find(|p| Path::new(p).exists())
            .context("whisper-cli is not installed (brew install whisper-cpp)")?;
        must_run(Command::new(program).arg("-m").arg(model).arg("-f").arg(&wav).args(["-l", language, "-nt", "-np", "-t", "4"]), 600)
    })();
    let _ = std::fs::remove_file(&wav);
    Ok(result?.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" "))
}

fn must_run(command: &mut Command, seconds: u64) -> Result<String> {
    let output = process::run(command, Duration::from_secs(seconds))?;
    if !output.ok {
        bail!("{} failed: {}", command.get_program().to_string_lossy(), output.err.lines().last().unwrap_or_default());
    }
    Ok(output.out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::tests::{World, start};
    use crate::imessage::Voice;
    use serde_json::Value;
    use std::sync::Arc;

    fn received(apple: Option<&str>, file: bool) -> (World, Arc<Core>) {
        let (world, core) = start();
        world.at(|s| s.voice = Some(Voice { path: file.then(|| "/audio.caf".into()), transcript: apple.map(Into::into) }));
        world.receive("", |m| m.voice = true);
        core.ingest().unwrap();
        (world, core)
    }

    fn event(core: &Core) -> Value {
        let mut all = core.unseen().unwrap();
        assert!(all.len() < 2, "a voice message is reported once: {all:?}");
        all.pop().unwrap_or_default()
    }

    #[test]
    fn whisper_comes_first_even_when_apple_is_ready() {
        let (_, core) = received(Some("apple"), true);
        next(&core, |_| Ok(Some("whisper".into()))).unwrap();
        assert_eq!((event(&core)["text"].as_str(), event(&core)["transcribed_by"].as_str()), (Some("whisper"), Some("whisper")));
        next(&core, |_| panic!("it is done already")).unwrap();
    }

    #[test]
    fn apple_steps_in_when_another_model_keeps_running() {
        let (world, core) = received(Some("apple"), true);
        assert_eq!(next(&core, |_| Ok(None)).unwrap(), Some(LOCK_RETRY));
        assert!(event(&core).is_null());
        world.pass(PATIENCE);
        next(&core, |_| Ok(None)).unwrap();
        assert_eq!((event(&core)["text"].as_str(), event(&core)["transcribed_by"].as_str()), (Some("apple"), Some("apple")));
        assert!(event(&core)["note"].as_str().unwrap().contains("expect errors"));
    }

    #[test]
    fn whisper_is_used_as_soon_as_the_other_model_stops() {
        let (world, core) = received(Some("apple"), true);
        next(&core, |_| Ok(None)).unwrap();
        world.pass(PATIENCE - 1.0);
        next(&core, |_| Ok(Some("whisper".into()))).unwrap();
        assert_eq!(event(&core)["text"], "whisper");
    }

    #[test]
    fn without_apple_it_waits_for_whisper_however_long() {
        let (world, core) = received(None, true);
        for _ in 0..50 {
            assert_eq!(next(&core, |_| Ok(None)).unwrap(), Some(LOCK_RETRY));
            world.pass(600.0);
        }
        next(&core, |_| Ok(Some("whisper".into()))).unwrap();
        assert_eq!(event(&core)["text"], "whisper");
    }

    #[test]
    fn apple_steps_in_when_whisper_fails_or_hears_nothing() {
        for bad in [|| Err(anyhow::anyhow!("broken")), || Ok(Some(String::new()))] as [fn() -> Result<Option<String>>; 2] {
            let (_, core) = received(Some("apple"), true);
            next(&core, |_| bad()).unwrap();
            assert_eq!(event(&core)["text"], "apple");
            let (world, core) = received(None, true);
            for _ in 0..3 {
                next(&core, |_| bad()).unwrap();
                world.pass(61.0);
            }
            assert_eq!(event(&core)["transcript"], "failed");
        }
    }

    #[test]
    fn without_audio_apple_is_used_after_a_while() {
        let (world, core) = received(Some("apple"), false);
        next(&core, |_| panic!("nothing to read")).unwrap();
        assert!(event(&core).is_null());
        world.pass(PATIENCE);
        next(&core, |_| panic!("nothing to read")).unwrap();
        assert_eq!(event(&core)["text"], "apple");
    }

    const _: () = assert!(PATIENCE < crate::core::ANNOUNCE_AFTER);

    fn config(script: &str) -> Config {
        Config { model_lock: Some(vec!["/bin/sh".into(), "-c".into(), script.into(), "lock".into()]), whisper_model: Some("/no/model".into()), ..Default::default() }
    }

    #[test]
    fn the_lock_command_gets_the_action_and_our_name() {
        assert!(lock(&Config::default(), "acquire").unwrap());
        assert!(lock(&config("[ \"$1 $2\" = 'acquire erudi-phone' ]"), "acquire").unwrap());
        assert!(!lock(&config("exit 1"), "acquire").unwrap());
    }

    #[test]
    fn the_lock_is_given_back_after_a_failure_and_a_refusal_loads_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let script = |end: &str| format!("echo $1 >> {}; {end}", log.display());
        let calls = || std::mem::take(&mut std::fs::read_to_string(&log).unwrap());
        assert!(transcribe(&config(&script("true")), Path::new("/no/audio")).is_err());
        assert_eq!(calls(), "acquire\nrelease\n");
        assert_eq!(transcribe(&config(&script("false")), Path::new("/no/audio")).unwrap(), None);
        assert_eq!(calls(), "acquire\nrelease\nacquire\n");
    }

    /// ERUDI_PHONE_AUDIO=file ERUDI_PHONE_CONFIG=config.json cargo test real_audio -- --ignored --nocapture
    #[test]
    #[ignore = "loads the real model"]
    fn real_audio() {
        let start = std::time::Instant::now();
        let text = transcribe(&crate::config::load().unwrap(), Path::new(&std::env::var("ERUDI_PHONE_AUDIO").unwrap())).unwrap();
        println!("{:?} in {:?}", text, start.elapsed());
    }
}
