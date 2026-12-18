use super::*;
use std::time::Duration;
use unicode_width::UnicodeWidthStr;

fn prompt(agent: &str, text: &str) -> Vec<u8> {
    let head = match agent {
        "codex" => "› ",
        "claude" => "❯\u{a0}",
        _ => "\x1b[94m>\x1b[m ",
    };
    let hint = match agent {
        "codex" => "Ask Codex to do anything",
        "claude" => "Try \"run tests\"",
        _ => "\x1b[90mAuto mode: test\x1b[m",
    };
    let body = if text.is_empty() { hint } else { text };
    let col = 3 + text.width();
    format!("\x1b[?2026h\x1b[2J\x1b[3;1H────────\x1b[5;1H────────\x1b[6;1H? for shortcuts\x1b[4;1H{head}{body}\x1b[4;{col}H\x1b[?2026l").into_bytes()
}

#[test]
fn startup_answers_do_not_cancel_prediction() {
    let mut p = Preview::new(Agent::named("codex").unwrap(), "auto", 10, 80);
    p.screen(&prompt("codex", ""));
    assert!(p
        .key(b"\x1b]11;rgb:0000/1111/aaaa\x1b\\\x1b[28;3R")
        .is_empty());
    assert!(!p.key(b"\x1b[?1;2ca").is_empty());
    assert_eq!(p.key(b"\x1b[?1ub"), b"b");
}

#[test]
fn delayed_echo_after_cancellation() {
    for agent in ["codex", "claude", "agy"] {
        let mut p = Preview::new(Agent::named(agent).unwrap(), "auto", 10, 80);
        p.screen(&prompt(agent, ""));
        assert!(p.recognized(), "{agent}");
        assert!(!p.key(b"hello").is_empty());
        assert!(p.deadline().is_some());
        assert!(!p.clear().is_empty());
        assert!(p.deadline().is_none());
        p.screen(&prompt(agent, "h"));
        assert!(p.key(b"X").is_empty());
        p.screen(&prompt(agent, "hello"));
        assert!(p.key(b"Y").is_empty());
        p.screen(&prompt(agent, "helloXY"));
        assert!(!p.key(b"z").is_empty());
    }
}

#[test]
fn split_mouse_keeps_the_next_preview() {
    for report in [b"\x1b[<35;3;4M".as_slice(), b"\x1b[<0;3;4m", b"\x1b[MABC"] {
        for split in 1..report.len() {
            let mut p = Preview::new(Agent::named("codex").unwrap(), "auto", 10, 80);
            p.screen(&prompt("codex", ""));
            assert!(!p.key(b"x").is_empty());
            assert!(p.key(&report[..split]).is_empty(), "split {split}");
            assert_eq!(p.key(&[&report[split..], b"Z"].concat()), b"Z");
        }
    }
}

#[test]
fn motion_enter_and_split_frames() {
    for agent in ["codex", "claude", "agy"] {
        let mut p = Preview::new(Agent::named(agent).unwrap(), "auto", 10, 80);
        let mut terminal = Parser::new(10, 80, 0);
        terminal.process(&p.screen(&prompt(agent, "")));
        for b in "한".as_bytes() {
            terminal.process(&p.key(&[*b]));
        }
        assert!(p.key(b"\x1b[<35;4;5M").is_empty());
        terminal.process(&p.key(b"a\x1b[<35;5;5Mb\r"));
        assert!(terminal.screen().contents().contains("한ab"));
        for b in prompt(agent, "한") {
            let output = p.screen(&[b]);
            assert!(output.contains(&b));
            terminal.process(&output);
        }
        assert!(terminal.screen().contents().contains("한ab"));
        terminal.process(&p.screen(&prompt(agent, "")));
        assert!(!terminal.screen().contents().contains("한ab"));
        assert!(!p.key(b"x").is_empty());
    }
}

