//! Feasibility test of FaceTime Audio calls. No AI here: does it ring, and can both sides hear each other?

use crate::{config, process};
use accessibility_sys::*;
use anyhow::{Context, Result, bail};
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::CFString;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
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

    fn actions(&self) -> Vec<String> {
        let mut names: CFArrayRef = std::ptr::null();
        if unsafe { AXUIElementCopyActionNames(self.0, &mut names) } != kAXErrorSuccess || names.is_null() {
            return Vec::new();
        }
        let names: CFArray<CFString> = unsafe { CFArray::wrap_under_create_rule(names) };
        names.iter().map(|n| n.to_string()).collect()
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

fn look() {
    walk(&mut |app, depth, e| {
        let actions = e.actions();
        println!("{app:<20}{}{} {}", "  ".repeat(depth), e.describe(), if actions.is_empty() { String::new() } else { format!("{actions:?}") });
        true
    });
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

/// Records what the other side says. The stream stops when it is dropped.
fn record() -> Result<(cpal::Stream, Arc<Mutex<Vec<f32>>>, u32)> {
    let device = device(FROM_CALL, true)?;
    let config = device.default_input_config()?;
    let channels = config.channels() as usize;
    let heard = Arc::new(Mutex::new(Vec::new()));
    let h = heard.clone();
    let rate = config.sample_rate();
    let stream = device.build_input_stream(config.into(), move |data: &[f32], _: &_| {
        h.lock().unwrap().extend(data.chunks(channels).map(|frame| frame[0]));
    }, |e| eprintln!("recording: {e}"), None)?;
    stream.play()?;
    Ok((stream, heard, rate))
}

/// Plays a 48 kHz mono 16-bit WAV file into the call and waits for its end.
fn play(file: &Path) -> Result<()> {
    let samples: Vec<f32> = hound::WavReader::open(file)?.samples::<i16>().map(|s| s.map(|s| s as f32 / 32768.0)).collect::<Result<_, _>>()?;
    let device = device(TO_CALL, false)?;
    let config = device.default_output_config()?;
    let (channels, rate) = (config.channels() as usize, config.sample_rate());
    if rate != 48_000 {
        bail!("{TO_CALL} runs at {rate} Hz, 48000 expected");
    }
    let length = Duration::from_secs_f64(samples.len() as f64 / rate as f64);
    let mut next = samples.into_iter();
    let stream = device.build_output_stream(config.into(), move |out: &mut [f32], _: &_| {
        for frame in out.chunks_mut(channels) {
            frame.fill(next.next().unwrap_or(0.0));
        }
    }, |e| eprintln!("playing: {e}"), None)?;
    stream.play()?;
    std::thread::sleep(length + Duration::from_millis(300));
    Ok(())
}

fn loudness(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

pub fn test(step: &str, audio: Option<&Path>) -> Result<()> {
    println!("allowed to click: {}", trusted());
    match step {
        "look" => look(),
        "ring" => {
            let owner = config::load()?.owner.context("the owner is unknown")?;
            process::run(Command::new("/usr/bin/open").arg(format!("facetime-audio://{owner}")), Duration::from_secs(10))?;
            for _ in 0..3 {
                std::thread::sleep(Duration::from_secs(2));
                println!("---- after {} s", 2);
                look();
            }
        }
        "press" => {
            // The label to press is given as the second argument: nothing else is ever clicked.
            let wanted = audio.context("which label?")?.to_string_lossy().into_owned();
            let mut pressed = false;
            walk(&mut |app, _, e| {
                if !pressed && e.describe().contains(&wanted) && e.actions().iter().any(|a| a == "AXPress") {
                    pressed = e.press();
                    println!("{app}: pressed {:?}: {pressed}", e.describe());
                }
                !pressed
            });
        }
        "sound" => {
            // Without a call: what we say must not come back on the listening side.
            let (_stream, heard, rate) = record()?;
            play(audio.context("which file?")?)?;
            let heard = heard.lock().unwrap();
            println!("recorded {} samples at {rate} Hz, loudness {:.4}", heard.len(), loudness(&heard));
        }
        "talk" => {
            let (stream, heard, rate) = record()?;
            let start = Instant::now();
            play(audio.context("which file?")?)?;
            std::thread::sleep(Duration::from_secs(12));
            drop(stream);
            let heard = heard.lock().unwrap();
            for (i, second) in heard.chunks(rate as usize).enumerate() {
                println!("{i:>3} s  {:.4}", loudness(second));
            }
            let path = config::state_dir().join("call-test.wav");
            let mut wav = hound::WavWriter::create(&path, hound::WavSpec { channels: 1, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int })?;
            for s in heard.iter() {
                wav.write_sample((s.clamp(-1.0, 1.0) * 32767.0) as i16)?;
            }
            wav.finalize()?;
            println!("{:.1} s recorded in {}", start.elapsed().as_secs_f32(), path.display());
        }
        _ => bail!("look, ring, press, sound or talk"),
    }
    Ok(())
}
