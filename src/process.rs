//! Runs other programs with a time limit, so that none of them can freeze the service.

use anyhow::{Context, Result, bail};
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub struct Output {
    pub ok: bool,
    pub out: String,
    pub err: String,
}

/// An error means that the program did not start, or was stopped after `limit`.
pub fn run(command: &mut Command, limit: Duration) -> Result<Output> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().with_context(|| format!("cannot run {name}"))?;
    // Both pipes are drained while waiting, or a talkative program would block.
    let (out, err) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() > deadline {
            child.kill()?;
            child.wait()?;
            bail!("{name} took too long");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let read = |pipe: std::sync::mpsc::Receiver<String>| pipe.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
    Ok(Output { ok: status.success(), out: read(out), err: read(err) })
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> std::sync::mpsc::Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        let _ = tx.send(String::from_utf8_lossy(&bytes).into_owned());
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str, limit: u64) -> Result<Output> {
        run(Command::new("/bin/sh").args(["-c", script]), Duration::from_secs(limit))
    }

    #[test]
    fn reports_what_happened() {
        let bad = sh("echo out; echo bad >&2; exit 1", 5).unwrap();
        assert_eq!((bad.ok, bad.out.as_str(), bad.err.as_str()), (false, "out\n", "bad\n"));
        assert_eq!(sh("yes | head -c 300000", 5).unwrap().out.len(), 300_000);
        assert!(run(&mut Command::new("/no/such/program"), Duration::from_secs(1)).is_err());
    }

    #[test]
    fn a_frozen_program_is_stopped() {
        let start = Instant::now();
        assert!(sh("sleep 20", 1).is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
