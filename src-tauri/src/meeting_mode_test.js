// TEST 32（v3.3.0 会議／撮影モード）。会話・人名・会社名はすべて作り物
const app = window.__scriptMapApp;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const proj = () => app.getState().activeProject;
const node = (id) => proj().mindNodes.find((n) => n.id === id);
const shown = (el) => Boolean(el && el.getClientRects().length > 0);
const load = async (talk, mode, edit) => {
  const p = window.__fixture(talk, mode);
  p.id = `${p.id}-${Math.random().toString(36).slice(2, 7)}`;
  if (edit) edit(p);
  const store = app.getState().store;
  store.projects.unshift(p);
  app.switchProject(p.id);
  app.autoLayout();
  app.fitView();
  await sleep(60);
  return p;
};
const results = {};
// window.__t32 は、途中で止まったときにどこまで進んだかを知るための印
app.resetToSeed();
app.setAutoStructureTestMode(true);

// 32a：会議では撮影だけの物が見えず、コマンドもキーも効かない。切り替えてもデータは同じ
window.__t32 = "a";
{
  await load(true, "meeting");
  const before = JSON.stringify([proj().mindNodes, proj().scriptBlocks, proj().highlightLinks, proj().transcriptSegments]);
  const visibleShootOnly = [...document.querySelectorAll(".shoot-only")].filter(shown).map((e) => e.id || e.className);
  const dots = document.querySelectorAll("#nodes-layer [data-toggle-topic]").length;
  const colored = document.querySelectorAll("#transcript-list mark").length;
  app.selectNode("m2_1");
  for (const [key, code] of [["1", "Digit1"], ["2", "Digit2"], ["d", "KeyD"], ["n", "KeyN"]]) {
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key, code, bubbles: true }));
  }
  for (const id of ["status.spoken", "progress.doneNext", "cue.quickAdd", "prompter.toggleOverlay", "drop.linkSpoken", "filter.todo", "mode.toggleRecord"]) app.runCommand(id);
  await sleep(40);
  const cueHidden = !shown(document.getElementById("prompter-modal"));
  const listed = app.getCommands().map((c) => c.id).filter((id) => /^(status|progress|cue|prompter|filter)\./.test(id) && app.isCommandAvailable(id));
  app.setTestRecording(true);
  app.setWorkMode("shoot");
  await sleep(40);
  const recKept = app.getState().isRecording;
  const shootDots = document.querySelectorAll("#nodes-layer [data-toggle-topic]").length;
  const scriptShown = shown(document.getElementById("script-pane"));
  app.setWorkMode("meeting");
  app.setTestRecording(false);
  await sleep(40);
  const same = JSON.stringify([proj().mindNodes, proj().scriptBlocks, proj().highlightLinks, proj().transcriptSegments]) === before;
  results.a = { visibleShootOnly, dots, colored, cueHidden, listed, recKept, shootDots, scriptShown, same,
    pass: !visibleShootOnly.length && dots === 0 && colored === 0 && cueHidden && !listed.length && recKept && shootDots === 9 && scriptShown && same };
}

// 32b：前の版の「追加で話す」は「まだ」、「話さない」は件数に入れない。保存データの値は書き換えない
window.__t32 = "b";
{
  await load(false, "shoot", (p) => {
    delete p.workMode;
    p.mindNodes.find((n) => n.id === "m0_0").status = "extra";
    p.mindNodes.find((n) => n.id === "m0_1").status = "skip";
    p.mindNodes.find((n) => n.id === "m1_0").status = "spoken";
  });
  const openedAs = app.getWorkMode();
  app.setWorkMode("shoot");
  await sleep(40);
  const btn = document.getElementById("btn-check-missed").textContent.replace(/\s+/g, " ").trim();
  const pend = app.listPendingTopicItems().map((x) => x.nodeId);
  const raw = [node("m0_0").status, node("m0_1").status, node("m1_0").status].join(",");
  const dot = document.querySelector('#nodes-layer [data-toggle-topic="m1_1"]');
  dot.click();
  await sleep(40);
  const clicked = node("m1_1").status;
  app.runCommand("edit.undo");
  await sleep(40);
  results.b = { openedAs, btn, pend: pend.length, raw, clicked, undone: node("m1_1").status,
    pass: openedAs === "meeting" && /まだの話題\s*7/.test(btn) && pend.includes("m0_0") && !pend.includes("m0_1") && raw === "extra,skip,spoken" && clicked === "spoken" && node("m1_1").status === "todo" };
}