#[test]
fn labels_block_until_prompt_repaint() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("../../credential_cases.json")).unwrap();
    for code in cases["allow"].as_array().unwrap() {
        let mut p = Preview::new(Agent::Codex, "auto", 10, 80);
        p.screen(&prompt("codex", code.as_str().unwrap()));
        assert!(!p.key(b"x").is_empty(), "{code}");
    }
    for label in cases["block"].as_array().unwrap() {
        let label = label.as_str().unwrap();
        let mut p = Preview::new(Agent::named("codex").unwrap(), "auto", 10, 80);
        let frame = prompt("codex", "refresh token logic");
        p.screen(&frame);
        assert!(!p.key(b"x").is_empty());
        p.screen(format!("\x1b[1;1H{label}\x1b[4;22H").as_bytes());
        assert!(p.key(b"y").is_empty(), "{label}");
        assert!(p.pending.keys.is_empty());
        p.screen(b"\x1b[1;1H\x1b[K\x1b[4;22H");
        assert!(p.key(b"z").is_empty());
        p.screen(&frame);
        assert!(!p.key(b"p").is_empty());
    }
}

#[test]
fn append_and_sparse_submit() {
    let mut p = Preview::new(Agent::named("codex").unwrap(), "auto", 10, 80);
    p.screen(&prompt("codex", "a"));
    p.key(b"b");
    assert_eq!(p.key(b"c"), b"c");
    assert!(p.key(b"\r").is_empty());
    p.screen(b"\x1b[4;3H\x1b[K");
    assert!(!p.key(b"d").is_empty());
}

#[test]
fn plain_agy_requires_shortcuts_below_the_composer() {
    let raw = "\x1b[21;1H────────\r\n> Auto mode: edits & safe commands auto-approved\r\n────────\r\n? for shortcuts\x1b[22;3H";
    let mut p = Preview::new(Agent::named("agy").unwrap(), "auto", 30, 120);
    p.screen(raw.replace("? for shortcuts", "").as_bytes());
    assert!(p.key(b"x").is_empty());
    p.screen(raw.as_bytes());
    assert!(p.recognized());
    let mut display = Parser::new(30, 120, 0);
    display.process(raw.as_bytes());
    display.process(&p.key("한abc".as_bytes()));
    assert!(display.screen().contents().contains("> 한abc"));
    display.process(&p.screen(b"\x1b[?25l\x1b[?7l\x1b[K\xed\x95\x9c\x1b[?7h\x1b[5G\x1b[?25h"));
    assert!(display.screen().contents().contains("> 한abc"));
}

#[test]
fn wrapped_line_and_language() {
    let mut p = Preview::new(Agent::named("claude").unwrap(), "en", 10, 80);
    p.screen(
        "\x1b[2;1H────────\x1b[3;1H❯ first\x1b[5;1H────────\x1b[6;1H? for shortcuts\x1b[4;1H  next"
            .as_bytes(),
    );
    assert!(p.recognized());
    assert!(!p.key(b"a").is_empty());
    p.screen(&prompt("claude", "other"));
    assert!(p.key("한".as_bytes()).is_empty());
}

#[test]
fn wrap_restore_and_partial_echo() {
    for agent in ["codex", "claude", "agy"] {
        let mut p = Preview::new(Agent::named(agent).unwrap(), "auto", 10, 40);
        let mut display = Parser::new(10, 40, 0);
        let start = "a".repeat(35);
        display.process(&p.screen(&prompt(agent, &start)));
        let before = display.screen().contents();
        display.process(&p.key("한".as_bytes()));
        display.process(&p.key(b"bc"));
        assert!(display.screen().contents().contains("  한bc"), "{agent}");
        display.process(&p.clear());
        assert_eq!(display.screen().contents(), before);
        assert_eq!(display.screen().cursor_position(), (3, 37));

        display.process(&p.screen(&prompt(agent, "reset")));
        display.process(&p.screen(&prompt(agent, &start)));
        display.process(&p.key(b"XYZ"));
        let echo = format!(
            "\x1b[3;1H{}{start}X\x1b[4;1H\x1b[K  Y",
            match agent {
                "codex" => "› ",
                "claude" => "❯ ",
                _ => "> ",
            }
        );
        let frame = format!("\x1b[2;1H────────{echo}");
        display.process(&p.screen(frame.as_bytes()));
        assert!(display.screen().contents().contains("  YZ"), "{agent}");
    }
}

