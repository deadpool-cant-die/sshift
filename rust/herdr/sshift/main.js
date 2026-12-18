import { View, div } from "gpui-kit";
import { v_flex, h_flex, InputState, Input } from "gpui-base";
import { checking, exec, hc, home, theme, props, closeOverlay } from "herdr";

const alias = /^[a-zA-Z0-9][a-zA-Z0-9_.-]{0,62}$/;
const via = '"$HOME/.local/bin/sshift" herdr ';
const flag = host => home() + "/.config/sshift/" + host + ".off";

export default class Sshift extends View {
  init(_props, cx) {
    this.hosts = [];
    this.message = "";
    this.input = InputState.new({ placeholder: "SSH 별칭 (예: home)" });
    this.input.on("submit", (_, cx) => this.add(cx));
    if (!checking()) this.update(cx);
  }

  update(cx, action) {
    if (this.busy) return;
    this.busy = true;
    this.message = "";
    cx.notify();
    cx.spawn(async cx => {
      try {
        if (action) await action();
        const r = await hc(["machine", "ls", "--json"]);
        if (r.code) throw Error("머신 목록을 불러오지 못했습니다.");
        const hosts = [];
        for (const m of JSON.parse(r.stdout).machines) {
          if (!m.via || !m.target.startsWith(via)) continue;
          const host = m.target.slice(via.length);
          if (!alias.test(host)) continue;
          const state = await exec("/bin/test", ["-e", flag(host)]);
          if (state.code > 1) throw Error("설정을 읽지 못했습니다.");
          hosts.push({ host, name: m.name, enabled: state.code === 1 });
        }
        this.hosts = hosts;
      } catch (error) {
        this.message = String(error.message || error);
      } finally {
        this.busy = false;
        cx.notify();
      }
    });
  }

  add(cx) {
    const host = this.input.value().trim();
    this.update(cx, async () => {
      if (!alias.test(host)) throw Error("SSH 설정에 등록된 별칭을 입력하세요.");
      if (this.hosts.some(m => m.host === host)) throw Error("이미 추가한 머신입니다.");
      const r = await hc(["machine", "add", "--name", "sshift-" + host,
        "--via", via + host, "--session", "sshift", "--json"]);
      if (r.code) throw Error("연결 실패 · SSH 접속과 원격 hc 설치 상태를 확인하세요.");
      this.input.set_value("");
    });
  }

  toggle({host, enabled}, cx) {
    this.update(cx, async () => {
      const result = enabled
        ? await exec("/usr/bin/touch", [flag(host)])
        : await exec("/bin/rm", ["-f", flag(host)]);
      if (result.code) throw Error("예측 설정을 저장하지 못했습니다.");
    });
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
      .child(note("기존 탭을 유지하고 별도 머신을 추가합니다. 새 머신에서 Codex, Claude Code, agy를 열면 입력을 먼저 표시합니다."))
      .child(h_flex().items_center().gap(8)
        .child(Input.new(this.input).flex_1().h(34).px(10).rounded(7).border_1()
          .border_color(t.border).bg(t.background).text_color(t.foreground).text_size(13))
        .child(button("add", this.busy ? "확인 중…" : "머신 추가", cx => this.add(cx), true)))
      .when(Boolean(this.message), el => el.child(div().text_size(12).child(this.message)))
      .child(v_flex().id("hosts").max_h(250).overflow_y_scroll().gap(8)
        .children(this.hosts.map(m => h_flex().items_center()
          .child(div().flex_1().text_size(13).child(m.name))
          .child(button(m.name, m.enabled ? "켜짐 · 끄기" : "꺼짐 · 켜기", cx => this.toggle(m, cx), m.enabled)))))
      .child(note("변경은 약 1초 안에 반영됩니다. 비밀번호나 인증 코드는 예측을 사용하지 않는 연결에서 입력하세요."));
  }
}