// 32c：自動追従。会議は状態を変えずに枝と結ぶ。撮影は「済」にする
window.__t32 = "c";
{
  await app.setPrefs({ transcription: { autoFollow: true, autoFollowMode: "auto", autoPlaceOnMap: false } });
  await load(false, "meeting");
  const nodesBefore = proj().mindNodes.length;
  app.setTestRecording(true); // 「いまの話題」は録音中だけ出す
  app.addUtterance("機材はスタジオの照明とマイクを借ります。", "高橋さん");
  await sleep(120);
  const m = { status: node("m2_1").status, links: proj().highlightLinks.filter((l) => l.mindNodeId === "m2_1").length,
    now: document.getElementById("now-topic-label").textContent, note: node("m2_1").rawQuote, added: proj().mindNodes.length - nodesBefore,
    dashed: Boolean(document.querySelector('[data-mind-node="m2_1"].is-empty-topic')) };
  app.setTestRecording(false);
  await load(false, "shoot");
  app.addUtterance("機材はスタジオの照明とマイクを借ります。", "高橋さん");
  await sleep(120);
  const s = { status: node("m2_1").status };
  results.c = { m, s, pass: m.status === "todo" && m.links === 1 && /機材/.test(m.now) && !m.note && m.added === 0 && m.dashed && s.status === "spoken" };
}

// 32d：空の枝は点線。中身が入ると実線になり、数が減る。AI が変えた所だけを元に戻せる
window.__t32 = "d";
{
  await load(true, "meeting");
  const cls = (id) => Boolean(document.querySelector(`[data-mind-node="${id}"].is-empty-topic`));
  const start = [cls("m2_1"), cls("m2_2"), cls("m2_0")].join();
  const label0 = document.getElementById("btn-topic-status").textContent.trim();
  const r = app.applyAiOperations([{ type: "add_node", parentId: "m2_1", label: "照明とマイク2本" }], { engineLabel: "テスト" });
  app.getAiMessages().push({ id: "t32", role: "assistant", text: "足しました", ts: Date.now(), appliedOpsCount: 1, historyEntryId: r.historyEntryId });
  await sleep(40);
  const filled = cls("m2_1");
  app.applyAiOperations([{ type: "update_node", nodeId: "m2_2", label: "衣装と小物" }], { engineLabel: "テスト" });
  const undone = app.undoAiMessage("t32");
  await sleep(40);
  const kept = node("m2_2").label;
  results.d = { start, label0, filled, undone, back: cls("m2_1"), kept,
    pass: start === "true,true,false" && /まだ話していない議題\s*2/.test(label0) && !filled && undone && cls("m2_1") && kept === "衣装と小物" };
}

