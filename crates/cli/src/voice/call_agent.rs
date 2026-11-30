//! `/talk call`: a spoken conversation with the agent. The pieces that
//! don't touch devices live here (tested): which sentences of a streaming
//! reply are ready to be read aloud, and when the microphone means "the
//! person is talking over the reply" (barge-in).

use super::vad;

/// Hands out a streaming reply sentence by sentence: each call to
/// [`SentenceFeed::ready`] returns the sentences completed since the last
/// call; [`SentenceFeed::rest`] returns what's left once the reply ends.
/// Code blocks aren't read; they're mentioned once.
#[derive(Debug, Default)]
pub struct SentenceFeed {
    /// Characters of the reply already handed out.
    taken: usize,
    /// A code fence was open at `taken`.
    in_code: bool,
}

/// Shortest piece worth a separate utterance (tiny ones are merged with
/// the next sentence, so "Yes." doesn't start a voice on its own).
const MIN_SENTENCE: usize = 12;

impl SentenceFeed {
    /// Sentences completed in `text` (the whole reply so far).
    pub fn ready(&mut self, text: &str) -> Vec<String> {
        self.take(text, false)
    }

    /// Everything not handed out yet (the reply is finished).
    pub fn rest(&mut self, text: &str) -> Vec<String> {
        self.take(text, true)
    }

    fn take(&mut self, text: &str, finished: bool) -> Vec<String> {
        if self.taken > text.len() || !text.is_char_boundary(self.taken) {
            // The text was replaced (a new turn): start over.
            *self = Self::default();
        }
        let mut out = Vec::new();
        let tail = &text[self.taken..];
        let mut start = 0usize;
        let mut cut_at = 0usize;
        let bytes: Vec<(usize, char)> = tail.char_indices().collect();
        let mut i = 0;
        while i < bytes.len() {
            let (pos, c) = bytes[i];
            // Code fences: skip to the closing one; say it once.
            if tail[pos..].starts_with("```") {
                let before = tail[start..pos].trim();
                if !self.in_code && !before.is_empty() {
                    out.push(before.to_string());
                }
                let after = pos + 3;
                if self.in_code {
                    self.in_code = false;
                } else {
                    self.in_code = true;
                    out.push("(code on screen)".to_string());
                }
                // Skip the rest of the fence line (language tag).
                let line_end = tail[after..].find('\n').map(|n| after + n + 1);
                match line_end {
                    Some(e) => {
                        start = e;
                        cut_at = e;
                        while i < bytes.len() && bytes[i].0 < e {
                            i += 1;
                        }
                        continue;
                    }
                    None => {
                        // The fence line isn't complete yet.
                        if !finished {
                            if self.in_code {
                                // Undo: decide when the line is complete.
                                self.in_code = false;
                                out.pop();
                            } else {
                                self.in_code = true;
                            }
                            cut_at = pos;
                        } else {
                            cut_at = tail.len();
                        }
                        start = tail.len();
                        break;
                    }
                }
            }
            if self.in_code {
                i += 1;
                continue;
            }
            let next = bytes.get(i + 1).map(|(_, c)| *c);
            let ends_sentence = matches!(c, '.' | '!' | '?' | '…')
                && next.is_some_and(|n| n.is_whitespace())
                || (c == '\n' && next == Some('\n'));
            let ends_line_item = c == '\n'
                && tail[start..pos]
                    .trim_start()
                    .starts_with(['-', '*', '1', '2', '3', '4', '5', '6', '7', '8', '9']);
            if ends_sentence || ends_line_item {
                let end = pos + c.len_utf8();
                let piece = tail[start..end].trim();
                if piece.chars().count() >= MIN_SENTENCE || ends_line_item || c == '\n' {
                    if !piece.is_empty() {
                        out.push(piece.to_string());
                    }
                    start = end;
                    cut_at = end;
                }
            }
            i += 1;
        }
        if finished {
            if !self.in_code {
                let piece = tail[start.min(tail.len())..].trim();
                if !piece.is_empty() {
                    out.push(piece.to_string());
                }
            }
            cut_at = tail.len();
        }
        self.taken += cut_at;
        out
    }
}

/// Decides when the person speaks over the reply. Learns the room's
/// background level first, then needs ~300 ms of sound well above it (and
/// above what the speakers leak into the microphone).
pub struct BargeIn {
    gate: vad::Gate,
    learned: Vec<f32>,
    floor: Option<f32>,
    /// Recent frames: loud speech or not.
    recent: std::collections::VecDeque<bool>,
}

/// 20 ms frames used to learn the background (~0.4 s).
const LEARN_FRAMES: usize = 20;
/// Of the last `WINDOW` frames, `NEEDED` must be speech (~300 ms of ~400 ms).
const WINDOW: usize = 20;
const NEEDED: usize = 15;
/// Speech must be this much louder than the background…
const OVER_FLOOR: f32 = 4.0;
/// …and at least this loud (speaker echo stays under it at sane volumes).
const MIN_LEVEL: f32 = 1500.0;

impl Default for BargeIn {
    fn default() -> Self {
        Self {
            gate: vad::Gate::default(),
            learned: Vec::new(),
            floor: None,
            recent: std::collections::VecDeque::with_capacity(WINDOW),
        }
    }
}

