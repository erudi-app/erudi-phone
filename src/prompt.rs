//! What the agent reads. The same for every connector: they only have to pass it on.

use serde_json::{Value, json};

/// The rules come with the first words, then now and then: a long call must not bury them.
const RULES_EVERY: u32 = 8;

/// One per listener: it follows the call that is going on.
#[derive(Default)]
pub struct Prompter {
    turns: u32,
    by_owner: bool,
    language: Option<String>,
}

impl Prompter {
    /// Adds `prompt` to what the agent must read, and for the owner's words `answer` and `interrupt`.
    pub fn complete(&mut self, value: &Value) -> Value {
        let mut value = value.clone();
        if value["event"].is_i64() {
            let from = match value["type"].as_str() {
                Some("reply" | "reaction" | "voice" | "transcript" | "edited" | "unsent") => "iMessage from the owner",
                _ => "Notice from erudi-phone",
            };
            value["prompt"] = format!("{from} (follow the erudi-phone skill): {value}").into();
            return value;
        }
        match value["call"].as_str() {
            // Another model has to read the conversation once, before the owner speaks.
            Some("preparing") if value["model"].is_string() => {
                value["prompt"] = "A phone call with the owner is about to start. Reply with one word: Ready.".into();
            }
            Some("started") => {
                *self = Self { turns: 0, by_owner: value["by"] == "owner", language: value["answer_in"].as_str().map(String::from) };
            }
            Some("said") => {
                let words = value["words"].clone();
                value["answer"] = words["answer"].clone();
                // While waiting, what is overheard must not stop the work.
                value["interrupt"] = (words["waiting"] != true || words["called"] == true).into();
                value["prompt"] = self.spoken(&words).into();
                self.turns += 1;
            }
            _ => {}
        }
        value
    }

    fn spoken(&self, words: &Value) -> String {
        let text = |key: &str| words[key].as_str().filter(|t| !t.is_empty());
        let is = |key: &str| words[key] == true;
        let language = self.language.as_ref().map_or("in the language they speak".into(), |l| format!("in {l}, whatever language they speak"));
        let mut lines = vec![format!("Live phone call. The owner says: {}", json!(words["said"].as_str().unwrap_or_default()))];
        if self.turns == 0 && self.by_owner {
            lines.push(if text("opening_not_said").is_some() { "They are the one calling: greet them in a word and answer." } else { "They are the one calling, and have already been greeted." }.into());
        }
        if let Some(unheard) = text("interrupted") {
            lines.push(format!("They spoke over you and did not hear this, or only its start: \"{unheard}\". Say again what still matters, or refer to it."));
        }
        if is("continued") {
            lines.push("You answered before they had finished, and they did not hear you. These are their whole words, put back together: they replace the beginning you already have.".into());
        }
        if let Some(small) = text("just_said") {
            lines.push(format!("You have just said \"{small}\" while they waited: go straight to the answer, without another small word."));
        }
        if is("unreadable") {
            lines.push("They spoke, but it could not be transcribed: ask them to say it again.".into());
        }
        if let Some(opening) = text("opening_not_said").filter(|_| !self.by_owner) {
            lines.push(format!("You have not said your message yet: \"{opening}\"."));
        }
        if is("waiting") {
            let called = if is("called") { "You have just asked them whether they were back. " } else { "" };
            lines.push(format!("{called}You are waiting for them. Words meant for somebody else, or that make no sense: reply with [wait] and nothing else. Words meant for you, even \"wait, I am coming\": always answer aloud, since silence would sound like a bug, and end with [wait] if they are still away."));
        } else {
            lines.push("If they ask you to wait, however they put it, always confirm it aloud (\"Okay, I'll wait.\") and end with [wait]; then carry on with your work, if any, without talking.".into());
        }
        // Thinking first costs one to four seconds of silence.
        lines.push("Do not think before writing: your very first token is the first spoken word of the answer.".into());
        lines.push(if self.turns.is_multiple_of(RULES_EVERY) {
            format!("Everything you write now is read aloud as you write it. Answer at once, {language}, without markdown, lists, links or code. Start with a very short sentence, then one more at most: details only if they ask. Answer from what you already know, with no tool, unless the answer would be wrong without one or they ask for it. Before using a tool, say in a few words what you are going to look at. Hang up only if they ask you to or say goodbye; a question about hanging up is not a request. The transcript can be wrong: ask again rather than guess. (erudi-phone skill, phone calls)")
        } else {
            format!("Read aloud as you write it: short, spoken, at once, {language}.")
        });
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(p: &mut Prompter, words: Value) -> Value {
        p.complete(&json!({"call": "said", "words": words}))
    }

    #[test]
    fn events_say_who_they_come_from() {
        let mut p = Prompter::default();
        let reply = p.complete(&json!({"event": 3, "type": "reply", "text": "Go"}));
        assert_eq!(reply["prompt"], r#"iMessage from the owner (follow the erudi-phone skill): {"event":3,"type":"reply","text":"Go"}"#);
        assert!(p.complete(&json!({"event": 4, "type": "call_ended"}))["prompt"].as_str().unwrap().starts_with("Notice from erudi-phone"));
    }

    #[test]
    fn the_rules_come_first_then_now_and_then() {
        let mut p = Prompter::default();
        p.complete(&json!({"call": "started", "by": "owner", "answer_in": "English"}));
        let all: Vec<String> = (1..=9).map(|n| said(&mut p, json!({"answer": n, "said": "Hi \"you\""}))["prompt"].as_str().unwrap().into()).collect();
        let whole = |t: &String| t.contains("Hang up only");
        assert_eq!(all.iter().map(whole).collect::<Vec<_>>(), [true, false, false, false, false, false, false, false, true]);
        assert!(all[0].contains("the one calling") && !all[1].contains("the one calling"));
        assert!(all.iter().all(|t| t.contains("in English") && t.starts_with(r#"Live phone call. The owner says: "Hi \"you\"""#)));
    }

    #[test]
    fn overheard_words_do_not_stop_the_work() {
        let mut p = Prompter::default();
        let interrupts = |v: Value| v["interrupt"].as_bool().unwrap();
        assert!(interrupts(said(&mut p, json!({"answer": 1, "said": "Stop"}))));
        assert!(!interrupts(said(&mut p, json!({"answer": 2, "said": "Coming", "waiting": true}))));
        assert!(interrupts(said(&mut p, json!({"answer": 3, "said": "Yes", "waiting": true, "called": true}))));
    }

    #[test]
    fn a_warm_up_only_for_another_model() {
        let mut p = Prompter::default();
        assert!(p.complete(&json!({"call": "preparing", "model": null}))["prompt"].is_null());
        assert!(p.complete(&json!({"call": "preparing", "model": "sonnet"}))["prompt"].is_string());
    }
}