// 32e：議事録。言っていない担当・期限は空にし、手で直した行は作り直しても残る。AI を切っていても止まらない
window.__t32 = "e";
{
  await load(true, "meeting");
  const mapBefore = JSON.stringify(proj().mindNodes);
  await app.finishTranscriptAfterStop(proj().id);
  for (let i = 0; i < 60 && !(proj().minutes && proj().minutes.items.length); i += 1) await sleep(50);
  const items = (proj().minutes && proj().minutes.items) || [];
  const invented = items.find((x) => x.text.includes("担当の確認"));
  const real = items.find((x) => x.kind === "todo" && x.owner === "高橋さん");
  const opened = app.getState().viewMode;
  const rowTimes = document.querySelectorAll("#minutes-view [data-min-act='jump']").length;
  if (real) { real.text = "見積書を確認して返事をする"; real.edited = true; }
  const res2 = await app.buildMinutes(proj().id);
  const again = proj().minutes.items;
  const keptEdit = again.filter((x) => x.text === "見積書を確認して返事をする").length === 1 && again.filter((x) => x.owner === "高橋さん").length === 1;
  const count = again.length;
  await app.setPrefs({ drop: { aiEnabled: false } });
  const off = await app.buildMinutes(proj().id);
  await sleep(40);
  const offText = document.getElementById("minutes-view").textContent;
  const keptWhenOff = proj().minutes.items.length === count;
  await app.setPrefs({ drop: { aiEnabled: true } });
  results.e = { count, opened, rowTimes, invented: invented && [invented.owner, invented.due], real: real && [real.owner, real.due], res2, keptEdit, off, offShown: /AI/.test(offText), keptWhenOff,
    copy: app.buildMinutesText().slice(0, 80), mapSame: JSON.stringify(proj().mindNodes) === mapBefore,
    pass: items.length >= 3 && opened === "minutes" && rowTimes >= 3 && Boolean(invented) && invented.owner === "" && invented.due === "" && Boolean(real) && real.due.includes("金曜")
      && keptEdit && off.off === true && keptWhenOff && /AI/.test(offText) && JSON.stringify(proj().mindNodes) === mapBefore };
  app.setViewMode("map");
}

// 32f：発話500件・ノード約200件での切り替えと、発話の追加
window.__t32 = "f";
{
  await load(true, "meeting", (p) => {
    for (let i = 0; i < 500; i += 1) {
      p.transcriptSegments.push({ id: `x${i}`, order: 20 + i, t: 800 + i * 4, timestampLabel: "20:00", speaker: i % 2 ? "自分" : "高橋さん", speakerId: null, channel: null, text: `確認用の発言その${i}。撮影の段取りについて話しています。`, rawText: "" });
    }
    for (let i = 0; i < 180; i += 1) {
      p.mindNodes.push({ id: `y${i}`, parentId: `m${i % 4}_0`, isFloating: false, label: `確認用の項目${i}`, rawQuote: null, isRawBlock: false, status: "todo", x: 0, y: 0, scriptBlockId: null, linkGroupId: null, linkColor: null, collapsed: false, revision: 1, fromTalk: true });
    }
  });
  await sleep(200);
  const row0 = document.querySelector("#transcript-list [data-seg-id]");
  const times = [];
  for (let i = 0; i < 6; i += 1) {
    const t = performance.now();
    app.setWorkMode(i % 2 ? "meeting" : "shoot");
    void document.body.offsetHeight;
    times.push(Math.round(performance.now() - t));
    await sleep(60);
  }
  app.resetDebugMetrics();
  const add = [];
  for (let i = 0; i < 20; i += 1) {
    const t = performance.now();
    app.addUtterance(`追加の発言${i}。天気の話をしています。`, "自分");
    add.push(performance.now() - t);
    await sleep(5);
  }
  const t = performance.now();
  app.selectNode("c1_0_0");
  void document.body.offsetHeight;
  const pick = Math.round((performance.now() - t) * 10) / 10;
  const full = app.getDebugMetrics().transcriptFullRenders;
  const avgAdd = Math.round((add.reduce((a, b) => a + b, 0) / add.length) * 100) / 100;
  results.f = { switchMs: times, avgAdd, pick, fullRenders: full, focus: app.getTalkFocus(), hadRow: Boolean(row0),
    pass: times.slice().sort((a, b) => a - b)[3] < 150 && Math.max(...times) < 600 && avgAdd < 16 && full === 0 && app.getTalkFocus().segIds.includes("s3") };
}
app.setAutoStructureTestMode(false);
app.resetToSeed();
app.flushPendingStoreSync();
await sleep(120);
results.pass = ["a", "b", "c", "d", "e", "f"].every((k) => results[k].pass);
return results;
