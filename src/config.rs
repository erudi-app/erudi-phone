//! Where things live, and the owner's settings.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// The conversation with the owner, as numbered in the Messages database. 0: found from `owner`.
    pub chat_id: i64,
    /// The owner's address and ours in that conversation. Recorded at the first start, then never guessed again.
    pub owner: Option<String>,
    pub account: Option<String>,
    /// How FaceTime names the owner when they call: only a call showing exactly this is picked up.
    pub answer_calls_from: Option<String>,
    /// Said at once when the owner calls and says hello, without waiting for the agent.
    pub greeting: Option<String>,
    /// First line of a reminder.
    pub reminder: Option<String>,
    /// Command run before anything is sent. Nothing leaves when it fails or prints OFF.
    pub gate: Option<Vec<String>>,
    /// Whisper model used for voice messages Apple did not transcribe.
    pub whisper_model: Option<PathBuf>,
    /// Spoken language, or "auto".
    pub language: Option<String>,
    /// Mistral model that listens during calls. Without it, Whisper does, on this Mac.
    pub mistral_ear: Option<String>,
    /// Keeps the owner's side of calls in the state directory, to compare recognisers. Off unless asked for.
    pub record_calls: bool,
    /// Names and words to recognise.
    pub vocabulary: Vec<String>,
    /// Voice of calls: a Mistral voice (key in the keychain, service "erudi-phone-mistral"), or a macOS one.
    pub mistral_voice: Option<String>,
    pub mistral_model: Option<String>,
    /// An ElevenLabs voice instead (key in the keychain, service "erudi-phone-elevenlabs"). It answers faster.
    pub eleven_voice: Option<String>,
    pub eleven_model: Option<String>,
    /// Language of the answers, in English ("English", "French"). By default, the one the owner speaks.
    pub answer_in: Option<String>,
    /// Said when an answer is still not there after 3, 15, then 40 seconds of silence.
    pub fillers: Option<Vec<String>>,
    /// Said at once while the agent thinks, after a question and after anything else. Each one is a whole take:
    /// "[inhales] Ah, well... so, uh...". It stops at its next pause when the answer is ready.
    pub thinking_words: Vec<String>,
    pub listening_words: Vec<String>,
    /// Model used during calls only: a faster one makes the conversation more natural.
    pub call_model: Option<String>,
    /// When you have asked it to wait: said after a minute, then before hanging up, a minute later.
    pub away_words: Option<Vec<String>>,
    /// Said before hanging up when the agent has gone.
    pub lost_agent: Option<String>,
    /// How expressive the Mistral voice is, from 1 to 4.
    pub mistral_expressiveness: Option<f64>,
    /// Below 1, the voice is deeper: 0.93 is slightly so.
    pub voice_pitch: Option<f64>,
    /// 1.5 is half as fast again.
    pub voice_speed: Option<f64>,
    pub mac_voice: Option<String>,
    /// Command shared by programs that load a local model: `<command> acquire|release erudi-phone`.
    pub model_lock: Option<Vec<String>>,
    /// Name of a Claude Code session to keep open: the one that receives the messages.
    pub keep_session: Option<String>,
    /// After a restart of the Mac, open the other sessions again too.
    pub reopen_others: bool,
    /// File that the kept session reads each time it is opened again.
    pub session_role: Option<PathBuf>,
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

pub fn state_dir() -> PathBuf {
    std::env::var_os("ERUDI_PHONE_STATE_DIR").map(PathBuf::from).unwrap_or_else(|| home().join(".local/state/erudi-phone"))
}

pub fn config_path() -> PathBuf {
    std::env::var_os("ERUDI_PHONE_CONFIG").map(PathBuf::from).unwrap_or_else(|| home().join(".config/erudi-phone/config.json"))
}

pub fn socket_path() -> PathBuf {
    state_dir().join("socket")
}

pub fn load() -> Result<Config> {
    let path = config_path();
    let text = std::fs::read_to_string(&path).with_context(|| format!("not installed: {} is missing", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("invalid {}", path.display()))
}

/// Only what differs from the defaults: people add their own lines to this file, and a key written twice is refused.
fn written(config: &Config) -> Result<String> {
    let (mut all, defaults) = (serde_json::to_value(config)?, serde_json::to_value(Config::default())?);
    all.as_object_mut().context("not an object")?.retain(|key, value| defaults[key] != *value);
    Ok(serde_json::to_string_pretty(&all)?)
}

pub fn save(config: &Config) -> Result<()> {
    let path = config_path();
    std::fs::create_dir_all(path.parent().context("no parent directory")?)?;
    std::fs::write(&path, written(config)?)?;
    Ok(std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600))?) // it holds a phone number
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_was_set_is_written() {
        // The documentation asks people to add lines: a key already there would be refused as a duplicate.
        assert_eq!(written(&Config::default()).unwrap(), "{}");
        let config = Config { owner: Some("+15551234567".into()), voice_speed: Some(1.2), ..Config::default() };
        let text = written(&config).unwrap();
        assert!(!text.contains("null") && !text.contains("whisper_model") && !text.contains("vocabulary"), "{text}");
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!((back.owner, back.voice_speed), (config.owner, config.voice_speed));
    }
}