impl BargeIn {
    /// One microphone frame; true when the person is talking over the reply.
    pub fn feed(&mut self, frame: &[i16]) -> bool {
        let level = vad::rms(frame);
        let Some(floor) = self.floor else {
            self.learned.push(level);
            if self.learned.len() >= LEARN_FRAMES {
                let mut s = self.learned.clone();
                s.sort_by(|a, b| a.total_cmp(b));
                self.floor = Some(s[s.len() / 2]);
            }
            return false;
        };
        let loud = self.gate.open(frame) && level >= (floor * OVER_FLOOR).max(MIN_LEVEL);
        if self.recent.len() == WINDOW {
            self.recent.pop_front();
        }
        self.recent.push_back(loud);
        self.recent.iter().filter(|l| **l).count() >= NEEDED
    }
}

/// Ending a call by voice.
pub fn is_goodbye(text: &str) -> bool {
    let t: String = text
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect();
    let t = t.trim();
    super::stt::is_stop(text)
        || matches!(
            t,
            "goodbye"
                | "bye"
                | "bye bye"
                | "hang up"
                | "end call"
                | "end the call"
                | "thats all"
                | "that is all"
        )
}

/// A short spoken note for a tool the agent starts (`reading main.rs`).
pub fn narrate_tool(label: &str, target: &str) -> String {
    let label = label.trim().to_lowercase();
    let target = target.trim();
    let short = target
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(target)
        .chars()
        .take(32)
        .collect::<String>();
    if short.is_empty() {
        format!("{label}…")
    } else {
        format!("{label} {short}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hands_out_finished_sentences_as_the_reply_streams() {
        let mut f = SentenceFeed::default();
        assert!(f.ready("The build fail").is_empty());
        assert_eq!(
            f.ready("The build failed in main.rs. It needs a"),
            ["The build failed in main.rs."]
        );
        assert!(
            f.ready("The build failed in main.rs. It needs a")
                .is_empty()
        );
        assert_eq!(
            f.rest("The build failed in main.rs. It needs a semicolon"),
            ["It needs a semicolon"]
        );
    }

    #[test]
    fn short_bits_wait_for_the_next_sentence() {
        let mut f = SentenceFeed::default();
        assert_eq!(
            f.ready("Yes. That works fine here. "),
            ["Yes. That works fine here."]
        );
    }

    #[test]
    fn code_is_mentioned_not_read() {
        let mut f = SentenceFeed::default();
        let text = "Change it like this:\n```rust\nlet x = 1;\n```\nThen run the tests again. ";
        let got = f.ready(text);
        assert_eq!(got[0], "Change it like this:");
        assert_eq!(got[1], "(code on screen)");
        assert!(got.iter().all(|s| !s.contains("let x")), "{got:?}");
        assert_eq!(got.last().unwrap(), "Then run the tests again.");
    }

    #[test]
    fn a_half_streamed_fence_is_not_read() {
        let mut f = SentenceFeed::default();
        let got = f.ready("Here it is:\n```ru");
        assert!(got.iter().all(|s| !s.contains("ru")), "{got:?}");
        let got = f.ready("Here it is:\n```rust\nfn a() {}\n```\nDone now, all good. ");
        assert!(got.iter().all(|s| !s.contains("fn a")), "{got:?}");
        assert!(got.contains(&"(code on screen)".to_string()), "{got:?}");
    }

    #[test]
    fn list_items_are_read_one_by_one() {
        let mut f = SentenceFeed::default();
        let got = f.ready("- first thing\n- second thing\n");
        assert_eq!(got, ["- first thing", "- second thing"]);
    }

    #[test]
    fn a_new_shorter_text_starts_over() {
        let mut f = SentenceFeed::default();
        f.rest("A long first reply that is done.");
        assert_eq!(f.rest("New one."), ["New one."]);
    }

    fn tone(level: i16) -> Vec<i16> {
        (0..320)
            .map(|i| if i % 2 == 0 { level } else { -level })
            .collect()
    }

    #[test]
    fn talking_over_the_reply_is_noticed_after_a_moment() {
        let mut b = BargeIn::default();
        for _ in 0..LEARN_FRAMES {
            assert!(!b.feed(&tone(200)));
        }
        // A quick noise isn't enough.
        let mut fired = false;
        for _ in 0..5 {
            fired |= b.feed(&tone(6000));
        }
        assert!(!fired);
        for _ in 0..5 {
            b.feed(&tone(200));
        }
        let mut at = None;
        for n in 0..40 {
            if b.feed(&tone(6000)) {
                at = Some(n);
                break;
            }
        }
        assert!(at.is_some_and(|n| n >= 8), "{at:?}");
    }

    #[test]
    fn quiet_speaker_echo_does_not_cut_in() {
        let mut b = BargeIn::default();
        for _ in 0..LEARN_FRAMES {
            b.feed(&tone(150));
        }
        assert!((0..100).all(|_| !b.feed(&tone(900))));
    }

    #[test]
    fn goodbyes_end_the_call() {
        assert!(is_goodbye("Goodbye!"));
        assert!(is_goodbye("hang up"));
        assert!(!is_goodbye("goodbye message for the user"));
        assert_eq!(narrate_tool("Reading", "src/main.rs"), "reading main.rs…");
        assert_eq!(narrate_tool("Running", ""), "running…");
    }
}