#[test]
fn slow_echo_extends_deadline_but_never_indefinitely() {
    let mut p = Preview::new(Agent::named("codex").unwrap(), "auto", 10, 80);
    p.screen(&prompt("codex", ""));
    let sent = Instant::now() - Duration::from_secs(5);
    assert!(p.pending.push("x", false, sent));
    assert!(p.deadline().unwrap() > sent + Duration::from_secs(3));
    p.screen(&prompt("codex", "x"));
    p.key(b"y");
    let remaining = p
        .deadline()
        .unwrap()
        .saturating_duration_since(Instant::now());
    assert!(remaining > Duration::from_secs(9) && remaining <= Duration::from_secs(15));
}

#[test]
fn no_preview_without_footer_or_after_credential_label() {
    for agent in ["claude", "agy", "codex"] {
        let mut p = Preview::new(Agent::named(agent).unwrap(), "auto", 10, 80);
        let missing = String::from_utf8(prompt(agent, ""))
            .unwrap()
            .replace("? for shortcuts", "");
        p.screen(missing.as_bytes());
        assert!(p.key(b"x").is_empty());
        p.screen(&prompt(agent, ""));
        assert!(p.key(b"password: example").is_empty());
        assert!(p.key(b"more").is_empty());
        p.screen(&prompt(agent, "refresh token logic"));
        assert!(!p.key(b"x").is_empty());
    }
}

#[test]
fn delayed_sparse_cli_echo() {
    // 120x30 PTY recordings. Keep only the composer changes, omitting titles.
    for (agent, ack) in [
        (
            "codex",
            b"\x1b[?2026h\x1b[?25l\x1b[27;4Hi\x1b[0m\x1b[27;5H\x1b[?25h\x1b[?2026l".as_slice(),
        ),
        (
            "claude",
            b"\x1b[?2026h\x1b[?25l\x1b[H\r\x1b[3C\x1b[26Bi\x1b[30;1H\x1b[27;5H\x1b[?25h\x1b[?2026l"
                .as_slice(),
        ),
    ] {
        let mut p = Preview::new(Agent::named(agent).unwrap(), "auto", 30, 120);
        let mut display = Parser::new(30, 120, 0);
        let marker = if agent == "codex" {
            "› "
        } else {
            "❯\u{a0}"
        };
        let initial = format!(
            "\x1b[26;1H────────\x1b[28;1H────────\x1b[30;3H? for shortcuts\x1b[27;1H{marker}h"
        );
        display.process(&p.screen(initial.as_bytes()));
        for key in ["i", "\x1b[<35;5;6M", "한"] {
            display.process(&p.key(key.as_bytes()));
        }
        assert!(display.screen().contents().contains("hi한"));
        for part in ack.chunks(3) {
            display.process(&p.screen(part));
        }
        assert!(display.screen().contents().contains("hi한"));
        display.process(&p.clear());
        assert_eq!(display.screen().cursor_position(), (26, 4));
        assert_eq!(display.screen().contents(), p.parser.screen().contents());
    }
}

#[test]
fn empty_enter_without_echo_keeps_preview() {
    for agent in ["codex", "claude", "agy"] {
        let mut p = Preview::new(Agent::named(agent).unwrap(), "auto", 10, 80);
        p.screen(&prompt(agent, ""));
        assert!(p.key(b"\r").is_empty());
        assert!(
            !p.key(b"a").is_empty(),
            "{agent}: no preview after empty Enter"
        );
        p.key(b"\r");
        assert!(p.key(b"b").is_empty());
    }
}

#[test]
fn stale_composer_cannot_rearm_preview() {
    for (agent, marker) in [("codex", "›"), ("claude", "❯"), ("agy", ">")] {
        for change in ["\x1b[2;1HPIN:\x1b[4;3H", "\x1b[8;1Hdialog", "\x1b[?25l"] {
            let mut p = Preview::new(Agent::named(agent).unwrap(), "auto", 10, 80);
            p.screen(&prompt(agent, ""));
            p.screen(change.as_bytes());
            assert!(p.key(b"x").is_empty());
            p.screen(format!("\x1b[?25h\x1b[2;1H\x1b[K\x1b[8;1H{marker}\x1b[4;3H").as_bytes());
            assert!(
                p.key(b"q").is_empty(),
                "{agent}: unrelated marker rearmed preview"
            );
            p.screen(&prompt(agent, ""));
            assert!(!p.key(b"y").is_empty(), "{agent}: did not recover");
        }
    }
}
