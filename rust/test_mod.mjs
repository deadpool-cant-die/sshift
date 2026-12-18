// Exercise the settings controller without touching live grants or terminals.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const source = readFileSync(new URL("herdr/sshift/main.js", import.meta.url), "utf8");
const actions = [];
const Settings = vm.runInNewContext(
  source.replace(/^import .*;$/gm, "").replace("export default class Sshift", "(class Sshift") + ")",
  {
    View: class {},
    hc: async () => ({code: 0, stdout: '{"machines":[],"terminals":[]}'}),
    exec: async (cmd, args) => { actions.push([cmd, ...args]); return {code: 0}; },
  },
);
const tasks = [];
const cx = {notify() {}, spawn(fn) { tasks.push(fn(cx)); }};
const settings = new Settings();
settings.update(cx);
settings.toggle({path: "tab.preview", enabled: true}, cx);
for (const task of tasks) await task;
assert.deepEqual(actions, [["/bin/rm", "-f", "tab.preview"]]);
