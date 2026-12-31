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
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const TO_CALL: &str = "BlackHole 2ch"; // what FaceTime uses as its microphone
const FROM_CALL: &str = "BlackHole 16ch"; // what FaceTime uses as its speaker

struct Element(AXUIElementRef);

impl Drop for Element {
    fn drop(&mut self) {
        unsafe { core_foundation::base::CFRelease(self.0 as CFTypeRef) }
    }
}

impl Clone for Element {
    fn clone(&self) -> Self {
        unsafe { core_foundation::base::CFRetain(self.0 as CFTypeRef) };
        Self(self.0)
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
            .map(|a| separate(&self.text(a))).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" | ")
    }
}

/// A caller chooses their own name: it must not look like two pieces of a banner.
fn separate(value: &str) -> String {
    value.replace('|', "/")
}

/// Remembered while the program lives: this is asked several times a second.
fn pids(app: &str) -> Vec<i32> {
    static KNOWN: Mutex<BTreeMap<String, Vec<i32>>> = Mutex::new(BTreeMap::new());
    if let Some(pids) = KNOWN.lock().unwrap().get(app)
        && pids.iter().all(|p| unsafe { libc::kill(*p, 0) } == 0)
    {
        return pids.clone();
    }
    let Ok(found) = process::run(Command::new("/usr/bin/pgrep").args(["-x", app]), Duration::from_secs(5)) else { return Vec::new() };
    let pids: Vec<i32> = found.out.lines().filter_map(|l| l.trim().parse().ok()).collect();
    if !pids.is_empty() {
        KNOWN.lock().unwrap().insert(app.into(), pids.clone());
    }
    pids
}

/// Every visible element of these programs, menus left out.
fn walk(apps: &[&str], visit: &mut impl FnMut(usize, &Element) -> bool) {
    for app in apps {
        for pid in pids(app) {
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
                if !visit(depth, &element) {
                    return;
                }
                if depth < 14 {
                    stack.extend(element.children().into_iter().rev().map(|c| (depth + 1, c)));
                }
            }
        }
    }
}

/// `ask`: macOS shows its own window when the permission is missing.
pub fn trusted(ask: bool) -> bool {
    let key = CFString::from("AXTrustedCheckOptionPrompt" as &str);
    let options = CFDictionary::from_CFType_pairs(&[(key.as_CFType(), CFBoolean::from(ask).as_CFType())]);
    unsafe { AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef()) }
}

/// The banner of a call is drawn like an iPhone app, and such apps show their buttons to other programs only when a setting of macOS is on.
/// A restart of the Mac can switch it off: seen on 30 December 2026, when calls stopped working until then.
/// Returns whether it is on, and whether it had to be switched on.
pub fn show_buttons() -> (bool, bool) {
    let library = unsafe { libc::dlopen(c"/usr/lib/libAccessibility.dylib".as_ptr(), libc::RTLD_LAZY) };
    if library.is_null() {
        return (false, false);
    }
    let set = unsafe { libc::dlsym(library, c"_AXSApplicationAccessibilitySetEnabled".as_ptr()) };
    if set.is_null() {
        return (false, false);
    }
    let set: extern "C" fn(libc::c_int) = unsafe { std::mem::transmute(set) };
    // Read from outside: the library remembers the value it had when this program started.
    let on = || process::run(Command::new("/usr/bin/defaults").args(["read", "com.apple.Accessibility", "ApplicationAccessibilityEnabled"]), Duration::from_secs(5)).is_ok_and(|o| o.out.trim() == "1");
    if on() {
        return (true, false);
    }
    // For the same reason, "on" alone could change nothing.
    set(0);
    set(1);
    std::thread::sleep(Duration::from_millis(300));
    let repaired = on();
    eprintln!("the buttons of calls were hidden, setting switched on: {repaired}");
    (repaired, repaired)
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}
#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const libc::c_char) -> *mut libc::c_void;
    fn sel_registerName(name: *const libc::c_char) -> *mut libc::c_void;
    fn objc_msgSend();
}

