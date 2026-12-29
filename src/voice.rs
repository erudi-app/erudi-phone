//! Turns voice messages into text, one at a time, never next to another local model.

use crate::{config::Config, core::Core, process};
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// How long to wait before asking again for the model lock.
const LOCK_RETRY: Duration = Duration::from_secs(20);

/// Runs for the life of the service.
pub fn run(core: &Core, config: &Config) {
    loop {
        let pause = match next(core, config) {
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

/// Handles at most one voice message. Returns a longer pause when another model is running.
fn next(core: &Core, config: &Config) -> Result<Option<Duration>> {
    let Some(guid) = core.next_voice()? else { return Ok(None) };
    let (transcript, file) = match core.voice(&guid) {
        Ok(voice) => voice,
        Err(e) => return core.transcription_failed(&guid, &format!("{e:#}")).map(|()| None),
    };
    if let Some(text) = transcript {
        return core.transcribed(&guid, &text, "apple").map(|()| None);
    }
    if core.wait_for_apple(&guid)? {
        return Ok(None);
    }
    let Some(file) = file else { return core.voice_missing(&guid).map(|()| None) };
    match transcribe(config, &file) {
        Ok(None) => return Ok(Some(LOCK_RETRY)),
        Ok(Some(text)) if text.is_empty() => core.transcription_failed(&guid, "no speech found"),
        Ok(Some(text)) => core.transcribed(&guid, &text, "whisper"),
        Err(e) => core.transcription_failed(&guid, &format!("{e:#}")),
    }?;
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
    Ok(process::run(Command::new(program).args(args).args([action, "heyboss"]), Duration::from_secs(10))?.ok)
}

/// A separate process, so that the memory comes back as soon as it is done.
fn whisper(file: &Path, model: &Path, language: &str) -> Result<String> {
    let wav = std::env::temp_dir().join(format!("heyboss-{}.wav", std::process::id()));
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

    fn config(script: &str) -> Config {
        Config { model_lock: Some(vec!["/bin/sh".into(), "-c".into(), script.into(), "lock".into()]), whisper_model: Some("/no/model".into()), ..Default::default() }
    }

    #[test]
    fn the_lock_command_gets_the_action_and_our_name() {
        assert!(lock(&Config::default(), "acquire").unwrap());
        assert!(lock(&config("[ \"$1 $2\" = 'acquire heyboss' ]"), "acquire").unwrap());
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

    /// HEYBOSS_AUDIO=file HEYBOSS_CONFIG=config.json cargo test real_audio -- --ignored --nocapture
    #[test]
    #[ignore = "loads the real model"]
    fn real_audio() {
        let start = std::time::Instant::now();
        let text = transcribe(&crate::config::load().unwrap(), Path::new(&std::env::var("HEYBOSS_AUDIO").unwrap())).unwrap();
        println!("{:?} in {:?}", text, start.elapsed());
    }
}
