import { View, div } from "gpui-kit";
import { v_flex, h_flex, InputState, Input } from "gpui-base";
import { checking, exec, hc, home, theme, props, closeOverlay } from "herdr";

const alias = /^[a-zA-Z0-9][a-zA-Z0-9_.-]{0,62}$/;
const via = '"$HOME/.local/bin/sshift" herdr ';
const folder = host => home() + "/.config/sshift/" + host + ".tabs";
const agents = ["codex", "claude-code", "claude", "agy"];

export default class Sshift extends View {
  init(_props, cx) {
    this.hosts = [];
    this.message = "";
    this.input = InputState.new({ placeholder: "SSH 별칭 (예: home)" });
    this.input.on("submit", (_, cx) => this.add(cx));
    if (!checking()) this.update(cx);
  }

  update(cx, action, revoke = false) {
    if (this.busy && !revoke) return;
    // A slow listing must neither delay revocation nor restore stale status.
    const request = this.request = (this.request || 0) + 1;
    this.busy = true;
    this.message = "";
    cx.notify();
    cx.spawn(async cx => {
      try {
        if (action) await action();
        const r = await hc(["machine", "ls", "--json"]);
        if (r.code) throw Error("머신 목록을 불러오지 못했습니다.");
        const live = await hc(["ls", "--json"]);
        if (live.code) throw Error("터미널 목록을 불러오지 못했습니다.");
        const terminals = JSON.parse(live.stdout).terminals;
        const hosts = [];
        for (const m of JSON.parse(r.stdout).machines) {
          if (request !== this.request) return;
          if (!m.via || !m.target.startsWith(via)) continue;
          const host = m.target.slice(via.length);
          if (!alias.test(host)) continue;
          for (const t of terminals) {
            if (request !== this.request) return;
            const [machine, id] = t.address.split("/");
            if (machine !== m.name || !id || !/^t[a-zA-Z0-9]{1,32}$/.test(id)) continue;
            const result = await hc(["get", t.address, "--json"]);
            if (result.code) continue;
            const info = JSON.parse(result.stdout);
            const app = info.status?.app ?? info.argv?.[0]?.split("/").pop();
            if (info.address !== t.address || !Number.isSafeInteger(info.created_ms) || info.created_ms <= 0) continue;
            const path = folder(host) + "/" + id + "-" + info.created_ms + ".preview";
            const state = await exec("/usr/bin/stat", ["-f", "%Fm %z %HT", path]);
            const [modified, size, ...type] = state.stdout.trim().split(" ");
            const age = Date.now() - Math.floor(Number(modified) * 1000);
            const regular = type.join(" ") === "Regular File" && size === "0";
            const enabled = state.code === 0 && regular && age >= 0 && age < 15 * 60 * 1000;
            if (enabled || agents.includes(app)) {
              hosts.push({ host, path, name: t.address + " · " + (app || "셸"), enabled });
            }
          }
        }
        if (request === this.request) this.hosts = hosts;
      } catch (error) {
        this.message = String(error.message || error);
      } finally {
        if (request === this.request) this.busy = false;
        cx.notify();
      }
    });
  }

  add(cx) {
    const host = this.input.value().trim();
    this.update(cx, async () => {
      if (!alias.test(host)) throw Error("SSH 설정에 등록된 별칭을 입력하세요.");
      const machines = await hc(["machine", "ls", "--json"]);
      if (machines.code) throw Error("머신 목록을 읽지 못했습니다.");
      if (JSON.parse(machines.stdout).machines.some(m => m.target === via + host)) throw Error("이미 추가한 머신입니다.");
      const r = await hc(["machine", "add", "--name", "sshift-" + host,
        "--via", via + host, "--session", "sshift", "--json"]);
      if (r.code) throw Error("연결 실패 · SSH 접속과 원격 hc 설치 상태를 확인하세요.");
      this.input.set_value("");
    });
  }

  toggle({host, path, enabled}, cx) {
    this.update(cx, async () => {
      if (!enabled) {
        const dir = await exec("/bin/mkdir", ["-p", "-m", "700", folder(host)]);
        if (dir.code) throw Error("예측 설정 폴더를 만들지 못했습니다.");
        const link = await exec("/bin/test", ["-L", path]);
        if (link.code !== 1) throw Error("설정 파일을 확인할 수 없습니다.");
      }
      const result = enabled
        ? await exec("/bin/rm", ["-f", path])
        : await exec("/usr/bin/touch", [path]);
      if (result.code) throw Error("예측 설정을 저장하지 못했습니다.");
    }, enabled);
  }

  render() {
    const t = theme();
    const button = (id, label, click, active) => div().id(id).rounded(7).px(12).py(7)
      .text_size(12).font_medium().bg(active ? t.solid : t.hover)
      .text_color(active ? t.solid_foreground : t.foreground)
      .cursor_pointer().hover(s => s.opacity(0.8)).on_click((_, cx) => click(cx)).child(label);
    const note = text => div().text_size(12).line_height("18px").text_color(t.muted).child(text);
    return v_flex().w_full().p(20).gap(14).bg(t.popover).text_color(t.foreground)
      .child(h_flex().items_center()
        .child(div().flex_1().font_semibold().text_size(16).child("sshift  ·  입력 예측"))
        .child(button("close", "닫기", () => closeOverlay(props().overlay))))
      .child(note("기본은 원격 화면만 표시합니다. sshift 머신에서 연 탭별로 15분간 예측을 허용할 수 있습니다."))
      .child(h_flex().items_center().gap(8)
        .child(Input.new(this.input).flex_1().h(34).px(10).rounded(7).border_1()
          .border_color(t.border).bg(t.background).text_color(t.foreground).text_size(13))
        .child(button("add", this.busy ? "확인 중…" : "머신 추가", cx => this.add(cx), true)))
      .when(Boolean(this.message), el => el.child(div().text_size(12).child(this.message)))
      .when(!this.busy && !this.hosts.length, el => el.child(note("sshift 머신에서 Codex, Claude Code 또는 agy를 열어주세요.")))
      .child(v_flex().id("hosts").max_h(250).overflow_y_scroll().gap(8)
        .children(this.hosts.map(m => h_flex().items_center()
          .child(div().flex_1().text_size(13).child(m.name))
          .child(this.busy && !m.enabled ? note("확인 중…") :
            button(m.name, m.enabled ? "허용 취소" : "15분 허용", cx => this.toggle(m, cx), m.enabled)))))
      .child(note("목록은 허용 상태를 표시합니다. 셸에서 앱을 시작했다면 탭을 다시 연결하세요. 인증 전에는 허용을 취소하세요."));
  }
}
