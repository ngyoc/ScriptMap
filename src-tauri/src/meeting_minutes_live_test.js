// 本物の AI で議事録を作る確認（SCRIPTMAP_TEST_ONLY=32ai のときだけ）。会話はすべて作り物
const app = window.__scriptMapApp;
app.resetToSeed();
app.setAutoStructureTestMode(false);
const p = window.__fixture(true, "meeting");
const talk = [
  ["自分", "おはようございます。今日はよろしくお願いします。"],
  ["高橋さん", "よろしくお願いします。昨日は寒かったですね。"],
  ["自分", "まず撮影日ですが、三月十二日の木曜でどうでしょう。"],
  ["高橋さん", "十二日は会議室が使えないかもしれないので、三月十三日の金曜にしましょう。"],
  ["自分", "では十三日の金曜で決まりにします。集合は朝九時で。"],
  ["高橋さん", "はい、それで大丈夫です。"],
  ["自分", "台本の初稿は、私が来週の火曜までに送ります。"],
  ["高橋さん", "ありがとうございます。見積書はこちらで確認しておきます。"],
  ["自分", "照明を借りるかどうかは、費用を見てから決めたいですね。"],
  ["高橋さん", "そうですね。それは次回また話しましょう。"],
  ["自分", "あと、誰かがスタジオに駐車場の台数を聞いておかないといけないですね。"],
  ["高橋さん", "たしかに。撮影費は四十八万円、これは税別で確定です。"],
];
p.transcriptSegments = talk.map(([speaker, text], i) => ({ id: `s${i}`, order: i, t: i * 20, timestampLabel: `00:${String(i * 5).padStart(2, "0")}`, speaker, speakerId: null, channel: null, text, rawText: text }));
p.highlightLinks = [];
app.getState().store.projects.unshift(p);
app.switchProject(p.id);
const t = performance.now();
const res = await app.buildMinutes(p.id);
return { res, sec: Math.round((performance.now() - t) / 100) / 10, engine: p.minutes && p.minutes.engineLabel, text: app.buildMinutesText(), check: ((p.minutes && p.minutes.items) || []).filter((x) => x.check).length };
