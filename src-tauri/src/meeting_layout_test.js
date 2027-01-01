// TEST 32g（v3.3.0 画面の重なり）。scene / theme は呼び出し側が渡す
const app = window.__scriptMapApp;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const wide = window.innerWidth >= 1400;
const shoot = scene === "shoot";
app.setTheme(theme);
const p = window.__fixture(scene !== "before", shoot ? "shoot" : "meeting");
p.id = `ly-${scene}-${theme}-${window.innerWidth}`;
if (scene === "minutes") p.minutes = window.__min();
if (scene !== "before") {
  p.aiMessages = [
    { id: "u1", role: "user", text: "機材で確認しておくことは?", ts: Date.now() },
    { id: "a1", role: "assistant", engineLabel: "Claude · Sonnet · Low", text: "次の2つです。\n・照明はスタジオの物を使えるか\n・マイクは何人分いるか", ts: Date.now() },
  ];
}
const store = app.getState().store;
store.projects = store.projects.filter((x) => x.id !== p.id);
store.projects.unshift(p);
app.switchProject(p.id);
// 狭い幅では、左右のペインを全部開いた状態で見る
app.toggleInspector(!(shoot && wide));
if (!shoot || !wide) app.setInspectorTab("ai");
app.setViewMode(scene === "minutes" ? "minutes" : "map");
app.autoLayout();
app.fitView();
app.selectNode(null);
if (scene === "live") app.selectNode("c1_0_0");
document.getElementById("toast-banner")?.classList.add("hidden");
await sleep(160);
const box = (id) => {
  const el = document.getElementById(id);
  return el && el.getClientRects().length ? el.getBoundingClientRect() : null;
};
const hit = (a, b) => Boolean(a && b && a.left < b.right - 0.5 && a.right > b.left + 0.5 && a.top < b.bottom - 0.5 && a.bottom > b.top + 0.5);
const seg = box("view-mode-seg");
const bar = box("canvas-toolbar");
const canvas = box("mindmap-canvas");
const inCanvas = (r) => !r || (r.left >= canvas.left - 1 && r.right <= canvas.right + 1);
const header = document.getElementById("unified-toolbar");
const kids = [...header.children].filter((e) => e.getClientRects().length).map((e) => e.getBoundingClientRect());
const headerHit = kids.some((a, i) => kids.slice(i + 1).some((b) => hit(a, b)));
const cut = [...document.querySelectorAll("#unified-toolbar button, #view-mode-seg button, #canvas-toolbar button, .transcript-bar button")]
  .filter((b) => b.getClientRects().length && b.scrollWidth > b.clientWidth + 1).map((b) => b.id || b.textContent.trim());
const overlap = hit(seg, bar);
const scrollZero = document.documentElement.scrollHeight === document.documentElement.clientHeight && document.documentElement.scrollWidth === document.documentElement.clientWidth;
return { overlap, inCanvas: inCanvas(seg) && inCanvas(bar), headerHit, cut, scrollZero, canvasW: Math.round(canvas.width),
  pass: !overlap && inCanvas(seg) && inCanvas(bar) && !headerHit && !cut.length && scrollZero };
