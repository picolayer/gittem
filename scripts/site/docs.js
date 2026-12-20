// gittem.com/docs: search, copy buttons, and the heading you're reading in "On this page".
(() => {
  // Copy buttons on code blocks.
  for (const block of document.querySelectorAll(".code:not(.diagram)")) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "copy";
    b.textContent = "Copy";
    b.addEventListener("click", async () => {
      // With "$" prompts, copy the commands and not their output.
      const code = block.querySelector("code");
      const text = code.querySelector(".prompt")
        ? code.textContent.split("\n").filter((l) => l.startsWith("$ ")).map((l) => l.slice(2)).join("\n")
        : code.textContent;
      await navigator.clipboard.writeText(text);
      b.textContent = "Copied";
      setTimeout(() => (b.textContent = "Copy"), 1200);
    });
    block.append(b);
  }

  // "Copy for an agent": the page's Markdown, with its URL.
  for (const b of document.querySelectorAll(".copy-page")) {
    b.addEventListener("click", async () => {
      const text = await (await fetch(b.dataset.src)).text();
      await navigator.clipboard.writeText(`<!-- ${location.origin}${b.dataset.src} -->\n\n${text}`);
      const was = b.textContent;
      b.textContent = "Copied";
      setTimeout(() => (b.textContent = was), 1200);
    });
  }

  // On narrow screens the menu starts closed.
  const menu = document.querySelector(".menu");
  if (menu && matchMedia("(max-width: 820px)").matches) menu.open = false;

  // Keep the current page visible in the sidebar.
  document.querySelector(".side a[aria-current]")?.scrollIntoView({ block: "center" });

  // "On this page" marks the last heading above the reading position.
  const links = new Map([...document.querySelectorAll(".toc a")].map((a) => [a.hash.slice(1), a]));
  const heads = [...links.keys()].map((id) => document.getElementById(id)).filter(Boolean);
  let queued = false;
  const mark = () => {
    queued = false;
    let top = null;
    for (const h of heads) if (h.getBoundingClientRect().top < 120) top = h;
    for (const [id, a] of links) a.classList.toggle("on", top !== null && id === top.id);
  };
  if (heads.length) {
    addEventListener("scroll", () => queued || ((queued = true), requestAnimationFrame(mark)), { passive: true });
    mark();
  }

  // Search over page titles, headings and descriptions.
  const q = document.getElementById("q");
  const list = document.getElementById("results");
  if (!q || !list) return;
  let index = null;
  let picked = -1;
  const load = async () => (index ??= await (await fetch("/docs/search.json")).json());
  const words = (s) => s.toLowerCase().split(/[^\p{L}\p{N}_]+/u).filter(Boolean);
  const score = (text, terms, weight) => {
    const t = text.toLowerCase();
    let n = 0;
    for (const w of terms) if (t.includes(w)) n += weight * (t.startsWith(w) || t.includes(" " + w) ? 2 : 1);
    return n;
  };
  const search = (terms) => {
    const hits = [];
    for (const p of index) {
      const base = score(p.t, terms, 6) + score(p.d, terms, 1);
      hits.push({ title: p.t, url: p.u, where: p.s, s: base + (terms.every((w) => (p.t + " " + p.d).toLowerCase().includes(w)) ? 4 : 0) });
      for (const [h, id] of p.h) {
        const s = score(h, terms, 4) + (terms.every((w) => h.toLowerCase().includes(w)) ? 6 : 0);
        if (s) hits.push({ title: h, url: p.u + "#" + id, where: p.t, s });
      }
    }
    return hits.filter((h) => h.s > 0).sort((a, b) => b.s - a.s).slice(0, 12);
  };
  const esc = (s) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  const show = (hits) => {
    picked = -1;
    list.hidden = false;
    list.innerHTML = hits.length
      ? hits.map((h) => `<li role="option"><a href="${h.url}"><b>${esc(h.title)}</b><span>${esc(h.where)}</span></a></li>`).join("")
      : '<li class="none">Nothing found</li>';
  };
  const pick = (i) => {
    const items = [...list.querySelectorAll("li[role=option]")];
    if (!items.length) return;
    picked = (i + items.length) % items.length;
    items.forEach((li, j) => li.setAttribute("aria-selected", String(j === picked)));
    items[picked].scrollIntoView({ block: "nearest" });
  };
  q.addEventListener("focus", load);
  q.addEventListener("input", async () => {
    const terms = words(q.value);
    if (!terms.length) return void (list.hidden = true);
    await load();
    show(search(terms));
  });
  q.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown") pick(picked + 1), e.preventDefault();
    else if (e.key === "ArrowUp") pick(picked - 1), e.preventDefault();
    else if (e.key === "Enter") {
      const a = list.querySelectorAll("li[role=option] a")[Math.max(picked, 0)];
      if (a) location.href = a.href;
    } else if (e.key === "Escape") (list.hidden = true), q.blur();
  });
  document.addEventListener("click", (e) => {
    if (!e.target.closest(".search")) list.hidden = true;
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "/" && document.activeElement !== q && !/input|textarea/i.test(document.activeElement.tagName)) {
      e.preventDefault();
      q.focus();
    }
  });
})();
