//! Reads the Messages database and sends through Messages.app.

use crate::process;
use anyhow::{Context, Result, anyhow};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};
use unicode_normalization::UnicodeNormalization;

/// Seconds between the Unix epoch and Apple's (2001-01-01).
const APPLE_EPOCH: f64 = 978_307_200.0;
const SEND_TIMEOUT: Duration = Duration::from_secs(60);
const RECEIPT_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reaction {
    pub kind: String,
    pub target: String,
    pub added: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Message {
    pub rowid: i64,
    pub guid: String,
    pub text: String,
    pub from_me: bool,
    pub sender: String,
    /// The address of ours this message was sent to.
    pub account: String,
    pub at: f64,
    /// When it was last changed, 0 if never.
    pub edited_at: f64,
    /// Taken back by its author.
    pub unsent: bool,
    /// It has a text that this program could not decode.
    pub unreadable: bool,
    pub quoted: Option<String>,
    pub reaction: Option<Reaction>,
    pub voice: bool,
    pub attachments: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Voice {
    pub path: Option<PathBuf>,
    /// Apple's own transcript, when this Mac has it.
    pub transcript: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Delivery {
    Pending,
    Sent,
    Delivered,
    Failed(i64),
}

#[derive(Debug)]
pub enum SendError {
    /// The message certainly did not leave.
    Refused(String),
    /// It may have left: it must never be sent again automatically.
    Uncertain(String),
}

/// What the rest of the program needs from a phone. Tests replace it.
pub trait Phone: Send + Sync {
    fn send(&self, text: &str) -> Result<String, SendError>;
    fn delivery(&self, guid: &str) -> Delivery;
    /// Messages after `rowid`, plus those edited since `edited_after`, oldest first.
    fn messages(&self, rowid: i64, edited_after: f64) -> Result<Vec<Message>>;
    fn voice(&self, guid: &str) -> Result<Voice>;
    /// The newest message of the whole database.
    fn newest(&self) -> Result<i64>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chat {
    pub guid: String,
    pub sender: String,
    pub account: String,
}

pub struct Messages {
    path: PathBuf,
    chat_id: i64,
}

impl Messages {
    pub fn new(path: PathBuf, chat_id: i64) -> Self {
        Self { path, chat_id }
    }

    fn open(&self) -> Result<Connection> {
        let db = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .context("cannot open the Messages database (Full Disk Access?)")?;
        db.busy_timeout(Duration::from_secs(5))?;
        Ok(db)
    }

    /// The latest iMessage conversation with that person alone. Notes to oneself do not count: from before the agent
    /// had its own account, they would make the owner's address the agent's, and every answer would be ignored.
    pub fn conversation_with(&self, owner: &str) -> Result<i64> {
        self.open()?
            .query_row("SELECT c.ROWID FROM chat c JOIN chat_handle_join j ON j.chat_id=c.ROWID JOIN handle h ON h.ROWID=j.handle_id
                WHERE h.id=?1 COLLATE NOCASE AND c.guid NOT LIKE 'SMS%' AND IFNULL(c.last_addressed_handle, '') COLLATE NOCASE NOT IN ('', h.id)
                AND (SELECT COUNT(*) FROM chat_handle_join o WHERE o.chat_id=c.ROWID)=1 ORDER BY c.ROWID DESC LIMIT 1", [owner], |r| r.get(0))
            .optional()?
            .ok_or_else(|| anyhow!("no iMessage conversation with that owner yet: exchange one message each way first. Is it the number (with its country code) or the address shown for them in Messages on this Mac? An iPhone can write from an email address. To change it: erudi-phone install --owner <number or address>"))
    }

    /// The conversation: exactly one other person, and our own address in it.
    pub fn chat(&self) -> Result<Chat> {
        let db = self.open()?;
        let (guid, account): (String, Option<String>) = db
            .query_row("SELECT guid, last_addressed_handle FROM chat WHERE ROWID=?", [self.chat_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .ok_or_else(|| anyhow!("no conversation {}", self.chat_id))?;
        let people: Vec<String> = db
            .prepare("SELECT h.id FROM chat_handle_join j JOIN handle h ON h.ROWID=j.handle_id WHERE j.chat_id=?")?
            .query_map([self.chat_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        match (people.as_slice(), account) {
            ([sender], Some(account)) if !account.is_empty() => Ok(Chat { guid, sender: sender.clone(), account }),
            _ => Err(anyhow!("conversation {} is not one-to-one", self.chat_id)),
        }
    }

    fn receipt(&self, text: &str, after: i64) -> Result<Option<String>> {
        let wanted = canonical(text);
        Ok(self.messages(after, f64::MAX)?.into_iter().find(|m| m.from_me && canonical(&m.text) == wanted).map(|m| m.guid))
    }
}

fn canonical(text: &str) -> String {
    text.trim().nfc().collect()
}

const SELECT: &str = "SELECT m.ROWID, m.guid, m.text, m.attributedBody, m.is_from_me, h.id, m.destination_caller_id, m.date,
    m.date_edited, m.date_retracted, m.thread_originator_guid, m.associated_message_type, m.associated_message_guid,
    m.associated_message_emoji, m.is_audio_message, (SELECT count(*) FROM message_attachment_join a WHERE a.message_id=m.ROWID)
    FROM message m JOIN chat_message_join j ON j.message_id=m.ROWID LEFT JOIN handle h ON h.ROWID=m.handle_id
    WHERE j.chat_id=?1 AND m.item_type=0 AND m.service LIKE 'iMessage%' AND (m.ROWID>?2 OR m.date_edited>?3) ORDER BY m.ROWID";

fn read(row: &Row) -> rusqlite::Result<Message> {
    let text = |i| -> rusqlite::Result<String> { Ok(row.get::<_, Option<String>>(i)?.unwrap_or_default()) };
    let int = |i| -> rusqlite::Result<i64> { Ok(row.get::<_, Option<i64>>(i)?.unwrap_or(0)) };
    let edited = int(8)?.max(int(9)?);
    let mut body = text(2)?;
    let mut unreadable = false;
    if body.is_empty() || edited > 0 {
        // After an edit the plain column can be stale: only the attributed body counts.
        let stored = row.get::<_, Option<Vec<u8>>>(3)?.filter(|b| !b.is_empty());
        let decoded = stored.as_deref().and_then(decode_body);
        unreadable = stored.is_some() && decoded.is_none();
        body = decoded.unwrap_or_default();
    }
    let body = body.replace('\u{fffc}', "").trim().to_string();
    let attachments = int(15)?;
    Ok(Message {
        rowid: row.get(0)?,
        guid: row.get(1)?,
        unsent: int(9)? > 0 || (edited > 0 && body.is_empty() && attachments == 0 && !unreadable),
        text: body,
        unreadable,
        from_me: int(4)? == 1,
        sender: text(5)?,
        account: text(6)?,
        at: unix(int(7)?),
        edited_at: if edited > 0 { unix(edited) } else { 0.0 },
        quoted: Some(text(10)?).filter(|g| !g.is_empty()),
        reaction: reaction(int(11)?, &text(12)?, &text(13)?),
        voice: int(14)? == 1,
        attachments,
    })
}

fn unix(nanoseconds: i64) -> f64 {
    nanoseconds as f64 / 1e9 + APPLE_EPOCH
}

fn reaction(kind: i64, target: &str, emoji: &str) -> Option<Reaction> {
    let names = ["love", "like", "dislike", "laugh", "emphasis", "question"];
    let (added, index) = match kind {
        2000..=2007 => (true, kind - 2000),
        3000..=3007 => (false, kind - 3000),
        _ => return None,
    };
    let name = names.get(index as usize).copied().unwrap_or(if emoji.is_empty() { "sticker" } else { emoji });
    // "p:0/GUID" for a part of the message, "bp:GUID" for a balloon.
    let target = target.rsplit(['/', ':']).next().unwrap_or_default();
    Some(Reaction { kind: name.into(), target: target.into(), added })
}

/// Text of a message stored as an Apple "typedstream": the first string is the body.
pub fn decode_body(bytes: &[u8]) -> Option<String> {
    if bytes.get(2..13)? != b"streamtyped" {
        return None;
    }
    let start = 13 + bytes[13..].windows(2).position(|w| w == [0x01, 0x2b])? + 2;
    let (length, start) = match *bytes.get(start)? {
        0x81 => (u16::from_le_bytes(bytes.get(start + 1..start + 3)?.try_into().ok()?) as usize, start + 3),
        0x82 => (u32::from_le_bytes(bytes.get(start + 1..start + 5)?.try_into().ok()?) as usize, start + 5),
        0x80 | 0x83..=0x91 => return None,
        short => (short as usize, start + 1),
    };
    String::from_utf8(bytes.get(start..start.checked_add(length)?)?.to_vec()).ok()
}

/// Everything before `sending` is only a lookup, so a failure there is safe to report as "not sent".
const SEND_SCRIPT: &str = r#"
on run argv
  set phase to "refused"
  try
    tell application "Messages"
      try
        set target to get chat id (item 1 of argv)
      on error message number code
        if code is not -1728 then error message number code
        set accounts to (every account whose service type is iMessage)
        if (count of accounts) is not 1 then error message number code
        set target to participant (item 2 of argv) of (item 1 of accounts)
      end try
      set phase to "uncertain"
      send (item 3 of argv) to target
    end tell
    return "ok"
  on error message
    return phase & ": " & message
  end try
end run"#;

impl Phone for Messages {
    fn send(&self, text: &str) -> Result<String, SendError> {
        let refused = |e: anyhow::Error| SendError::Refused(format!("{e:#}"));
        let chat = self.chat().map_err(refused)?;
        let before = self.newest().map_err(refused)?;
        let mut script = Command::new("/usr/bin/osascript");
        script.args(["-e", SEND_SCRIPT, "--", &chat.guid, &chat.sender, text]);
        let output = process::run(&mut script, SEND_TIMEOUT).map_err(|e| SendError::Uncertain(format!("{e:#}")))?;
        let answer = output.out.trim();
        if let Some(reason) = answer.strip_prefix("refused: ") {
            return Err(SendError::Refused(reason.into()));
        }
        if answer != "ok" {
            return Err(SendError::Uncertain(format!("{answer} {}", output.err.trim()).trim().into()));
        }
        // Messages can report success without sending anything: trust only the database.
        let deadline = Instant::now() + RECEIPT_TIMEOUT;
        while Instant::now() < deadline {
            if let Ok(Some(guid)) = self.receipt(text, before) {
                return Ok(guid);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Err(SendError::Uncertain("Messages accepted it but no trace was found".into()))
    }

    fn delivery(&self, guid: &str) -> Delivery {
        let read = || -> Result<Option<(i64, i64, i64)>> {
            Ok(self.open()?.query_row("SELECT is_sent, is_delivered, error FROM message WHERE guid=?", [guid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?)
        };
        match read() {
            Ok(Some((_, _, error))) if error != 0 => Delivery::Failed(error),
            Ok(Some((_, 1, _))) => Delivery::Delivered,
            Ok(Some((1, _, _))) => Delivery::Sent,
            _ => Delivery::Pending,
        }
    }

    fn messages(&self, rowid: i64, edited_after: f64) -> Result<Vec<Message>> {
        let edited = ((edited_after - APPLE_EPOCH) * 1e9) as i64;
        let db = self.open()?;
        let mut query = db.prepare(SELECT)?;
        Ok(query.query_map(params![self.chat_id, rowid, edited], read)?.collect::<rusqlite::Result<_>>()?)
    }

    fn newest(&self) -> Result<i64> {
        Ok(self.open()?.query_row("SELECT coalesce(max(ROWID),0) FROM message", [], |r| r.get(0))?)
    }

    fn voice(&self, guid: &str) -> Result<Voice> {
        let (name, info): (Option<String>, Option<Vec<u8>>) = self.open()?.query_row(
            "SELECT a.filename, a.user_info FROM attachment a JOIN message_attachment_join j ON j.attachment_id=a.ROWID
             JOIN message m ON m.ROWID=j.message_id WHERE m.guid=? ORDER BY a.ROWID LIMIT 1", [guid], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let transcript = info
            .and_then(|b| plist::from_bytes::<plist::Dictionary>(&b).ok())
            .and_then(|d| d.get("audio-transcription")?.as_string().map(str::to_string))
            .filter(|t| !t.trim().is_empty());
        let path = name.map(|n| match n.strip_prefix("~/") {
            Some(rest) => crate::config::home().join(rest),
            None => n.into(),
        });
        Ok(Voice { path: path.filter(|p| p.exists()), transcript })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(length: &[u8], text: &str) -> Vec<u8> {
        [b"\x04\x0bstreamtyped\x81\xe8\x03\x84\x01@\x84\x84\x84\x08NSString\x01\x94\x84\x01\x2b".as_slice(), length, text.as_bytes(), b"\x86\x84\x02iI\x01"].concat()
    }

    #[test]
    fn decodes_short_and_long_bodies() {
        assert_eq!(decode_body(&stream(&[5], "Reçu")).unwrap(), "Reçu");
        let long = "é".repeat(200);
        assert_eq!(decode_body(&stream(&[0x81, 0x90, 0x01], &long)).unwrap(), long);
        let huge = "a".repeat(70_000);
        assert_eq!(decode_body(&stream(&[0x82, 0x70, 0x11, 0x01, 0x00], &huge)).unwrap(), huge);
    }

    #[test]
    fn broken_bodies_are_not_text() {
        for bytes in [vec![], b"\x04\x0b".to_vec(), stream(&[200], "short"), stream(&[0x82, 255, 255, 255, 255], "x"), b"hello, not a stream".to_vec()] {
            assert_eq!(decode_body(&bytes), None);
        }
    }

    #[test]
    fn reads_reactions() {
        assert_eq!(reaction(2001, "p:0/ABC", "").unwrap(), Reaction { kind: "like".into(), target: "ABC".into(), added: true });
        assert_eq!(reaction(3001, "bp:ABC", "").unwrap(), Reaction { kind: "like".into(), target: "ABC".into(), added: false });
        assert_eq!(reaction(2006, "p:0/ABC", "🎉").unwrap().kind, "🎉");
        assert_eq!(reaction(0, "", ""), None);
    }

    /// A database with the columns this program relies on.
    pub fn fixture() -> (tempfile::TempDir, Messages, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.db");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("
            CREATE TABLE message(ROWID INTEGER PRIMARY KEY, guid TEXT, text TEXT, attributedBody BLOB, is_from_me INTEGER DEFAULT 0, handle_id INTEGER DEFAULT 1,
              destination_caller_id TEXT DEFAULT 'claude@example.com', date INTEGER DEFAULT 1000000000, date_edited INTEGER DEFAULT 0, date_retracted INTEGER DEFAULT 0,
              thread_originator_guid TEXT, associated_message_type INTEGER DEFAULT 0, associated_message_guid TEXT, associated_message_emoji TEXT, is_audio_message INTEGER DEFAULT 0,
              item_type INTEGER DEFAULT 0, service TEXT DEFAULT 'iMessage', is_sent INTEGER DEFAULT 0, is_delivered INTEGER DEFAULT 0, error INTEGER DEFAULT 0);
            CREATE TABLE handle(ROWID INTEGER PRIMARY KEY, id TEXT);
            CREATE TABLE chat(ROWID INTEGER PRIMARY KEY, guid TEXT, last_addressed_handle TEXT);
            CREATE TABLE chat_handle_join(chat_id INTEGER, handle_id INTEGER);
            CREATE TABLE chat_message_join(chat_id INTEGER, message_id INTEGER);
            CREATE TABLE attachment(ROWID INTEGER PRIMARY KEY, filename TEXT, user_info BLOB);
            CREATE TABLE message_attachment_join(message_id INTEGER, attachment_id INTEGER);
            CREATE TRIGGER t AFTER INSERT ON message BEGIN INSERT INTO chat_message_join VALUES(7, new.ROWID); END;
            INSERT INTO handle VALUES(1,'+33600000000'); INSERT INTO chat VALUES(7,'any;-;+33600000000','claude@example.com');
            INSERT INTO chat_handle_join VALUES(7,1);").unwrap();
        (dir, Messages::new(path, 7), db)
    }

    #[test]
    fn reads_the_conversation() {
        let (_dir, phone, db) = fixture();
        assert_eq!(phone.chat().unwrap(), Chat { guid: "any;-;+33600000000".into(), sender: "+33600000000".into(), account: "claude@example.com".into() });
        assert_eq!(phone.conversation_with("+33600000000").unwrap(), 7);
        assert!(phone.conversation_with("+33699999999").is_err());
        db.execute_batch("INSERT INTO chat(ROWID,guid,last_addressed_handle) VALUES(9,'iMessage;-;+33600000000','+33600000000'); INSERT INTO chat_handle_join VALUES(9,1)").unwrap();
        assert_eq!(phone.conversation_with("+33600000000").unwrap(), 7, "a note to oneself is not the agent's conversation");
        db.execute("INSERT INTO message(ROWID,guid,attributedBody) VALUES(1,'A',?)", [stream(&[5], "Reçu")]).unwrap();
        db.execute("INSERT INTO message(ROWID,guid,text,service) VALUES(2,'B','sms','SMS')", []).unwrap();
        db.execute("INSERT INTO message(ROWID,guid,text,is_audio_message) VALUES(3,'C','\u{fffc}',1)", []).unwrap();
        let all = phone.messages(0, f64::MAX).unwrap();
        assert_eq!(all.iter().map(|m| (m.guid.as_str(), m.text.as_str(), m.voice)).collect::<Vec<_>>(), [("A", "Reçu", false), ("C", "", true)]);
        assert_eq!((all[0].sender.as_str(), all[0].at), ("+33600000000", APPLE_EPOCH + 1.0));
        assert_eq!(phone.messages(1, f64::MAX).unwrap().len(), 1);
    }

    #[test]
    fn an_edited_message_comes_back_with_its_new_text() {
        let (_dir, phone, db) = fixture();
        db.execute("INSERT INTO message(ROWID,guid,text,attributedBody,date_edited) VALUES(1,'A','stale',?,5000000000)", [stream(&[3], "new")]).unwrap();
        let edited = phone.messages(1, APPLE_EPOCH).unwrap();
        assert_eq!((edited[0].text.as_str(), edited[0].edited_at, edited[0].unsent), ("new", APPLE_EPOCH + 5.0, false));
        assert!(phone.messages(1, APPLE_EPOCH + 60.0).unwrap().is_empty());
    }

    #[test]
    fn tells_unsent_from_unreadable() {
        let (_dir, phone, db) = fixture();
        db.execute("INSERT INTO message(ROWID,guid,attributedBody,date_edited) VALUES(1,'GONE',NULL,5000000000),(2,'ODD',?,0)", [b"not a stream"]).unwrap();
        db.execute_batch("INSERT INTO message(ROWID,guid,date_edited) VALUES(3,'PHOTO',5000000000); INSERT INTO message_attachment_join VALUES(3,1)").unwrap();
        let all = phone.messages(0, f64::MAX).unwrap();
        assert_eq!(all.iter().map(|m| (m.unsent, m.unreadable)).collect::<Vec<_>>(), [(true, false), (false, true), (false, false)]);
    }

    #[test]
    fn group_conversations_are_refused() {
        let (_dir, phone, db) = fixture();
        db.execute_batch("INSERT INTO handle VALUES(2,'x'); INSERT INTO chat_handle_join VALUES(7,2)").unwrap();
        assert!(phone.chat().is_err());
    }

    #[test]
    fn delivery_states() {
        let (_dir, phone, db) = fixture();
        db.execute_batch("INSERT INTO message(guid,is_sent,is_delivered,error) VALUES('S',1,0,0),('D',1,1,0),('F',0,0,22),('P',0,0,0)").unwrap();
        assert_eq!(["S", "D", "F", "P", "none"].map(|g| phone.delivery(g)),
            [Delivery::Sent, Delivery::Delivered, Delivery::Failed(22), Delivery::Pending, Delivery::Pending]);
    }

    #[test]
    fn a_receipt_ignores_accents_encoding_and_older_messages() {
        let (_dir, phone, db) = fixture();
        db.execute("INSERT INTO message(ROWID,guid,text,is_from_me) VALUES(1,'OLD','Reçu ?',1),(2,'NEW',?,1)", ["Rec\u{327}u ?"]).unwrap();
        assert_eq!(phone.receipt("Reçu ?", 1).unwrap().unwrap(), "NEW");
        assert_eq!(phone.receipt("Reçu ?", 2).unwrap(), None);
    }

    #[test]
    fn finds_apples_transcript() {
        let (dir, phone, db) = fixture();
        let file = dir.path().join("a.caf");
        std::fs::write(&file, "x").unwrap();
        let mut info = Vec::new();
        plist::to_writer_binary(&mut info, &std::collections::HashMap::from([("audio-transcription", "Bonjour")])).unwrap();
        db.execute_batch("INSERT INTO message(ROWID,guid) VALUES(1,'A'),(2,'B'); INSERT INTO message_attachment_join VALUES(1,1),(2,2);").unwrap();
        db.execute("INSERT INTO attachment VALUES(1,?,?)", params![file.to_str(), info]).unwrap();
        db.execute("INSERT INTO attachment VALUES(2,'/missing.caf',NULL)", []).unwrap();
        assert_eq!(phone.voice("A").unwrap(), Voice { path: Some(file), transcript: Some("Bonjour".into()) });
        assert_eq!(phone.voice("B").unwrap(), Voice { path: None, transcript: None });
    }
}