/// Whether macOS lets this program listen. It asks at the first call.
pub fn may_listen() -> bool {
    let send: extern "C" fn(*mut libc::c_void, *mut libc::c_void, CFTypeRef) -> isize = unsafe { std::mem::transmute(objc_msgSend as unsafe extern "C" fn()) };
    let audio = CFString::new("soun");
    let status = send(unsafe { objc_getClass(c"AVCaptureDevice".as_ptr()) }, unsafe { sel_registerName(c"authorizationStatusForMediaType:".as_ptr()) }, audio.as_CFTypeRef());
    status == 3
}

/// Both ends of the line, as calls need them.
pub fn devices() -> Result<()> {
    check_rate(FROM_CALL, device(FROM_CALL, true)?.default_input_config()?.sample_rate())?;
    check_rate(TO_CALL, device(TO_CALL, false)?.default_output_config()?.sample_rate())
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
    /// macOS wants the call confirmed.
    Asking,
    Incoming,
    Ringing,
    Connected,
}

const HANG_UP: [&str; 2] = ["Raccrocher", "End"];
const CALL: [&str; 2] = ["Appeler", "Call"];
const ACCEPT: [&str; 4] = ["Accepter", "Répondre", "Accept", "Answer"];
const DECLINE: [&str; 2] = ["Refuser", "Decline"];

/// A button with exactly this name.
fn is_button(text: &str, names: &[&str]) -> bool {
    text.starts_with("AXButton") && text.split(" | ").any(|part| names.contains(&part.trim()))
}

fn has_button<T: AsRef<str>>(texts: &[T], names: &[&str]) -> bool {
    texts.iter().any(|t| is_button(t.as_ref(), names))
}

/// What one FaceTime banner is about.
fn state_of<T: AsRef<str>>(banner: &[T]) -> State {
    if has_button(banner, &HANG_UP) {
        if banner.iter().any(|t| has_clock(t.as_ref())) { State::Connected } else { State::Ringing }
    } else if has_button(banner, &ACCEPT) && has_button(banner, &DECLINE) {
        State::Incoming
    } else if has_button(banner, &CALL) {
        State::Asking
    } else {
        State::Idle
    }
}

/// Who the banner names: everything before ", FaceTime audio". A video call would turn the camera on, so it does not count. "Maybe: Owner", or a group with the owner in it, is somebody else.
fn is_from<T: AsRef<str>>(banner: &[T], owner: &str) -> bool {
    let owner = plain(owner);
    let owner = owner.trim();
    !owner.is_empty() && banner.iter().flat_map(|t| t.as_ref().split(" | ")).filter_map(|part| part.strip_suffix(", FaceTime audio").or(part.strip_suffix(", FaceTime Audio"))).any(|who| who.trim() == owner)
}

type Banner = Vec<(String, Element)>;

/// The FaceTime banners on screen. Only them: other notifications can hold names, times and buttons that look alike.
fn banners() -> Vec<Banner> {
    let mut found: Vec<Banner> = Vec::new();
    let mut inside = None;
    walk(&["NotificationCenter"], &mut |depth, e| {
        let text = plain(&e.describe());
        if inside.is_some_and(|top| depth <= top) {
            inside = None;
        }
        if inside.is_none() && text.contains("FACETIME_NOTIFICATION") {
            inside = Some(depth);
            found.push(Vec::new());
        }
        if let (Some(_), Some(banner)) = (inside, found.last_mut()) {
            banner.push((text, e.clone()));
        }
        true
    });
    found
}

fn texts(banner: &Banner) -> Vec<&str> {
    banner.iter().map(|(text, _)| text.as_str()).collect()
}

fn press(banner: &Banner, names: &[&str]) -> bool {
    banner.iter().find(|(text, _)| is_button(text, names)).is_some_and(|(_, e)| e.press())
}

fn find(state: State) -> Option<Banner> {
    banners().into_iter().find(|b| state_of(&texts(b)) == state)
}

pub fn state() -> State {
    let all: Vec<State> = banners().iter().map(|b| state_of(&texts(b))).collect();
    [State::Connected, State::Ringing, State::Asking, State::Incoming].into_iter().find(|s| all.contains(s)).unwrap_or(State::Idle)
}

