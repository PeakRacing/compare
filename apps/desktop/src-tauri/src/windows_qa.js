// Installed only in the disposable Windows QA profile, before the app mounts.
(() => {
  if (location.hostname !== "tauri.localhost") return;
  localStorage.setItem("ccmp.locale", "en");
  localStorage.setItem("ccmp.viewOptions", JSON.stringify({
    wrap: false, lineNumbers: true, activeLine: false, whitespace: false,
    fontSize: 13, tabSize: 4, theme: "light",
  }));
  localStorage.setItem("ccmp.compareOptions", JSON.stringify({ ignoreBlank: false, textFilters: "" }));

  const frame = () => new Promise(requestAnimationFrame);
  const report = (phase, data) => window.__TAURI_INTERNALS__
    .invoke("background_qa_frame", { phase, data });
  const viewport = () => ({ viewport: [innerWidth, innerHeight], scale: devicePixelRatio });
  const stats = () => document.querySelector(".session-stats")?.textContent
    .match(/\+(\d+)\s+[−-](\d+)\s+·\s+(\d+) ms/);
  const measureInteractions = window.__CCMP_QA_INTERACTIONS__ === true;
  const views = new Map();
  if (measureInteractions) {
    window.addEventListener("ccmp:qa-editor", ({ detail }) => {
      if (detail.view) views.set(detail.side, detail);
      else views.delete(detail.side);
    });
  }

  async function painted(check, label) {
    const deadline = performance.now() + 3000;
    while (performance.now() < deadline) {
      await frame();
      if (!check()) continue;
      // The next animation callback follows a paint with this state.
      await frame();
      if (check()) return performance.now();
    }
    throw new Error(label + " timed out before the matching frame");
  }

  function linePainted(view, text, changed) {
    const row = [...view.contentDOM.querySelectorAll(".cm-line")]
      .find((line) => line.textContent === text);
    return row && row.matches(".ccmp-line-mod, .ccmp-line-ins, .ccmp-line-del") === changed;
  }

  async function exercise() {
    const first = views.get("left");
    const second = views.get("right");
    if (!first || !second || first.view.state.doc.length !== 3_200_000 ||
        second.view.state.doc.length !== 3_207_210) {
      throw new Error("interaction QA requires the fixed 100,000-line pair");
    }
    const sides = [first.view, second.view];
    const [left, right] = sides;
    const original = sides.map((view) => view.state.doc);
    const initialVersions = [first.version, second.version];
    const { from, text } = original[0].line(2);
    if (original[1].line(2).text !== text || left.scrollDOM.scrollTop > left.defaultLineHeight) {
      throw new Error("the edit row must be visible and initially equal");
    }
    const edits = [];
    for (let step = 1; step <= 20; step++) {
      const insert = step % 2 === 1;
      const versions = [initialVersions[0] + step, initialVersions[1]];
      const expected = versions.join(",");
      const lines = 1030 + Number(insert);
      const started = performance.now();
      left.dispatch({
        changes: { from, to: from + Number(!insert), insert: insert ? "!" : "" },
        userEvent: insert ? "input.type" : "delete.backward",
      });
      const ended = await painted(() => {
        const match = stats();
        return document.documentElement.dataset.qaPairVersions === expected
          && Number(match?.[1]) === lines && Number(match?.[2]) === lines
          && linePainted(left, (insert ? "!" : "") + text, insert)
          && linePainted(right, text, insert);
      }, "edit " + step);
      edits.push({
        to_paint_ms: ended - started, compare_ms: Number(stats()[3]),
        versions, changed_lines: lines,
      });
    }
    const restored = sides.every((view, index) => view.state.doc.eq(original[index]));
    if (!restored) throw new Error("alternating edits did not restore the original text");

    const scrolls = [];
    const handler = [];
    const timing = new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) {
        if (entry.name === "ccmp:scroll-sync") handler.push(entry.duration);
      }
    });
    timing.observe({ type: "measure" });
    document.documentElement.dataset.qaTiming = "1";
    const rows = () => sides.map((view) => view.scrollDOM.scrollTop / view.defaultLineHeight);
    try {
      for (let step = 1; step <= 70; step++) {
        const before = rows();
        const entry = handler.length;
        const started = performance.now();
        left.scrollDOM.scrollTop += left.defaultLineHeight * 4;
        const ended = await painted(
          () => handler.length > entry && rows().every((row, i) => Math.abs(row - before[i] - 4) <= 0.15),
          "scroll " + step,
        );
        if (handler.length !== entry + 1) throw new Error("multiple handlers for scroll " + step);
        scrolls.push({ handler_ms: handler[entry], to_paint_ms: ended - started, rows: rows() });
      }
    } finally {
      timing.disconnect();
      delete document.documentElement.dataset.qaTiming;
    }
    await report("interactions", { initial_versions: initialVersions, text_restored: restored, edits, scrolls });
  }

  async function observe() {
    while (!document.head) await frame();
    const style = document.createElement("style");
    style.textContent = ".cm-scroller { font-family: Consolas !important; }";
    document.head.append(style);
    while (!document.querySelector(".start-surface")) await frame();
    await frame();
    await frame();
    await report("home", viewport());

    while (true) {
      await frame();
      const titles = [...document.querySelectorAll(".pane-title")].map((node) => node.textContent.trim());
      const editors = [...document.querySelectorAll(".cm-content")];
      const match = stats();
      if (titles.length !== 2 || editors.length !== 2 || !match) continue;
      const widths = editors.map((node) => node.getBoundingClientRect().width);
      if (widths.some((width) => width <= 0)) continue;
      await frame();
      await frame();
      const fonts = [...document.querySelectorAll(".cm-scroller")]
        .map((node) => [getComputedStyle(node).fontFamily, getComputedStyle(node).fontSize]);
      await report("pair", {
        ...viewport(), titles, widths, fonts, added: Number(match[1]),
        removed: Number(match[2]), compare_ms: Number(match[3]),
        first_lines: editors.map((node) => node.querySelector(".cm-line")?.textContent?.slice(0, 128) ?? ""),
      });
      if (measureInteractions) await exercise();
      return;
    }
  }

  void observe().catch((error) => report("error", { message: String(error) }));
})();
