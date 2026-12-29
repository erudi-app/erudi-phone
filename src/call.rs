//! Places a FaceTime Audio call and follows it: the buttons macOS shows, and the sound going both ways.

use crate::{ear, process, speaker::Player};
use accessibility_sys::*;
use anyhow::{Context, Result, bail};
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::CFString;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const TO_CALL: &str = "BlackHole 2ch"; // what FaceTime uses as its microphone
const FROM_CALL: &str = "BlackHole 16ch"; // what FaceTime uses as its speaker
const APPS: [&str; 5] = ["NotificationCenter", "FaceTime", "Phone", "UIKitSystem", "CoreServicesUIAgent"];

struct Element(AXUIElementRef);

impl Drop for Element {
    fn drop(&mut self) {
        unsafe { core_foundation::base::CFRelease(self.0 as CFTypeRef) }
    }
}

impl Element {
    fn attribute(&self, name: &str) -> Option<CFType> {
        let mut value: CFTypeRef = std::ptr::null();
        let error = unsafe { AXUIElementCopyAttributeValue(self.0, CFString::new(name).as_concrete_TypeRef(), &mut value) };
        (error == kAXErrorSuccess && !value.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(value) })
    }

    fn text(&self, name: &str) -> String {
        self.attribute(name).and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string()).unwrap_or_default()
    }

    fn children(&self) -> Vec<Element> {
        let Some(value) = self.attribute("AXChildren") else { return Vec::new() };
        if !value.instance_of::<CFArray>() {
            return Vec::new();
        }
        let list: CFArray<CFType> = unsafe { CFArray::wrap_under_get_rule(value.as_CFTypeRef() as CFArrayRef) };
        list.iter().map(|c| unsafe {
            core_foundation::base::CFRetain(c.as_CFTypeRef());
            Element(c.as_CFTypeRef() as AXUIElementRef)
        }).collect()
    }

    fn press(&self) -> bool {
        unsafe { AXUIElementPerformAction(self.0, CFString::new("AXPress").as_concrete_TypeRef()) == kAXErrorSuccess }
    }

    fn describe(&self) -> String {
        ["AXRole", "AXSubrole", "AXIdentifier", "AXTitle", "AXDescription", "AXValue", "AXHelp"].iter()
            .map(|a| self.text(a)).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" | ")
    }
}

/// Every visible element of the programs that can show a call, menus left out.
fn walk(visit: &mut impl FnMut(&str, usize, &Element) -> bool) {
    for app in APPS {
        let Ok(found) = process::run(Command::new("/usr/bin/pgrep").args(["-x", app]), Duration::from_secs(5)) else { continue };
        for pid in found.out.lines().filter_map(|l| l.trim().parse::<i32>().ok()) {
            let root = Element(unsafe { AXUIElementCreateApplication(pid) });
            unsafe { AXUIElementSetMessagingTimeout(root.0, 0.5) };
            let mut stack = vec![(0, root)];
            let mut seen = 0;
            while let Some((depth, element)) = stack.pop() {
                seen += 1;
                if seen > 600 {
                    break;
                }
                if element.text("AXRole").starts_with("AXMenu") {
                    continue;
                }
                if !visit(app, depth, &element) {
                    return;
                }
                if depth < 14 {
                    stack.extend(element.children().into_iter().rev().map(|c| (depth + 1, c)));
                }
            }
        }
    }
}

fn trusted() -> bool {
    let ask = CFString::from("AXTrustedCheckOptionPrompt" as &str);
    let options = CFDictionary::from_CFType_pairs(&[(ask.as_CFType(), CFBoolean::true_value().as_CFType())]);
    unsafe { AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef()) }
}

fn device(name: &str, input: bool) -> Result<cpal::Device> {
    let host = cpal::default_host();
    let mut all = if input { host.input_devices()?.collect::<Vec<_>>() } else { host.output_devices()?.collect() }.into_iter();
    all.find(|d| d.to_string().contains(name)).with_context(|| format!("audio device {name} is missing"))
}

/// What the call banner says, whatever kind of spaces and invisible marks macOS puts in it.
fn plain(text: &str) -> String {
    text.chars().filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|c| if c.is_whitespace() { ' ' } else { c }).collect()
}