/// The screen can be read wrong once: `Idle` only counts when it lasts.
fn wait_for(wanted: &[State], limit: u64) -> Option<State> {
    let deadline = Instant::now() + Duration::from_secs(limit);
    let mut idle = 0;
    while Instant::now() < deadline {
        let state = state();
        idle = if state == State::Idle { idle + 1 } else { 0 };
        if wanted.contains(&state) && (state != State::Idle || idle >= SURE) {
            return Some(state);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    None
}

const SURE: usize = 5;

/// Returns when the call has ended, or when `leave` says so.
pub fn wait_for_end(mut leave: impl FnMut() -> bool) {
    let mut gone = 0;
    while gone < SURE && !leave() {
        // The banner may have been put away while the call goes on in a window.
        gone = if state() == State::Connected || hang_up_button().is_some() { 0 } else { gone + 1 };
        std::thread::sleep(Duration::from_millis(400));
    }
}

/// In a window of FaceTime or Phone, for want of a banner.
fn hang_up_button() -> Option<Element> {
    let mut found = None;
    walk(&["FaceTime", "Phone"], &mut |_, e| {
        if is_button(&plain(&e.describe()), &HANG_UP) {
            found = Some(e.clone());
        }
        found.is_none()
    });
    found
}

/// False when a call is still there afterwards.
pub fn hang_up() -> bool {
    for _ in 0..3 {
        let pressed = find(State::Connected).or_else(|| find(State::Ringing)).is_some_and(|b| press(&b, &HANG_UP)) || hang_up_button().is_some_and(|b| b.press());
        if !pressed && matches!(state(), State::Idle | State::Incoming) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    !matches!(state(), State::Connected | State::Ringing)
}

/// Where the sound of the call is available. Both stop when this is dropped.
pub struct Line {
    _in: cpal::Stream,
    _out: cpal::Stream,
    pub heard: mpsc::Receiver<Vec<f32>>,
    /// What was heard just before the call was known to be answered.
    pub early: Vec<Vec<f32>>,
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
        Ok(Self { _in, _out, heard, early: Vec::new() })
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
    show_buttons();
    if !trusted(true) {
        bail!("Erudi Phone is not allowed to press the call button (System Settings > Privacy & Security > Accessibility)");
    }
    if state() != State::Idle {
        bail!("another call is in progress");
    }
    process::run(Command::new("/usr/bin/open").args(["-g", &format!("facetime-audio://{owner}")]), Duration::from_secs(10))?;
    if wait_for(&[State::Asking], 20).is_none() {
        // The layout of the banner changes with macOS: what there was helps to repair it.
        let mut seen = Vec::new();
        walk(&["NotificationCenter"], &mut |_, e| {
            seen.push(plain(&e.describe()));
            true
        });
        let banner = seen.iter().any(|t| t.contains("FACETIME_NOTIFICATION"));
        eprintln!("no call button, banner {banner}, {} elements", seen.len());
        if banner {
            bail!("macOS shows the call but hides its buttons: restart the Mac, then run erudi-phone check");
        }
        bail!("macOS did not offer the call");
    }
    if !find(State::Asking).is_some_and(|b| press(&b, &CALL)) {
        bail!("the call button could not be pressed");
    }
    let answered = match wait_for(&[State::Ringing, State::Connected], 10) {
        Some(_) => wait_for(&[State::Connected, State::Idle], 60) == Some(State::Connected),
        None => {
            hang_up();
            bail!("the call did not start");
        }
    };
    if !answered {
        hang_up();
        bail!("no answer");
    }
    Ok(())
}

/// Waits for an incoming call from the owner. Calls from anyone else are left alone.
pub fn wait_for_owner(owner: impl Fn() -> Option<String>) -> String {
    let mut reported = false;
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let Some(banner) = find(State::Incoming) else {
            reported = false;
            continue;
        };
        match owner() {
            Some(name) if is_from(&texts(&banner), &name) => return name,
            // Who else calls is nobody's business. The banner is only noted to help with the setting.
            name if !std::mem::replace(&mut reported, true) => match name {
                None => eprintln!("incoming call left alone, answer_calls_from is not set. Its banner says: {:?}", texts(&banner)),
                Some(_) => eprintln!("incoming call left alone: not an audio call from the name in answer_calls_from"),
            },
            _ => {}
        }
    }
}

/// Picks up, on the very banner that names the owner.
pub fn pick_up(owner: &str) -> Result<()> {
    let banner = banners().into_iter().find(|b| state_of(&texts(b)) == State::Incoming && is_from(&texts(b), owner)).context("the call is gone")?;
    if !press(&banner, &ACCEPT) {
        bail!("the call could not be picked up");
    }
    if wait_for(&[State::Connected], 15).is_none() {
        hang_up();
        bail!("the call did not connect");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn banner(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|t| plain(t)).collect()
    }
    fn state(texts: &[&str]) -> State {
        state_of(&banner(texts))
    }

    /// Texts seen on macOS 26.5 in French.
    #[test]
    fn follows_the_banner() {
        assert_eq!(state(&[]), State::Idle);
        assert_eq!(state(&["AXButton | Appeler", "AXGenericElement | Owner, Cliquez pour appeler", "AvatarView | FaceTime audio"]), State::Asking);
        assert_eq!(state(&["\u{202a}Owner\u{202c}, FaceTime\u{a0}audio…", "AXButton | Raccrocher"]), State::Ringing);
        assert_eq!(state(&["\u{202a}Owner\u{202c}, FaceTime\u{a0}audio\u{a0}- , 0:00", "AXButton | Raccrocher"]), State::Connected);
        assert_eq!(state(&["Owner, FaceTime audio", "14:32", "End of the week"]), State::Idle, "a missed call is not a call");
    }

    /// Layout seen on macOS 26.5 in French.
    #[test]
    fn picks_up_only_for_the_owner() {
        let from = |who: &str| banner(&[&format!("AXGenericElement | {who}, FaceTime\u{a0}audio"), "AXButton | Messagerie en direct", "AXButton | Refuser avec un message", "AXButton | Refuser", "AXButton | Répondre"]);
        assert_eq!(state_of(&from("Owner")), State::Incoming);
        assert!(is_from(&from("\u{202a}Owner\u{202c}"), "Owner"));
        for other in ["Peut-être : Owner", "Owner et 2 autres", "Owner, Bob", "Bob, Owner", "Someone", "Owner Junior", ""] {
            assert!(!is_from(&from(other), "Owner"), "{other}");
        }
        assert!(!is_from(&from(&separate("Maybe: Bob | Owner")), "Owner"), "a name made to look like the owner's");
        assert!(!is_from(&from("Owner"), "") && !is_from(&from(""), " "), "no name, no call");
        assert!(!is_from(&["AXGenericElement | Owner, FaceTime vidéo"], "Owner"), "the camera stays off");
        assert_eq!(state(&["AXButton | Accepter", "Refuser les réunions"]), State::Idle);
    }

    /// On this Mac: cargo test how_long -- --ignored --nocapture
    #[test]
    #[ignore]
    fn how_long() {
        for _ in 0..3 {
            let start = Instant::now();
            let mut n = 0;
            walk(&["NotificationCenter"], &mut |_, _| { n += 1; true });
            println!("notification centre: {n} elements in {:?}", start.elapsed());
        }
        let start = Instant::now();
        let _ = process::run(Command::new("/usr/bin/pgrep").args(["-x", "NotificationCenter"]), Duration::from_secs(5));
        println!("pgrep: {:?}", start.elapsed());
        let config = crate::config::load().unwrap();
        for _ in 0..2 {
            let start = Instant::now();
            let _key = crate::speaker::mistral_key().unwrap();
            println!("key: {:?}", start.elapsed());
            let start = Instant::now();
            let tools = crate::tools::CallTools::new(&config).unwrap();
            println!("tools: {:?}", start.elapsed());
            drop(tools);
            let start = Instant::now();
            let line = Line::open(Arc::default());
            println!("line: {:?} {}", start.elapsed(), line.map(|_| "ok".into()).unwrap_or_else(|e| e.to_string()));
        }
    }

    #[test]
    fn a_clock_is_not_any_colon() {
        for no in ["_NS:15 | FaceTime audio", "12:", ":30", "a:10", "1:2", "123:45"] {
            assert!(!has_clock(no), "{no}");
        }
        assert!(has_clock("x 00:22"));
    }
}
