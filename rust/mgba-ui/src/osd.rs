//! Transient on-screen messages, the Rust counterpart of mGBA's OSD message stack.
//!
//! Pausing, save/load state, screenshots, rewind, recording, cheats and errors push a short
//! message here; [`crate::app::App`] draws the live stack over the framebuffer and prunes it on
//! every UI pass. Messages never reach the serialised state or the framebuffer itself.

use std::time::{Duration, Instant};

/// How long a message stays on screen unless [`Osd::push_for`] says otherwise.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(3);

/// Oldest messages are dropped once the stack grows past this many entries.
pub const MAX_MESSAGES: usize = 6;

/// The severity, which the window uses to pick a colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Routine information (pause, save, rewind, screenshot).
    Info,
    /// Something was refused but the machine keeps running.
    Warning,
    /// An operation failed.
    Error,
}

/// One queued overlay line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// The line to draw.
    pub text: String,
    /// Severity colour.
    pub kind: Kind,
    /// The message is pruned at or after this instant.
    pub expires: Instant,
}

/// A bounded stack of messages with independent deadlines.
#[derive(Clone, Debug, Default)]
pub struct Osd {
    messages: Vec<Message>,
}

impl Osd {
    /// An empty stack.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Pushes a message that expires after [`DEFAULT_TIMEOUT`].
    pub fn push(&mut self, text: impl Into<String>, kind: Kind, now: Instant) {
        self.push_for(text, kind, now, DEFAULT_TIMEOUT);
    }

    /// Pushes a message with an explicit lifetime, dropping the oldest entries beyond
    /// [`MAX_MESSAGES`]. Expired entries are pruned first, so a stale message does not
    /// displace a live one.
    pub fn push_for(
        &mut self,
        text: impl Into<String>,
        kind: Kind,
        now: Instant,
        timeout: Duration,
    ) {
        self.expire(now);
        self.messages.push(Message {
            text: text.into(),
            kind,
            expires: now + timeout,
        });
        if self.messages.len() > MAX_MESSAGES {
            let excess = self.messages.len() - MAX_MESSAGES;
            self.messages.drain(..excess);
        }
    }

    /// Removes every message whose deadline has passed at `now`.
    pub fn expire(&mut self, now: Instant) {
        self.messages.retain(|message| message.expires > now);
    }

    /// The live messages, oldest first.
    #[must_use]
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// Number of live messages.
    #[must_use]
    pub fn len(&self) -> usize {
        self.messages.len()
    }

    /// Whether nothing is queued.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// Drops every message, used when a cartridge changes.
    pub fn clear(&mut self) {
        self.messages.clear();
    }
}

/// Runs the OSD smoke check: stack order, timeout expiry and the stack cap.
pub fn smoke() -> Result<(), String> {
    let now = Instant::now();
    let mut osd = Osd::new();
    osd.push("paused", Kind::Info, now);
    osd.push("saved slot 1", Kind::Info, now);
    osd.push_for("rewound", Kind::Warning, now, Duration::from_millis(500));
    if osd.len() != 3 {
        return Err(format!(
            "the OSD queued {} messages instead of 3",
            osd.len()
        ));
    }
    if osd.messages().last().map(|message| message.text.as_str()) != Some("rewound") {
        return Err("the OSD did not keep the newest message last".to_owned());
    }

    osd.expire(now + Duration::from_secs(1));
    if osd.len() != 2 {
        return Err(format!(
            "the short-lived message did not expire ({} left)",
            osd.len()
        ));
    }
    osd.expire(now + DEFAULT_TIMEOUT + Duration::from_secs(1));
    if !osd.is_empty() {
        return Err("the OSD kept messages past their timeout".to_owned());
    }

    for index in 0..MAX_MESSAGES + 3 {
        osd.push(format!("message {index}"), Kind::Info, now);
    }
    if osd.len() != MAX_MESSAGES {
        return Err(format!(
            "the OSD stack is {} messages, expected the cap of {MAX_MESSAGES}",
            osd.len()
        ));
    }
    if osd.messages().first().map(|message| message.text.as_str()) != Some("message 3") {
        return Err("the OSD dropped the wrong end of the stack".to_owned());
    }
    println!(
        "osd: stack cap {MAX_MESSAGES}, default timeout {} s, expiry ok",
        DEFAULT_TIMEOUT.as_secs()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_expire_independently() {
        let now = Instant::now();
        let mut osd = Osd::new();
        osd.push("permanent-ish", Kind::Info, now);
        osd.push_for("brief", Kind::Info, now, Duration::from_millis(100));

        osd.expire(now + Duration::from_millis(50));
        assert_eq!(osd.len(), 2);
        osd.expire(now + Duration::from_millis(100));
        assert_eq!(osd.messages().len(), 1);
        assert_eq!(osd.messages()[0].text, "permanent-ish");
    }

    #[test]
    fn stack_drops_the_oldest_over_the_cap() {
        let now = Instant::now();
        let mut osd = Osd::new();
        for index in 0..MAX_MESSAGES + 2 {
            osd.push(index.to_string(), Kind::Info, now);
        }
        assert_eq!(osd.len(), MAX_MESSAGES);
        assert_eq!(osd.messages()[0].text, "2");
        assert_eq!(
            osd.messages().last().map(|message| message.text.as_str()),
            Some("7")
        );
    }

    #[test]
    fn expired_messages_do_not_displace_live_ones() {
        let now = Instant::now();
        let mut osd = Osd::new();
        for index in 0..MAX_MESSAGES {
            osd.push(format!("old {index}"), Kind::Info, now);
        }
        osd.push_for(
            "new",
            Kind::Info,
            now + DEFAULT_TIMEOUT + Duration::from_secs(1),
            DEFAULT_TIMEOUT,
        );
        assert_eq!(osd.len(), 1);
        assert_eq!(osd.messages()[0].text, "new");
    }
}