/// The banner shows a running clock ("0:07", "00:07", "1:02:03") as soon as the other side has answered.
fn has_clock(text: &str) -> bool {
    text.split(' ').any(|word| {
        let parts: Vec<&str> = word.split(':').collect();
        parts.len() >= 2 && parts.iter().all(|p| (1..=2).contains(&p.len()) && p.chars().all(|c| c.is_ascii_digit())) && parts[1..].iter().all(|p| p.len() == 2)
    })
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum State {
    Idle,
    Asking,
    Ringing,
    Connected,
}

fn state_of(texts: &[String]) -> State {
    let has = |what: &str| texts.iter().any(|t| t.contains(what));
    if has("Cliquez pour appeler") || has("Click to Call") {
        State::Asking
    } else if !has("Raccrocher") && !has("End") && !has("FaceTime audio") && !has("FaceTime Audio") {
        State::Idle
    } else if texts.iter().any(|t| has_clock(t)) {
        State::Connected
    } else {
        State::Ringing
    }
}

/// Texts of the call banner and of the Phone window; the rest of the notification centre is ignored.
fn call_texts() -> Vec<String> {
    let mut texts = Vec::new();
    let mut banner = None;
    walk(&mut |app, depth, e| {
        let text = plain(&e.describe());
        if app == "NotificationCenter" {
            if banner.is_some_and(|b| depth <= b) {
                banner = None;
            }
            if text.contains("FACETIME_NOTIFICATION") {
                banner = Some(depth);
            }
            if banner.is_none() {
                return true;
            }
        }
        texts.push(text);
        true
    });
    texts
}

fn press(label: &str) -> bool {
    let mut pressed = false;
    walk(&mut |_, _, e| {
        if !pressed && e.text("AXRole") == "AXButton" && [e.text("AXTitle"), e.text("AXDescription")].iter().any(|t| plain(t).trim() == label) {
            pressed = e.press();
        }
        !pressed
    });
    pressed
}

fn wait_for(wanted: &[State], limit: u64) -> Option<State> {
    let deadline = Instant::now() + Duration::from_secs(limit);
    while Instant::now() < deadline {
        let state = state_of(&call_texts());
        if wanted.contains(&state) {
            return Some(state);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    None
}

/// Where the sound of the call is available. Both stop when this is dropped.
pub struct Line {
    _in: cpal::Stream,
    _out: cpal::Stream,
    pub heard: mpsc::Receiver<Vec<f32>>,
}

impl Line {
    pub fn open(player: Arc<Player>) -> Result<Self> {
        let (tx, heard) = mpsc::channel();
        let input = device(FROM_CALL, true)?;
        let config = input.default_input_config()?;
        let channels = config.channels() as usize;
        check_rate(FROM_CALL, config.sample_rate())?;
        let _in = input.build_input_stream(config.into(), move |data: &[f32], _: &_| {
            let _ = tx.send(data.chunks(channels).map(|frame| frame[0]).collect());
        }, |e| eprintln!("listening: {e}"), None)?;
        let output = device(TO_CALL, false)?;
        let config = output.default_output_config()?;
        let channels = config.channels() as usize;
        check_rate(TO_CALL, config.sample_rate())?;
        let _out = output.build_output_stream(config.into(), move |out: &mut [f32], _: &_| player.fill(out, channels), |e| eprintln!("speaking: {e}"), None)?;
        _in.play()?;
        _out.play()?;
        Ok(Self { _in, _out, heard })
    }
}

fn check_rate(name: &str, rate: u32) -> Result<()> {
    if rate as usize != ear::RATE {
        bail!("{name} runs at {rate} Hz instead of {}: change it in Audio MIDI Setup", ear::RATE);
    }
    Ok(())
}

/// Rings the owner. Returns once they have answered, or says why not.
pub fn ring(owner: &str) -> Result<()> {
    if !trusted() {
        bail!("heyboss is not allowed to press the call button (System Settings > Privacy & Security > Accessibility)");
    }
    if state() != State::Idle {
        bail!("another call is in progress");
    }
    process::run(Command::new("/usr/bin/open").args(["-g", &format!("facetime-audio://{owner}")]), Duration::from_secs(10))?;
    if wait_for(&[State::Asking], 20).is_none() {
        bail!("macOS did not offer the call");
    }
    if !press("Appeler") && !press("Call") {
        bail!("the call button could not be pressed");
    }
    wait_for(&[State::Ringing, State::Connected], 10).context("the call did not start")?;
    match wait_for(&[State::Connected, State::Idle], 60) {
        Some(State::Connected) => Ok(()),
        Some(_) => bail!("no answer"),
        None => {
            hang_up();
            bail!("no answer")
        }
    }
}

const ACCEPT: [&str; 4] = ["Accepter", "Répondre", "Accept", "Answer"];
const DECLINE: [&str; 2] = ["Refuser", "Decline"];

/// Texts shown by an incoming FaceTime call, or nothing when there is none.
fn incoming(texts: &[String]) -> bool {
    let button = |names: &[&str]| texts.iter().any(|t| t.starts_with("AXButton") && t.split(" | ").any(|part| names.contains(&part.trim())));
    button(&ACCEPT) && button(&DECLINE)
}

/// The name must be a whole text of its own: "Maybe: Owner", or a group with the owner in it, is somebody else.
fn is_from(texts: &[String], owner: &str) -> bool {
    let owner = plain(owner);
    texts.iter().flat_map(|t| t.split(" | ").flat_map(|part| part.split(", "))).any(|part| part.trim() == owner.trim())
}

/// Waits for an incoming call, and says whether it is from the owner. Looks at nothing but whether a banner is there most of the time.
pub fn wait_for_owner(owner: Option<&str>) -> bool {
    let mut reported = false;
    loop {
        std::thread::sleep(Duration::from_millis(700));
        if !banner() {
            reported = false;
            continue;
        }
        let texts = call_texts();
        if !incoming(&texts) {
            continue;
        }
        if owner.is_some_and(|o| is_from(&texts, o)) {
            return true;
        }
        if !std::mem::replace(&mut reported, true) {
            eprintln!("incoming call not picked up, the banner says: {texts:?}");
        }
    }
}

fn banner() -> bool {
    static PID: Mutex<Option<i32>> = Mutex::new(None);
    let mut pid = PID.lock().unwrap();
    if !pid.is_some_and(|p| unsafe { libc::kill(p, 0) } == 0) {
        *pid = process::run(Command::new("/usr/bin/pgrep").args(["-x", "NotificationCenter"]), Duration::from_secs(5)).ok()
            .and_then(|o| o.out.lines().next().and_then(|l| l.trim().parse().ok()));
    }
    let Some(pid) = *pid else { return false };
    let root = Element(unsafe { AXUIElementCreateApplication(pid) });
    unsafe { AXUIElementSetMessagingTimeout(root.0, 0.5) };
    !root.children().is_empty()
}

/// Picks up. The caller has been checked by `wait_for_owner`; checked again, the banner may have changed.
pub fn pick_up(owner: &str) -> Result<()> {
    let texts = call_texts();
    if !incoming(&texts) || !is_from(&texts, owner) {
        bail!("the call is gone");
    }
    if !ACCEPT.iter().any(|label| press(label)) {
        bail!("the call could not be picked up");
    }
    wait_for(&[State::Connected], 15).context("the call did not connect")?;
    Ok(())
}

pub fn state() -> State {
    state_of(&call_texts())
}

pub fn hang_up() {
    if !press("Raccrocher") {
        press("End");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(texts: &[&str]) -> State {
        state_of(&texts.iter().map(|t| plain(t)).collect::<Vec<_>>())
    }

    /// Texts seen on macOS 26.5 in French.
    #[test]
    fn follows_the_banner() {
        assert_eq!(state(&[]), State::Idle);
        assert_eq!(state(&["AXButton | Appeler", "AXGenericElement | Owner, Cliquez pour appeler", "AvatarView | FaceTime audio"]), State::Asking);
        assert_eq!(state(&["\u{202a}Owner\u{202c}, FaceTime\u{a0}audio…", "AXButton | Raccrocher"]), State::Ringing);
        assert_eq!(state(&["\u{202a}Owner\u{202c}, FaceTime\u{a0}audio\u{a0}- , 0:00", "AXButton | Raccrocher"]), State::Connected);
        assert_eq!(state(&["_NS:15 | FaceTime audio\u{202f}1:02:03"]), State::Connected);
    }

    /// Layout supposed from the outgoing banner, to be confirmed by a real call.
    #[test]
    fn picks_up_only_for_the_owner() {
        let banner = |who: &str| [format!("AXGroup | {who}, FaceTime\u{a0}audio"), "AXButton | Accepter".into(), "AXButton | Refuser".into()].map(|t| plain(&t)).to_vec();
        assert!(incoming(&banner("Owner")) && is_from(&banner("\u{202a}Owner\u{202c}"), "Owner"));
        for other in ["Peut-être : Owner", "Owner et 2 autres", "Someone", "Owner Junior"] {
            assert!(!is_from(&banner(other), "Owner"), "{other}");
        }
        assert!(!incoming(&["AXButton | Raccrocher".into(), "Accepter les réunions".into()]));
    }

    #[test]
    fn a_clock_is_not_any_colon() {
        for no in ["_NS:15 | FaceTime audio", "12:", ":30", "a:10", "1:2", "123:45"] {
            assert!(!has_clock(no), "{no}");
        }
        assert!(has_clock("x 00:22"));
    }
}
