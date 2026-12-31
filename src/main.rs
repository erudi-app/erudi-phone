mod call;
mod check;
mod codex;
mod config;
mod conversation;
mod core;
mod ear;
mod imessage;
mod live;
mod pitch;
mod process;
mod prompt;
mod recognizer;
mod service;
mod speaker;
mod tools;
mod update;
mod voice;

use clap::{Parser, Subcommand};
use service::Request;
use std::io::Read;

/// Erudi Phone: reach the owner of this Mac by iMessage or by phone. Output is one JSON object per line.
#[derive(Parser)]
#[command(version, after_help = "Exit codes: 0 ok, 1 failed, 3 sending is switched off, 4 uncertain (do not send again), 5 looks like a loop.")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Send a message; opens a topic, reminded hourly until answered
    Send {
        /// Message text, or - to read it from standard input
        text: String,
        /// Follow up on an existing topic instead of opening one
        #[arg(long)]
        topic: Option<i64>,
        /// Plain information: no topic, no reminder
        #[arg(long)]
        no_reply: bool,
    },
    /// Open topics, unseen events and last message
    Status,
    /// Is everything there for messages and calls? Repairs what it can, and says what to do about the rest
    Check {
        /// For a program
        #[arg(long)]
        json: bool,
    },
    /// Mark a topic as settled
    Close { topic: i64 },
    /// Put a topic back to waiting
    Reopen { topic: i64 },
    /// Print one line per event as it arrives (used by the Claude Code mod)
    Listen,
    /// Mark an event as delivered to the conversation (used by the Claude Code mod)
    Seen { event: i64 },
    /// Load the background service
    Install {
        /// The owner's phone number (+15551234567) or Apple Account address, as Messages shows it
        #[arg(long)]
        owner: Option<String>,
        /// Conversation with the owner, as numbered in the Messages database, instead of --owner
        #[arg(long, conflicts_with = "owner")]
        chat_id: Option<i64>,
    },
    /// Install the latest version now. The service also does it by itself, once a day
    Update,
    /// Remove the background service, keep the history
    Uninstall,
    /// Phone the owner. The agent's words are spoken, the owner's come back as events
    Call {
        /// What to say once the owner has picked up and spoken, or - to read it from standard input
        opening: String,
    },
    /// Hang up
    Hangup,
    /// Connect an agent that has no plugin for it. Keep it running
    Connect {
        #[arg(value_enum)]
        agent: Agent,
        /// The open session that receives the messages and calls
        #[arg(long, default_value = "main")]
        session: String,
    },
    /// Speak during a call: one JSON object per line on standard input (used by the Claude Code mod)
    #[command(hide = true)]
    Speak,
    #[command(hide = true)]
    Service,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Agent {
    Codex,
}

fn main() {
    let code = run(Cli::parse().command).unwrap_or_else(|e| {
        println!("{}", serde_json::json!({"error": format!("{e:#}")}));
        eprintln!("{e:#}");
        1
    });
    std::process::exit(code);
}

fn run(command: Cmd) -> anyhow::Result<i32> {
    let show = |value| {
        println!("{value}");
        Ok(0)
    };
    match command {
        Cmd::Send { mut text, topic, no_reply } => {
            if text == "-" {
                text.clear();
                std::io::stdin().read_to_string(&mut text)?;
            }
            service::ask(&Request::Send { text, topic, reply: !no_reply })
        }
        Cmd::Check { json } => service::check(json),
        Cmd::Status => service::ask(&Request::Status),
        Cmd::Close { topic } => service::ask(&Request::Close { topic }),
        Cmd::Reopen { topic } => service::ask(&Request::Reopen { topic }),
        Cmd::Listen => service::ask(&Request::Listen),
        Cmd::Seen { event } => service::ask(&Request::Seen { event }),
        Cmd::Install { owner, chat_id } => show(service::install(owner, chat_id)?),
        Cmd::Update => show(update::now(service::in_call())?),
        Cmd::Uninstall => show(service::uninstall()?),
        Cmd::Call { mut opening } => {
            if opening == "-" {
                opening.clear();
                std::io::stdin().read_to_string(&mut opening)?;
            }
            service::ask(&Request::Call { opening })
        }
        Cmd::Hangup => service::ask(&Request::Hangup),
        Cmd::Connect { agent: Agent::Codex, session } => codex::connect(&session),
        Cmd::Speak => service::speak(),
        Cmd::Service => service::run().map(|()| 0),
    }
}
