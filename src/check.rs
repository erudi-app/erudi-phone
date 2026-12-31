//! Is everything there for messages and calls? Repairs what it can, and says in plain words what is left to do.

use crate::config::{self, Config};
use crate::{call, core::Core, process};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const PROGRAM: &str = "~/.local/opt/erudi-phone/erudi-phone";

fn item(name: &str, ok: bool, problem: &str, fix: &str) -> Value {
    if ok { json!({"name": name, "ok": true}) } else { json!({"name": name, "ok": false, "problem": problem, "fix": fix}) }
}

fn settings(page: &str) -> String {
    format!("System Settings > Privacy & Security > {page}: click +, press Shift-Command-G, paste {PROGRAM}, and switch it on. Then run: erudi-phone install")
}

fn has_key(service: &str) -> bool {
    process::run(Command::new("/usr/bin/security").args(["find-generic-password", "-s", service]), Duration::from_secs(10)).is_ok_and(|o| o.ok)
}

/// Whether the owner has set anything up for calls. Without it, nobody wants to hear about microphones.
pub fn wants_calls(config: &Config) -> bool {
    config.answer_calls_from.is_some() || config.mistral_ear.is_some() || config.eleven_voice.is_some() || config.mistral_voice.is_some()
}

/// Whether Whisper can run here: its model, and a program of whisper.cpp.
fn whisper(config: &Config, program: &str) -> bool {
    config.whisper_model.as_ref().is_some_and(|m| m.exists()) && ["/opt/homebrew/bin", "/usr/local/bin"].iter().any(|p| Path::new(p).join(program).exists())
}

/// Nothing to say while Apple's transcripts are enough: only when one was missing, or when Whisper was asked for.
fn voice_messages(config: &Config, failed: bool, whisper: bool) -> Option<Value> {
    (failed || config.whisper_model.is_some()).then(|| {
        item("voice messages", whisper, "voice messages cannot always be turned into text", "brew install whisper-cpp, download a model, and write its whole path in `whisper_model`: see \"Something to listen with\" in docs/calls.md. Then run: erudi-phone install")
    })
}

/// Only the service can answer: the permissions are its own.
pub fn all(core: &Core, config: &Config) -> Vec<Value> {
    let state = core.status().unwrap_or_default();
    let is = |key: &str| state[key] == true;
    let mut all = vec![
        item("messages", is("receiving"), "replies cannot be read", &settings("Full Disk Access")),
        item("sending", is("may_send"), "sending is switched off by the command in `gate`", "nothing, if you switched it off yourself"),
        item("agent", is("listening"), "no agent is connected: messages wait, and calls are impossible", "open the session that receives your messages, with the name given to its connector"),
    ];
    all.extend(voice_messages(config, core.voice_failed().unwrap_or_default(), whisper(config, "whisper-cli")));
    if !wants_calls(config) {
        return all;
    }
    all.push(item("accessibility", call::trusted(false), "the call buttons cannot be pressed", &settings("Accessibility")));
    let (shown, repaired) = call::show_buttons();
    let mut buttons = item("call buttons", shown, "macOS hides the buttons of calls from other programs", "restart the Mac, then run: erudi-phone check");
    if repaired {
        buttons["repaired"] = true.into();
    }
    all.push(buttons);
    all.push(item("microphone", call::may_listen(), "the sound of calls cannot be heard", "System Settings > Privacy & Security > Microphone: switch erudi-phone on. If it is not in the list, make a call and allow it when macOS asks"));
    let devices = call::devices().err().map(|e| format!("{e:#}"));
    all.push(item("audio devices", devices.is_none(), devices.as_deref().unwrap_or_default(), "brew install blackhole-2ch blackhole-16ch, restart the Mac, and set both to 48,000 Hz in Audio MIDI Setup"));
    let mistral = config.mistral_ear.is_some() && has_key("erudi-phone-mistral");
    all.push(item("listening", whisper(config, "whisper-server") || mistral, "nothing can transcribe what you say", "set `whisper_model` after brew install whisper-cpp, or `mistral_ear` with your key in the keychain"));
    let missing = [(config.eleven_voice.is_some(), "erudi-phone-elevenlabs"), (config.mistral_voice.is_some() && config.eleven_voice.is_none(), "erudi-phone-mistral")].into_iter().find(|(wanted, key)| *wanted && !has_key(key));
    if let Some((_, key)) = missing {
        all.push(item("voice", false, "the key of the voice is missing: the macOS voice speaks instead", &format!("security add-generic-password -a \"$USER\" -s {key} -w")));
    } else {
        all.push(item("voice", true, "", ""));
    }
    all
}

/// From time to time, so that the owner hears about a problem before they need a call. Once a day for each.
pub fn watch(core: &Core) {
    loop {
        std::thread::sleep(Duration::from_secs(60));
        if let Ok(config) = config::load() {
            for bad in all(core, &config).iter().filter(|c| c["ok"] == false && c["name"] != "sending" && c["name"] != "agent") {
                let day = chrono::Local::now().format("%Y-%m-%d");
                let event = json!({"type": "needs_attention", "about": bad["name"], "problem": bad["problem"], "fix": bad["fix"]});
                if let Err(e) = core.report(&format!("check:{}:{day}", bad["name"]), event) {
                    eprintln!("check: {e:#}");
                }
            }
        }
        std::thread::sleep(Duration::from_secs(3600));
    }
}

/// For a person. True when there is nothing to do.
pub fn show(answer: &Value) -> bool {
    let checks = answer["checks"].as_array().cloned().unwrap_or_default();
    for c in &checks {
        let text = |key: &str| c[key].as_str().unwrap_or_default().to_string();
        match (c["ok"] == true, c["repaired"] == true) {
            (true, false) => println!("ok        {}", text("name")),
            (true, true) => println!("repaired  {}", text("name")),
            _ => println!("PROBLEM   {}: {}\n          -> {}", text("name"), text("problem"), text("fix")),
        }
    }
    !checks.is_empty() && checks.iter().all(|c| c["ok"] == true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_problem_comes_with_what_to_do() {
        assert_eq!(item("a", true, "p", "f"), json!({"name": "a", "ok": true}));
        assert_eq!(item("a", false, "p", "f"), json!({"name": "a", "ok": false, "problem": "p", "fix": "f"}));
        assert!(settings("Full Disk Access").contains(PROGRAM));
    }

    #[test]
    fn calls_are_checked_only_when_wanted() {
        assert!(!wants_calls(&Config::default()));
        assert!(wants_calls(&Config { answer_calls_from: Some("Owner".into()), ..Config::default() }));
    }

    #[test]
    fn voice_messages_are_checked_once_they_matter() {
        let asked = Config { whisper_model: Some("/no/model".into()), ..Config::default() };
        assert_eq!(voice_messages(&Config::default(), false, false), None, "Apple's transcripts may be enough");
        assert_eq!(voice_messages(&Config::default(), true, false).unwrap()["ok"], false);
        assert_eq!(voice_messages(&asked, false, false).unwrap()["ok"], false);
        assert_eq!(voice_messages(&asked, true, true).unwrap()["ok"], true);
        assert!(!whisper(&asked, "whisper-cli"), "a model that is not there");
    }

    #[test]
    fn done_only_when_everything_is_fine() {
        assert!(show(&json!({"checks": [{"name": "a", "ok": true, "repaired": true}]})));
        assert!(!show(&json!({"checks": [{"name": "a", "ok": true}, item("b", false, "p", "f")]})));
        assert!(!show(&json!({"error": "no service"})), "no answer is not good news");
    }
}
