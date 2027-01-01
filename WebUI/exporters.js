/* ScriptMap 書き出し・読み込みモジュール（XMind / JSON / Markdown / OPML / SRT / 撮影レポート / SVG） */
(() => {
  "use strict";

  const XMIND_LEGACY_SPOKEN_RE = /^\u2705/;
  const XMIND_LEGACY_SKIP_RE = /^\u{1F6AB}/u;
  const XMIND_LEGACY_EXTRA_RE = /^\u{1F525}/u;
  const XMIND_LEGACY_PREFIX_RE = /^[\u2705\u{1F4CB}\u{1F6AB}\u{1F525}]\s*/u;

  const MAX_XMIND_TOPICS = 5000;
  const MAX_XMIND_DEPTH = 64;
  const MAX_XMIND_TEXT_BYTES = 50 * 1024 * 1024;
  const XML10_INVALID_RE = /[\x00-\x08\x0B\x0C\x0E-\x1F\x7F]/g;

  function escapeXml(str) {
    return String(str ?? "")
      .replace(XML10_INVALID_RE, "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&apos;");
  }

  function escapeXmlAttr(str) {
    return escapeXml(str)
      .replace(/\r/g, "&#13;")
      .replace(/\n/g, "&#10;")
      .replace(/\t/g, "&#9;");
  }

  function sanitizeFiniteSec(raw, fallback = 0) {
    const n = Number(raw);
    return Number.isFinite(n) && n >= 0 ? n : fallback;
  }

  function formatSrtTimestamp(secRaw) {
    const safeSec = sanitizeFiniteSec(secRaw, 0);
    const msTotal = Math.max(0, Math.round(safeSec * 1000));
    const h = Math.floor(msTotal / 3600000);
    const m = Math.floor((msTotal % 3600000) / 60000);
    const s = Math.floor((msTotal % 60000) / 1000);
    const ms = msTotal % 1000;
    return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")},${String(ms).padStart(3, "0")}`;
  }

  function parseLabelSeconds(label, fallbackSec) {
    const parts = String(label || "").split(":").map((v) => parseInt(v, 10));
    if (parts.length === 2 && !parts.some(Number.isNaN)) return parts[0] * 60 + parts[1];
    if (parts.length === 3 && !parts.some(Number.isNaN)) return parts[0] * 3600 + parts[1] * 60 + parts[2];
    return fallbackSec;
  }

  function formatElapsedSec(sec) {
    const total = Math.max(0, Math.floor(Number(sec || 0)));
    const h = Math.floor(total / 3600);
    const m = Math.floor((total % 3600) / 60);
    const s = total % 60;
    return h > 0
      ? `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`
      : `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  }

  // ==================== XMind 読込（新旧形式・折りたたみ・独自メタデータ復元） ====================

  function inferStatusFromXMind(topic) {
    const markers = (topic.markers || []).map((m) => m.markerId || "");
    const labels = (topic.labels || []).map((l) => String(l).toLowerCase());
    const title = topic.title || "";
    if (markers.some((m) => m.includes("task-done") || m.includes("symbol-right")) || labels.includes("spoken") || XMIND_LEGACY_SPOKEN_RE.test(title)) return "spoken";
    if (markers.some((m) => m.includes("symbol-wrong") || m.includes("flag-gray")) || labels.includes("skip") || XMIND_LEGACY_SKIP_RE.test(title)) return "skip";
    if (markers.some((m) => m.includes("star") || m.includes("flag-red") || m.includes("priority-1")) || labels.includes("extra") || XMIND_LEGACY_EXTRA_RE.test(title)) return "extra";
    return "todo";
  }

  function convertXMindJsonTopic(topic, budget, metaById, depth = 0, { isFloating = false } = {}) {
    if (depth > MAX_XMIND_DEPTH) {
      throw new Error(`XMind の階層が上限（${MAX_XMIND_DEPTH}段）を超えています`);
    }
    if (++budget.visited > MAX_XMIND_TOPICS) {
      throw new Error(`XMind のトピック数が上限（${MAX_XMIND_TOPICS}件）を超えています`);
    }
    const id = topic.id || `xm-${budget.n++}`;
    const rawTitle = (topic.title || "無題トピック").trim();
    const status = inferStatusFromXMind(topic);
    const cleanTitle = rawTitle.replace(XMIND_LEGACY_PREFIX_RE, "");
    const attached = (topic.children && topic.children.attached) || [];
    const detachedRaw = (depth === 0 && topic.children && Array.isArray(topic.children.detached))
      ? topic.children.detached
      : [];
    const summaryTopicsRaw = (topic.children && Array.isArray(topic.children.summary))
      ? topic.children.summary
      : [];
    const smMeta = metaById.get(id) || {};
    const children = [];
    for (const c of attached) {
      const converted = convertXMindJsonTopic(c, budget, metaById, depth + 1, { isFloating: false });
      if (converted) children.push(converted);
    }
    const detached = [];
    for (const d of detachedRaw) {
      const converted = convertXMindJsonTopic(d, budget, metaById, 1, { isFloating: true });
      if (converted) detached.push(converted);
    }
    const summaryNodesById = new Map();
    for (const st of summaryTopicsRaw) {
      const converted = convertXMindJsonTopic(st, budget, metaById, depth + 1, { isFloating: false });
      if (converted) {
        converted.isSummaryNode = true;
        summaryNodesById.set(converted.id, converted);
      }
    }
    const summaries = [];
    if (Array.isArray(topic.summaries)) {
      for (const sm of topic.summaries) {
        if (!sm || !sm.topicId) continue;
        const summaryNode = summaryNodesById.get(sm.topicId);
        if (!summaryNode) continue;
        let startIdx = 0;
        let endIdx = Math.max(0, children.length - 1);
        const m = String(sm.range || "").match(/\(?\s*(\d+)\s*,\s*(\d+)\s*\)?/);
        if (m) {
          startIdx = Math.max(0, Math.min(children.length - 1, Number(m[1])));
          endIdx = Math.max(startIdx, Math.min(children.length - 1, Number(m[2])));
        }
        const targetIds = children.slice(startIdx, endIdx + 1).map((c) => c.id);
        if (targetIds.length > 0) {
          summaries.push({
            id: sm.id || `sm-${budget.n++}`,
            targetIds,
            summaryNode,
          });
        }
      }
    }
    const posX = topic.position && Number.isFinite(Number(topic.position.x))
      ? Number(topic.position.x)
      : (Number.isFinite(Number(smMeta.x)) ? Number(smMeta.x) : null);
    const posY = topic.position && Number.isFinite(Number(topic.position.y))
      ? Number(topic.position.y)
      : (Number.isFinite(Number(smMeta.y)) ? Number(smMeta.y) : null);
    return {
      id,
      title: cleanTitle || "無題トピック",
      notes: (topic.notes && topic.notes.plain && topic.notes.plain.content ? topic.notes.plain.content.trim() : ""),
      status,
      collapsed: topic.branch === "folded" || Boolean(smMeta.collapsed),
      isRawBlock: Boolean(smMeta.isRawBlock),
      isFloating: Boolean(isFloating || smMeta.isFloating),
      isSummaryNode: Boolean(smMeta.isSummaryNode),
      x: posX,
      y: posY,
      children,
      detached,
      summaries,
    };
  }

  function parseLegacyXMindXml(xmlText) {
    // DOMParser を優先して title / notes / marker / branch / detached を正確に復元
    if (typeof DOMParser !== "undefined") {
      const doc = new DOMParser().parseFromString(xmlText, "application/xml");
      if (doc.querySelector("parsererror")) {
        throw new Error("content.xml の形式が不正です");
      }
      const sheet = doc.querySelector("sheet");
      const rootEl = sheet ? sheet.querySelector(":scope > topic") : doc.querySelector("topic");
      if (rootEl) {
        let counter = 1;
        let visited = 0;
        const walk = (el, depth = 0, isFloating = false) => {
          if (depth > MAX_XMIND_DEPTH) {
            throw new Error(`XMind の階層が上限（${MAX_XMIND_DEPTH}段）を超えています`);
          }
          if (++visited > MAX_XMIND_TOPICS) {
            throw new Error(`XMind のトピック数が上限（${MAX_XMIND_TOPICS}件）を超えています`);
          }
          const titleEl = el.querySelector(":scope > title");
          const notesEl = el.querySelector(":scope > notes > plain");
          const posEl = el.querySelector(":scope > position");
          const markerRefs = Array.from(el.querySelectorAll(":scope > marker-refs > marker-ref")).map((m) => ({
            markerId: m.getAttribute("marker-id") || "",
          }));
          const rawTitle = (titleEl ? titleEl.textContent : "無題トピック").trim();
          const status = inferStatusFromXMind({ title: rawTitle, markers: markerRefs, labels: [] });
          const cleanTitle = rawTitle.replace(XMIND_LEGACY_PREFIX_RE, "");
          const childrenWrap = el.querySelector(":scope > children > topics[type='attached']") || el.querySelector(":scope > children > topics:not([type='detached'])");
          const childEls = childrenWrap ? Array.from(childrenWrap.querySelectorAll(":scope > topic")) : [];
          const detachedWrap = depth === 0 ? el.querySelector(":scope > children > topics[type='detached']") : null;
          const detachedEls = detachedWrap ? Array.from(detachedWrap.querySelectorAll(":scope > topic")) : [];
          const px = posEl && Number.isFinite(Number(posEl.getAttribute("svg:x") ?? posEl.getAttribute("x")))
            ? Number(posEl.getAttribute("svg:x") ?? posEl.getAttribute("x"))
            : null;
          const py = posEl && Number.isFinite(Number(posEl.getAttribute("svg:y") ?? posEl.getAttribute("y")))
            ? Number(posEl.getAttribute("svg:y") ?? posEl.getAttribute("y"))
            : null;
          return {
            id: el.getAttribute("id") || `xml-${counter++}`,
            title: cleanTitle || "無題トピック",
            notes: notesEl ? notesEl.textContent.trim() : "",
            status,
            collapsed: el.getAttribute("branch") === "folded",
            isRawBlock: false,
            isFloating: Boolean(isFloating),
            x: px,
            y: py,
            children: childEls.map((c) => walk(c, depth + 1, false)).filter(Boolean),
            detached: detachedEls.map((d) => walk(d, 1, true)).filter(Boolean),
          };
        };
        return walk(rootEl, 0, false);
      }
    }
    return null;
  }

  async function parseXMindBuffer(data) {
    if (typeof window.JSZip === "undefined") {
      throw new Error("JSZip ライブラリが読み込まれていません");
    }
    if (data && data.byteLength > 50 * 1024 * 1024) {
      throw new Error("ファイルサイズが大きすぎます（上限 50MB）");
    }
    const zip = await window.JSZip.loadAsync(data);

    // ScriptMap 固有補助メタデータがあれば読み込み（他アプリと完全互換）
    const metaById = new Map();
    const smMetaFile = zip.file("scriptmap-meta.json");
    if (smMetaFile) {
      try {
        const metaParsed = JSON.parse(await smMetaFile.async("string"));
        if (metaParsed && Array.isArray(metaParsed.nodes)) {
          for (const m of metaParsed.nodes) {
            if (m && m.id) metaById.set(m.id, m);
          }
        }
      } catch {
        // 無視
      }
    }

    const contentJsonFile = zip.file("content.json");
    if (contentJsonFile) {
      const text = await contentJsonFile.async("string");
      if (text.length > MAX_XMIND_TEXT_BYTES) {
        throw new Error("展開後の content.json がサイズ上限を超えています");
      }
      const parsed = JSON.parse(text);
      const sheets = Array.isArray(parsed) ? parsed : [parsed];
      const firstSheet = sheets.find((s) => s.rootTopic) || sheets[0];
      if (!firstSheet || !firstSheet.rootTopic) throw new Error("content.json に rootTopic が見つかりません");
      const root = convertXMindJsonTopic(firstSheet.rootTopic, { n: 1, visited: 0 }, metaById, 0);
      return { sheetTitle: firstSheet.title || root.title || "XMindインポート案件", root, sheetCount: sheets.length };
    }
    const contentXmlFile = zip.file("content.xml");
    if (contentXmlFile) {
      const xmlText = await contentXmlFile.async("string");
      if (xmlText.length > MAX_XMIND_TEXT_BYTES) {
        throw new Error("展開後の content.xml がサイズ上限を超えています");
      }
      const root = parseLegacyXMindXml(xmlText);
      if (!root) throw new Error("content.xml の解析に失敗しました");
      return { sheetTitle: root.title || "XMindインポート案件", root, sheetCount: 1 };
    }
    throw new Error(".xmind ファイル内に content.json または content.xml が見つかりません");
  }

  function statusToXMindMarker(status) {
    if (status === "spoken") return [{ markerId: "task-done" }];
    if (status === "skip") return [{ markerId: "symbol-wrong" }];
    return [];
  }

  async function buildXMindBytes(projectTitle, nodes, summaries = []) {
    const byId = new Map(nodes.map((n) => [n.id, n]));
    const summaryNodeIds = new Set();
    const summariesByParent = new Map();
    for (const sm of Array.isArray(summaries) ? summaries : []) {
      if (!sm || !sm.summaryNodeId || !byId.has(sm.summaryNodeId)) continue;
      summaryNodeIds.add(sm.summaryNodeId);
      const pid = sm.parentId && byId.has(sm.parentId) ? sm.parentId : null;
      if (!summariesByParent.has(pid)) summariesByParent.set(pid, []);
      summariesByParent.get(pid).push(sm);
    }

    const childrenMap = new Map();
    for (const node of nodes) {
      if (node.isSummaryNode || summaryNodeIds.has(node.id)) continue;
      const key = node.parentId && byId.has(node.parentId) ? node.parentId : null;
      if (!childrenMap.has(key)) childrenMap.set(key, []);
      childrenMap.get(key).push(node);
    }
    // サマリーノード自身の子孫は通常どおりぶら下げる
    for (const node of nodes) {
      if (!node.parentId || !summaryNodeIds.has(node.parentId)) continue;
      if (!childrenMap.has(node.parentId)) childrenMap.set(node.parentId, []);
      if (!childrenMap.get(node.parentId).some((c) => c.id === node.id)) {
        childrenMap.get(node.parentId).push(node);
      }
    }

    const buildTopic = (node, visited = new Set()) => {
      if (visited.has(node.id)) return { id: node.id, title: node.label };
      visited.add(node.id);
      const kids = childrenMap.get(node.id) || [];
      const topic = {
        id: node.id,
        title: node.label,
        labels: [node.status],
        markers: statusToXMindMarker(node.status),
      };
      if (node.collapsed) topic.branch = "folded";
      if (node.rawQuote) topic.notes = { plain: { content: node.rawQuote } };
      if (kids.length > 0) topic.children = { attached: kids.map((k) => buildTopic(k, visited)) };

      // XMind 標準 summaries 出力（children.summary + summaries[].range）
      const pSummaries = summariesByParent.get(node.id) || [];
      if (pSummaries.length > 0 && kids.length > 0) {
        const kidIndex = new Map(kids.map((k, idx) => [k.id, idx]));
        const outSummaries = [];
        const outSummaryTopics = [];
        for (const sm of pSummaries) {
          const indices = (sm.targetNodeIds || [])
            .map((tid) => kidIndex.get(tid))
            .filter((idx) => typeof idx === "number");
          const sumNode = byId.get(sm.summaryNodeId);
          if (!indices.length || !sumNode) continue;
          const minIdx = Math.min(...indices);
          const maxIdx = Math.max(...indices);
          outSummaries.push({
            id: sm.id || `sm-${outSummaries.length + 1}`,
            range: `(${minIdx},${maxIdx})`,
            topicId: sumNode.id,
          });
          outSummaryTopics.push(buildTopic(sumNode, visited));
        }
        if (outSummaries.length > 0) {
          if (!topic.children) topic.children = {};
          topic.children.summary = outSummaryTopics;
          topic.summaries = outSummaries;
        }
      }
      return topic;
    };
    const roots = childrenMap.get(null) || [];
    const mainRoots = roots.filter((r) => !r.isFloating);
    const floatingRoots = roots.filter((r) => Boolean(r.isFloating));
    const rootTopic = mainRoots.length === 1
      ? buildTopic(mainRoots[0])
      : mainRoots.length > 1
        ? { id: "root-synthetic", title: projectTitle, children: { attached: mainRoots.map((r) => buildTopic(r)) } }
        : { id: "root-synthetic", title: projectTitle };

    if (floatingRoots.length > 0) {
      if (!rootTopic.children) rootTopic.children = {};
      rootTopic.children.detached = floatingRoots.map((fr) => {
        const dt = buildTopic(fr);
        dt.position = {
          x: Number.isFinite(Number(fr.x)) ? Math.round(Number(fr.x)) : 0,
          y: Number.isFinite(Number(fr.y)) ? Math.round(Number(fr.y)) : 0,
        };
        return dt;
      });
    }

    const contentJson = [{ id: "sheet-1", class: "sheet", title: projectTitle, rootTopic, topicPositioning: "fixed" }];
    const metadataJson = { creator: { name: "ScriptMap", version: "3.0.1" }, activeSheetId: "sheet-1" };
    const scriptmapMeta = {
      schemaVersion: 3,
      nodes: nodes.map((n) => ({
        id: n.id,
        isRawBlock: Boolean(n.isRawBlock),
        collapsed: Boolean(n.collapsed),
        isFloating: Boolean(n.isFloating),
        isSummaryNode: Boolean(n.isSummaryNode),
        summaryId: n.summaryId || null,
        x: Number.isFinite(Number(n.x)) ? Math.round(Number(n.x)) : 0,
        y: Number.isFinite(Number(n.y)) ? Math.round(Number(n.y)) : 0,
      })),
      summaries: (Array.isArray(summaries) ? summaries : []).map((sm) => ({
        id: sm.id,
        parentId: sm.parentId,
        targetNodeIds: Array.isArray(sm.targetNodeIds) ? sm.targetNodeIds.slice() : [],
        summaryNodeId: sm.summaryNodeId,
      })),
    };
    const manifestJson = {
      "file-entries": {
        "content.json": {},
        "metadata.json": {},
        "scriptmap-meta.json": {},
      },
    };

    const zip = new window.JSZip();
    zip.file("content.json", JSON.stringify(contentJson, null, 2));
    zip.file("metadata.json", JSON.stringify(metadataJson, null, 2));
    zip.file("scriptmap-meta.json", JSON.stringify(scriptmapMeta, null, 2));
    zip.file("manifest.json", JSON.stringify(manifestJson, null, 2));
    return zip.generateAsync({ type: "uint8array", compression: "DEFLATE" });
  }

  // ==================== Markdown / OPML / 撮影レポート / テキスト / SRT / SVG ====================

  function buildMarkdownOutline(proj) {
    const byId = new Map(proj.mindNodes.map((n) => [n.id, n]));
    const childrenMap = new Map();
    for (const n of proj.mindNodes) {
      const k = n.parentId && byId.has(n.parentId) ? n.parentId : null;
      if (!childrenMap.has(k)) childrenMap.set(k, []);
      childrenMap.get(k).push(n);
    }
    const lines = [`# ${proj.title}`, ""];
    const visited = new Set();

    const walk = (node, depth) => {
      if (visited.has(node.id)) return;
      visited.add(node.id);
      if (depth > 0) {
        const indent = "  ".repeat(depth - 1);
        const label = String(node.label || "").replace(/\r?\n/g, " ");
        if (proj.workMode !== "shoot") {
          lines.push(`${indent}- ${label}`);
        } else if (node.status === "spoken") {
          lines.push(`${indent}- [x] ${label}`);
        } else if (node.status === "skip") {
          lines.push(`${indent}- ~~${label}~~`);
        } else {
          lines.push(`${indent}- [ ] ${label}`);
        }
        if (node.rawQuote && !node.isRawBlock) {
          lines.push(`${indent}  > ${String(node.rawQuote).replace(/\r?\n/g, " ")}`);
        }
      }
      for (const ch of childrenMap.get(node.id) || []) {
        walk(ch, depth + 1);
      }
    };
    const roots = childrenMap.get(null) || [];
    for (const r of roots.filter((x) => !x.isFloating)) {
      walk(r, 0);
    }
    const floatingRoots = roots.filter((x) => Boolean(x.isFloating));
    if (floatingRoots.length > 0) {
      lines.push("", "## 独立トピック");
      for (const fr of floatingRoots) {
        walk(fr, 1);
      }
    }
    return lines.join("\n") + "\n";
  }

  function buildOpmlXml(proj) {
    const byId = new Map(proj.mindNodes.map((n) => [n.id, n]));
    const childrenMap = new Map();
    for (const n of proj.mindNodes) {
      const k = n.parentId && byId.has(n.parentId) ? n.parentId : null;
      if (!childrenMap.has(k)) childrenMap.set(k, []);
      childrenMap.get(k).push(n);
    }
    const visited = new Set();
    const buildNode = (node, indent) => {
      if (visited.has(node.id)) return "";
      visited.add(node.id);
      const kids = childrenMap.get(node.id) || [];
      const noteAttr = node.rawQuote ? ` _note="${escapeXmlAttr(node.rawQuote)}"` : "";
      const attrs = `text="${escapeXmlAttr(node.label)}" _status="${escapeXmlAttr(node.status)}"${noteAttr}`;
      if (!kids.length) {
        return `${indent}<outline ${attrs} />\n`;
      }
      return `${indent}<outline ${attrs}>\n${kids.map((k) => buildNode(k, indent + "  ")).join("")}${indent}</outline>\n`;
    };
    const roots = childrenMap.get(null) || [];
    return [
      `<?xml version="1.0" encoding="UTF-8"?>`,
      `<opml version="2.0">`,
      `  <head>`,
      `    <title>${escapeXml(proj.title)}</title>`,
      `    <dateCreated>${escapeXml(proj.createdAt || new Date().toISOString())}</dateCreated>`,
      `  </head>`,
      `  <body>`,
      roots.map((r) => buildNode(r, "    ")).join(""),
      `  </body>`,
      `</opml>`,
    ].join("\n");
  }

  function buildShootingReport(proj, elapsedSec) {
    const byStatus = { spoken: [], todo: [], skip: [] };
    const seenBlockIds = new Set();
    const segById = new Map((proj.transcriptSegments || []).map((s) => [s.id, s]));
    const nodeById = new Map((proj.mindNodes || []).map((n) => [n.id, n]));

    // 台本項目・ノードごとの最初のリンク発話時刻を算出（P2-12）
    const firstTimeByBlock = new Map();
    const firstTimeByNode = new Map();
    for (const lk of proj.highlightLinks || []) {
      const seg = lk.transcriptSegmentId ? segById.get(lk.transcriptSegmentId) : null;
      if (!seg) continue;
      const tVal = typeof seg.t === "number" && Number.isFinite(seg.t) ? seg.t : parseLabelSeconds(seg.timestampLabel, null);
      if (tVal === null) continue;
      if (lk.scriptBlockId && (!firstTimeByBlock.has(lk.scriptBlockId) || tVal < firstTimeByBlock.get(lk.scriptBlockId))) {
        firstTimeByBlock.set(lk.scriptBlockId, tVal);
      }
      if (lk.mindNodeId && (!firstTimeByNode.has(lk.mindNodeId) || tVal < firstTimeByNode.get(lk.mindNodeId))) {
        firstTimeByNode.set(lk.mindNodeId, tVal);
      }
    }

    // 原文ブロックノードを該当台本項目または親ノードの引用へ分離（P2-3）
    const rawQuotesByBlock = new Map();
    const rawQuotesByNode = new Map();
    const unattachedRawQuotes = [];
    for (const n of proj.mindNodes || []) {
      if ((n.parentId === null && !n.isFloating) || !n.isRawBlock) continue;
      const txt = String(n.rawQuote || n.label || "").replace(/\r?\n/g, " ").trim();
      if (!txt) continue;
      const t = firstTimeByNode.get(n.id);
      const quoteEntry = { text: txt, timeSec: t ?? null };
      if (n.contextBlockId) {
        if (!rawQuotesByBlock.has(n.contextBlockId)) rawQuotesByBlock.set(n.contextBlockId, []);
        rawQuotesByBlock.get(n.contextBlockId).push(quoteEntry);
      } else if (n.parentId && nodeById.has(n.parentId) && nodeById.get(n.parentId).parentId !== null) {
        const parentNode = nodeById.get(n.parentId);
        if (parentNode.scriptBlockId) {
          if (!rawQuotesByBlock.has(parentNode.scriptBlockId)) rawQuotesByBlock.set(parentNode.scriptBlockId, []);
          rawQuotesByBlock.get(parentNode.scriptBlockId).push(quoteEntry);
        } else {
          if (!rawQuotesByNode.has(parentNode.id)) rawQuotesByNode.set(parentNode.id, []);
          rawQuotesByNode.get(parentNode.id).push(quoteEntry);
        }
      } else {
        unattachedRawQuotes.push(quoteEntry);
      }
    }

    for (const b of proj.scriptBlocks || []) {
      seenBlockIds.add(b.id);
      const matchedNode = (proj.mindNodes || []).find((n) => n.scriptBlockId === b.id);
      const timeSec = firstTimeByBlock.get(b.id) ?? (matchedNode ? firstTimeByNode.get(matchedNode.id) : null) ?? null;
      const rawQuotes = rawQuotesByBlock.get(b.id) || [];
      (byStatus[b.status] || byStatus.todo).push({
        title: b.heading,
        note: b.content !== b.heading ? b.content : "",
        timeSec,
        quotes: rawQuotes,
      });
    }
    for (const n of proj.mindNodes || []) {
      if (n.parentId === null && !n.isFloating) continue;
      if (n.scriptBlockId && seenBlockIds.has(n.scriptBlockId)) continue;
      // 原文ブロック（isRawBlock）は引用として分離済み（「まだ」に戻した物は一覧に出す）
      if (n.isRawBlock && n.status === "spoken") continue;
      const noteText = n.rawQuote && n.rawQuote !== n.label ? n.rawQuote : "";
      (byStatus[n.status] || byStatus.todo).push({
        title: n.label,
        note: noteText,
        timeSec: firstTimeByNode.get(n.id) ?? null,
        quotes: rawQuotesByNode.get(n.id) || [],
      });
    }

    const fmtList = (arr) =>
      arr.length === 0
        ? "- （なし）"
        : arr.map((it) => {
            const timePrefix = it.timeSec != null ? `\`${formatElapsedSec(it.timeSec)}\` ` : "";
            const head = it.note
              ? `- ${timePrefix}**${it.title}** — ${it.note.replace(/\r?\n/g, " ")}`
              : `- ${timePrefix}**${it.title}**`;
            if (!it.quotes || !it.quotes.length) return head;
            const quoteLines = it.quotes.map((q) => {
              const qt = q.timeSec != null ? `[${formatElapsedSec(q.timeSec)}] ` : "";
              return `  > ${qt}${q.text}`;
            });
            return [head, ...quoteLines].join("\n");
          }).join("\n");

    const markers = proj.markers || [];
    const markerLines = markers.length === 0
      ? "- （なし）"
      : markers.map((m) => {
          const seg = m.segmentId ? segById.get(m.segmentId) : null;
          const excerpt = seg && seg.text ? ` — 「${String(seg.text).replace(/\r?\n/g, " ").slice(0, 48)}${seg.text.length > 48 ? "…" : ""}」` : "";
          return `- \`${formatElapsedSec(m.t)}\` ${m.label || "マーカー"}${excerpt}`;
        }).join("\n");

    const sections = [
      `# 撮影進行レポート：${proj.title}`,
      "",
      `- 出力日時：${new Date().toLocaleString("ja-JP")}`,
      `- 収録経過時間：${formatElapsedSec(elapsedSec)}`,
      `- 集計：済 ${byStatus.spoken.length}件 ／ まだ ${byStatus.todo.length}件`,
      "",
      "## 済",
      fmtList(byStatus.spoken),
      "",
      "## まだ",
      fmtList(byStatus.todo),
      "",
      // 前の版で「話さない」にした項目があるときだけ出す
      ...(byStatus.skip.length ? ["## 数えない項目", fmtList(byStatus.skip), ""] : []),
    ];
    if (unattachedRawQuotes.length > 0) {
      sections.push("## 抜粋した発話メモ");
      for (const q of unattachedRawQuotes) {
        const qt = q.timeSec != null ? `\`${formatElapsedSec(q.timeSec)}\` ` : "";
        sections.push(`- ${qt}> ${q.text}`);
      }
      sections.push("");
    }
    sections.push("## 収録マーカー一覧", markerLines, "");
    return sections.join("\n");
  }

  function buildTranscriptText(proj, { useRawText = false } = {}) {
    const lines = [`# ${proj.title} — 文字起こし`, ""];
    for (const seg of proj.transcriptSegments || []) {
      const body = useRawText && seg.rawText ? seg.rawText : seg.text;
      lines.push(`[${seg.timestampLabel || "00:00"}] ${seg.speaker || "話者"}: ${body}`);
    }
    if ((proj.markers || []).length > 0) {
      lines.push("", "--- 収録マーカー ---");
      for (const m of proj.markers) {
        lines.push(`[${formatElapsedSec(m.t)}] ${m.label || "マーカー"}`);
      }
    }
    return lines.join("\n") + "\n";
  }

  function buildSrtText(proj) {
    const segs = (proj.transcriptSegments || []).filter((s) => s && String(s.text || "").trim().length > 0);
    const blocks = [];
    // 各発話の開始時刻を有限・非負で正規化（CQ17）
    const starts = segs.map((seg, i) => {
      const rawT = typeof seg.t === "number" && Number.isFinite(seg.t) && seg.t >= 0
        ? seg.t
        : sanitizeFiniteSec(parseLabelSeconds(seg.timestampLabel, i * 10), i * 10);
      return rawT;
    });
    let prevEnd = 0;
    for (let i = 0; i < segs.length; i++) {
      const seg = segs[i];
      const startSec = Math.max(prevEnd, starts[i]);
      const nextRaw = i + 1 < segs.length ? starts[i + 1] : null;
      let endSec;
      if (nextRaw !== null && nextRaw > startSec) {
        const gap = nextRaw - startSec;
        // 次の cue と絶対に重ならないよう上限化（最低 0.1s、標準 1.5s〜15s）
        const cap = Math.max(startSec + 0.1, nextRaw - (gap > 0.2 ? 0.05 : 0));
        endSec = Math.min(startSec + 15, Math.min(cap, Math.max(startSec + 1.5, cap)));
      } else if (nextRaw !== null) {
        // 同時刻・逆転時刻が連続した場合は短尺 0.5 秒で非重複配置
        endSec = startSec + 0.5;
      } else {
        endSec = startSec + 5;
      }
      prevEnd = endSec;
      blocks.push([
        String(blocks.length + 1),
        `${formatSrtTimestamp(startSec)} --> ${formatSrtTimestamp(endSec)}`,
        String(seg.text).trim(),
        "",
      ].join("\n"));
    }
    return blocks.join("\n");
  }

  function buildMapSvg(proj, measuredSizes, buildEdgePathFn) {
    const visibleIds = new Set();
    const byId = new Map(proj.mindNodes.map((n) => [n.id, n]));
    const isHidden = (node) => {
      let cur = node.parentId ? byId.get(node.parentId) : null;
      const seen = new Set([node.id]);
      while (cur) {
        if (seen.has(cur.id)) break;
        seen.add(cur.id);
        if (cur.collapsed) return true;
        cur = cur.parentId ? byId.get(cur.parentId) : null;
      }
      return false;
    };
    const nodes = proj.mindNodes.filter((n) => !isHidden(n));
    for (const n of nodes) visibleIds.add(n.id);

    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
    for (const n of nodes) {
      const sz = measuredSizes.get(n.id) || { width: 248, height: 64 };
      minX = Math.min(minX, n.x);
      minY = Math.min(minY, n.y);
      maxX = Math.max(maxX, n.x + sz.width);
      maxY = Math.max(maxY, n.y + sz.height);
    }
    if (!Number.isFinite(minX)) { minX = 0; minY = 0; maxX = 800; maxY = 500; }
    const pad = 40;
    const width = Math.max(400, Math.round(maxX - minX + pad * 2));
    const height = Math.max(300, Math.round(maxY - minY + pad * 2));
    const ox = -minX + pad;
    const oy = -minY + pad;

    const edgeParts = [];
    for (const n of nodes) {
      if (!n.parentId || !visibleIds.has(n.parentId)) continue;
      const p = byId.get(n.parentId);
      if (!p) continue;
      const d = buildEdgePathFn(p, n);
      const stroke = "#B8BAC0";
      const dash = n.status === "skip" ? ' stroke-dasharray="4 4"' : "";
      edgeParts.push(`<path d="${d}" fill="none" stroke="${stroke}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"${dash} />`);
    }

    const nodeParts = nodes.map((n) => {
      const sz = measuredSizes.get(n.id) || { width: 248, height: 64 };
      const isRoot = n.parentId === null && !n.isFloating;
      const bg = isRoot ? "#2C2C2E" : "#FFFFFF";
      const border = isRoot ? "#2C2C2E" : n.isFloating ? "#0066D6" : "#D8DADF";
      const fg = isRoot ? "#FFFFFF" : n.status === "skip" ? "#63646C" : "#1D1D1F";
      return `
        <g transform="translate(${n.x}, ${n.y})">
          <rect width="${sz.width}" height="${sz.height}" rx="${isRoot ? 8 : 7}" fill="${bg}" stroke="${border}" stroke-width="1" />
          <foreignObject x="10" y="8" width="${Math.max(40, sz.width - 20)}" height="${Math.max(24, sz.height - 16)}">
            <div xmlns="http://www.w3.org/1999/xhtml" style="font-family:-apple-system,'Hiragino Sans',sans-serif;font-size:13px;font-weight:600;line-height:1.4;color:${fg};word-break:break-word;">${escapeXml(n.label)}</div>
          </foreignObject>
        </g>`;
    });

    return [
      `<?xml version="1.0" encoding="UTF-8"?>`,
      `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}">`,
      `  <rect width="100%" height="100%" fill="#F5F5F7" />`,
      `  <g transform="translate(${ox}, ${oy})">`,
      `    ${edgeParts.join("\n    ")}`,
      `    ${nodeParts.join("\n    ")}`,
      `  </g>`,
      `</svg>`,
    ].join("\n");
  }

  window.ScriptMapExporters = {
    parseXMindBuffer,
    buildXMindBytes,
    buildMarkdownOutline,
    buildOpmlXml,
    buildShootingReport,
    buildTranscriptText,
    buildSrtText,
    buildMapSvg,
  };
})();
