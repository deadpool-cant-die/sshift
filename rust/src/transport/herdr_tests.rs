use super::*;
struct TestGrant(PathBuf);
impl Drop for TestGrant {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0.join("t2-123.preview"));
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn attach(link: &mut Link) -> TestGrant {
    let dir = std::env::temp_dir().join(format!(
        "sshift-test-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("t2-123.preview"), b"").unwrap();
    link.base = Some(dir.clone());
    link.frame(
        false,
        0,
        DATA,
        br#"{"method":"terminal.attach","id":1,"params":{"rows":10,"cols":80}}"#,
    );
    link.frame(
        true,
        0,
        DATA,
        br#"{"id":1,"result":{"channel":2,"terminal":{"address":"t2","created_ms":123,"status":{"app":"claude-code"}}}}"#,
    );
    link.local.clear();
    link.remote.clear();
    TestGrant(dir)
}

#[test]
fn indistinguishable_hidden_input_is_private_without_a_current_grant() {
    let mut link = Link::default();
    let _grant = attach(&mut link);
    let path = link.views[&2].permit.clone().unwrap();
    let base = link.base.as_deref();
    for bad in [
        serde_json::json!({"address":"t2","created_ms":124}),
        serde_json::json!({"address":"t3","created_ms":123}),
        serde_json::json!({"address":"t2"}),
    ] {
        assert!(!permitted(permit_path(base, &bad).as_deref()));
    }
    let frame = "\x1b[3;1H────────\x1b[5;1H────────\x1b[6;1H? for shortcuts\x1b[4;1H❯ ";
    for state in ["expired", "missing", "symlink", "malformed"] {
        match state {
            "expired" => std::fs::File::open(&path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH)
                .unwrap(),
            "missing" => std::fs::remove_file(&path).unwrap(),
            "symlink" => std::os::unix::fs::symlink("/dev/null", &path).unwrap(),
            _ => {
                std::fs::remove_file(&path).unwrap();
                std::fs::write(&path, b"unexpected").unwrap();
            }
        }
        link.frame(true, 2, DATA, frame.as_bytes());
        link.local.clear();
        let mut expected = Queue::new();
        for part in [
            b"Q".as_slice(),
            "한".as_bytes(),
            b"\x1b[200~hidden\x1b[201~",
        ] {
            link.frame(false, 2, DATA, part);
            send(&mut expected, 2, DATA, part);
        }
        assert_eq!(link.remote, expected);
        assert!(link.local.is_empty(), "{state}");
        link.remote.clear();
    }
}

#[test]
fn revoke_before_the_next_key_even_without_a_timer_tick() {
    let mut link = Link::default();
    let _grant = attach(&mut link);
    let frame = "\x1b[3;1H────────\x1b[5;1H────────\x1b[6;1H? for shortcuts\x1b[4;1H❯ ";
    link.frame(true, 2, DATA, frame.as_bytes());
    link.frame(false, 2, DATA, b"a");
    assert!(link.local.back() == Some(&b'a'));
    link.local.clear();
    std::fs::remove_file(link.views[&2].permit.as_ref().unwrap()).unwrap();
    link.frame(false, 2, DATA, b"Q");
    assert!(!link.local.contains(&b'Q'));
    assert!(!link.views[&2].enabled);
    assert!(link.views[&2]
        .preview
        .as_ref()
        .unwrap()
        .deadline()
        .is_none());
}

#[test]
fn immediate_attach_before_status() {
    for (exe, active) in [("/opt/homebrew/bin/codex", true), ("/bin/zsh", false)] {
        let mut l = Link::default();
        l.frame(
            false,
            0,
            DATA,
            br#"{"method":"terminal.attach","id":1,"params":{"rows":30,"cols":120}}"#,
        );
        let reply = serde_json::json!({"id":1,"result":{"channel":2,"terminal":{"argv":[exe],"status":null}}});
        l.frame(true, 0, DATA, reply.to_string().as_bytes());
        assert_eq!(l.views.contains_key(&2), active);
    }
}

#[test]
fn first_codex_paint_waits_for_the_complete_prompt() {
    let mut link = Link::default();
    let _grant = attach(&mut link);
    let view = link.views.get_mut(&2).unwrap();
    view.agent = Agent::Codex;
    view.preview = None;
    view.resize();
    let prompt = "\x1b[6;1H? for shortcuts\x1b[4;1H› Ask Codex to do anything\x1b[4;3H\x1b[?2026l";
    let snapshot = format!("{prompt}\x1b[=5;1u\x1b[?9001l\x1b[?2026h\x1b[1;1H\x1b[J");
    link.frame(true, 2, DATA, snapshot.as_bytes());
    assert!(link.local.is_empty());
    link.frame(false, 2, DATA, b"unconfirmed");
    assert!(link.local.is_empty());
    let mut expected = Queue::new();
    send(&mut expected, 2, DATA, b"unconfirmed");
    assert_eq!(link.remote, expected);
    link.frame(true, 2, DATA, prompt.as_bytes());
    expected.clear();
    send(
        &mut expected,
        2,
        DATA,
        format!("{snapshot}{prompt}").as_bytes(),
    );
    assert_eq!(link.local, expected);
    assert_eq!(link.views[&2].extra, 0);
    link.local.clear();
    link.frame(false, 2, DATA, "한abc".as_bytes());
    assert!(link.local.make_contiguous()[9..].starts_with("\x1b[3G한abc".as_bytes()));
}

#[test]
fn interrupted_snapshot_is_forwarded_once() {
    for event in [Some(CLOSE), Some(RESIZE), None] {
        let mut link = Link::default();
        let _grant = attach(&mut link);
        let view = link.views.get_mut(&2).unwrap();
        view.agent = Agent::Codex;
        view.preview = None;
        view.resize();
        let prefix = b"\x1b[?2026h\x1b[1;1H\x1b[J";
        link.frame(true, 2, DATA, prefix);
        let mut expected = Queue::new();
        send(&mut expected, 2, DATA, prefix);
        if let Some(kind) = event {
            let payload = if kind == RESIZE {
                &[80, 0, 10, 0][..]
            } else {
                &[]
            };
            link.frame(true, 2, kind, payload);
            send(&mut expected, 2, kind, payload);
        }
        let later = Instant::now() + Duration::from_secs(1);
        link.tick(later, later);
        assert_eq!(link.local, expected);
    }
}

#[test]
fn credit_and_resize() {
    let mut l = Link::default();
    let _grant = attach(&mut l);
    let view = l.views.get_mut(&2).unwrap();
    assert_eq!(view.agent, Agent::Claude);
    assert!(view.preview.is_some());
    view.display(&mut l.local, 2, b"preview", 0);
    l.frame(false, 2, CREDIT, &4u32.to_le_bytes());
    assert!(l.remote.is_empty());
    l.frame(false, 2, CREDIT, &9u32.to_le_bytes());
    l.frame(false, 2, DATA, b"\xff\x00");
    let mut expected = Queue::new();
    send(&mut expected, 2, CREDIT, &6u32.to_le_bytes());
    send(&mut expected, 2, DATA, b"\xff\x00");
    assert_eq!(l.remote, expected);
    l.frame(false, 2, RESIZE, &[255; 4]);
    assert!(l.views[&2].preview.is_none());
    l.frame(true, 2, CLOSE, b"");
    assert!(l.views.is_empty());
}

#[test]
fn timeout_and_live_disable_preserve_credit() {
    let mut l = Link::default();
    let _grant = attach(&mut l);
    let frame = "\x1b[3;1H────────\x1b[5;1H────────\x1b[6;1H? for shortcuts\x1b[4;1H❯ ";
    l.frame(true, 2, DATA, frame.as_bytes());
    l.frame(false, 2, DATA, b"x");
    let deadline = l.views[&2].preview.as_ref().unwrap().deadline().unwrap();
    let painted = l.local.len();
    let delayed = Instant::now() + Duration::from_millis(1200);
    l.tick(delayed, delayed);
    assert_eq!(l.local.len(), painted, "preview erased before echo");
    l.frame(false, 2, RESIZE, &[80, 0, 10, 0]);
    assert_eq!(
        l.views[&2].preview.as_ref().unwrap().deadline(),
        Some(deadline)
    );
    l.tick(deadline, deadline + Duration::from_secs(1));
    assert!(l.local.len() > painted);
    std::fs::remove_file(l.views[&2].permit.as_ref().unwrap()).unwrap();
    l.tick(
        deadline + Duration::from_secs(1),
        deadline + Duration::from_secs(2),
    );
    let before = l.local.len();
    l.frame(false, 2, DATA, b"y");
    assert_eq!(l.local.len(), before);
    assert_eq!(l.views[&2].extra as usize, before - frame.len() - 3 * 9);
    assert!(!l.views[&2].enabled);
}

#[test]
fn malformed_and_observer_requests_are_transparent() {
    let mut l = Link::default();
    for params in [
        r#"{"rows":10,"cols":80,"observe":true}"#,
        r#"{"rows":10,"cols":80,"observe":0}"#,
        r#"{"rows":-1,"cols":80}"#,
        "null",
    ] {
        let msg = format!(r#"{{"method":"terminal.attach","id":1,"params":{params}}}"#);
        l.frame(false, 0, DATA, msg.as_bytes());
        assert!(l.requests.is_empty());
        assert_eq!(l.remote.len(), msg.len() + 9);
        l.remote.clear();
    }
}

#[test]
#[ignore = "extended relay stress test"]
fn repeated_echo_and_reattach() {
    let mut link = Link::default();
    let frame = "\x1b[3;1H────────\x1b[5;1H────────\x1b[6;1H? for shortcuts\x1b[4;1H❯ \x1b[K";
    for _ in 0..1000 {
        let _grant = attach(&mut link);
        for _ in 0..100 {
            link.frame(true, 2, DATA, frame.as_bytes());
            link.frame(false, 2, DATA, b"x");
            assert!(link.views[&2].extra > 0);
            link.frame(true, 2, DATA, b"x");
            let extra = link.views[&2].extra as u32;
            link.frame(false, 2, CREDIT, &extra.to_le_bytes());
            assert_eq!(link.views[&2].extra, 0);
            assert_eq!(link.remote.len(), 10);
            link.local.clear();
            link.remote.clear();
        }
        link.frame(true, 2, CLOSE, b"");
        assert!(link.views.is_empty() && link.requests.is_empty());
    }
}

#[test]
fn unframed_machine_probe() {
    let mut link = Link::default();
    for incoming in [false, true] {
        let mut packet = b"{\"id\":1,\"result\":{}}\n".to_vec();
        let original = packet.clone();
        link.parse(incoming, &mut packet).unwrap();
        assert!(!link.framed[usize::from(incoming)]);
        assert_eq!(if incoming { &link.local } else { &link.remote }, &original);
    }
}

#[test]
fn fragmented_hello_and_frame() {
    let mut link = Link::default();
    let mut raw = Queue::from(b"{\"id\":1,\"result\":{\"framed\":true}}\n".to_vec());
    send(&mut raw, 7, DATA, b"\xff\x00\n");
    let mut buf = Vec::new();
    for &byte in &raw {
        buf.push(byte);
        link.parse(true, &mut buf).unwrap();
    }
    assert_eq!(link.local, raw);
    assert!(buf.is_empty());
    assert!(link.parse(true, &mut vec![255; 9]).is_err());
}

#[test]
fn same_agent_on_two_channels_requires_separate_grants() {
    let mut link = Link::default();
    let _grant = attach(&mut link);
    link.frame(
        false,
        0,
        DATA,
        br#"{"method":"terminal.attach","id":2,"params":{"rows":10,"cols":80}}"#,
    );
    link.frame(true, 0, DATA, br#"{"id":2,"result":{"channel":3,"terminal":{"address":"t3","created_ms":123,"status":{"app":"claude-code"}}}}"#);
    let frame = "\x1b[3;1H────────\x1b[5;1H────────\x1b[6;1H? for shortcuts\x1b[4;1H❯ ";
    for ch in [2, 3] {
        link.frame(true, ch, DATA, frame.as_bytes());
    }
    link.remote.clear();
    link.local.clear();
    link.frame(false, 3, DATA, b"private");
    assert!(link.local.is_empty());
    link.frame(false, 2, DATA, b"ok");
    assert!(link.local.make_contiguous().ends_with(b"ok"));
    let mut expected = Queue::new();
    send(&mut expected, 3, DATA, b"private");
    send(&mut expected, 2, DATA, b"ok");
    assert_eq!(link.remote, expected);
}

#[test]
fn idle_grant_revocation_restores_draft_by_the_next_scan() {
    let mut link = Link::default();
    let _grant = attach(&mut link);
    let now = Instant::now();
    let next = now + Duration::from_secs(1);
    let later = next + Duration::from_secs(20);
    assert_eq!(link.tick(now, later), next);
    link.frame(
        true,
        2,
        DATA,
        "\x1b[3;1H────────\x1b[5;1H────────\x1b[6;1H? for shortcuts\x1b[4;1H❯ ".as_bytes(),
    );
    link.frame(false, 2, DATA, b"x");
    link.local.clear();
    std::fs::remove_file(link.views[&2].permit.as_ref().unwrap()).unwrap();
    link.tick(next, later);
    assert!(!link.local.is_empty());
    assert!(!link.views[&2].enabled);
    assert!(link.views[&2]
        .preview
        .as_ref()
        .unwrap()
        .deadline()
        .is_none());
}

#[test]
fn label_before_grant() {
    partial_repaint(false);
}
#[test]
fn label_before_resize() {
    partial_repaint(true);
}

fn partial_repaint(resize: bool) {
    let mut link = Link::default();
    let grant = attach(&mut link);
    let path = grant.0.join("t2-123.preview");
    if !resize {
        std::fs::remove_file(&path).unwrap();
    }
    link.frame(true, 2, DATA, b"\x1b[2;1HPassword:");
    if resize {
        link.frame(false, 2, RESIZE, &[81, 0, 10, 0]);
    } else {
        std::fs::write(&path, b"").unwrap();
    }
    let frame = "\x1b[3;1H────────\x1b[5;1H────────\x1b[6;1H? for shortcuts\x1b[4;1H❯ ";
    link.frame(true, 2, DATA, frame.as_bytes());
    link.local.clear();
    link.frame(false, 2, DATA, b"q");
    assert!(
        link.local.is_empty(),
        "preview exposed after resize={resize}"
    );
    link.frame(true, 2, DATA, b"\x1b[2J");
    link.frame(true, 2, DATA, frame.as_bytes());
    link.local.clear();
    link.frame(false, 2, DATA, b"x");
    assert_eq!(link.local.back(), Some(&b'x'));
}

#[test]
fn rejected_hello_allows_unframed_retry() {
    let mut link = Link::default();
    let hello = b"{\"method\":\"hello\",\"id\":1,\"params\":{\"framed\":true}}\n";
    let rejected = b"{\"id\":1,\"error\":{\"message\":\"unsupported\"}}\n";
    let retry = b"{\"method\":\"hello\",\"id\":2,\"params\":{}}\n";
    link.parse(false, &mut hello.to_vec()).unwrap();
    link.parse(true, &mut rejected.to_vec()).unwrap();
    link.parse(false, &mut retry.to_vec()).unwrap();
    assert_eq!(link.remote, [hello.as_slice(), retry].concat());
    assert_eq!(link.local, rejected.as_slice());
}

#[test]
fn fresh_grant_cannot_reuse_old_composer() {
    let mut link = Link::default();
    let grant = attach(&mut link);
    let path = grant.0.join("t2-123.preview");
    std::fs::remove_file(&path).unwrap();
    let frame = "\x1b[3;1H────────\x1b[5;1H────────\x1b[6;1H? for shortcuts\x1b[4;1H❯ ";
    link.frame(true, 2, DATA, frame.as_bytes());
    std::fs::write(path, b"").unwrap();
    link.frame(true, 2, DATA, b"\x1b[4;3H");
    link.local.clear();
    link.frame(false, 2, DATA, b"q");
    assert!(link.local.is_empty(), "stale prompt reused across grant");
    link.frame(true, 2, DATA, frame.as_bytes());
    link.local.clear();
    link.frame(false, 2, DATA, b"z");
    assert_eq!(link.local.back(), Some(&b'z'));
}
