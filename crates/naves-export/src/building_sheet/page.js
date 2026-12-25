// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later
"use strict";
const by = (id) => document.getElementById(id);
const figures = [...document.querySelectorAll("figure")];
const sections = [...document.querySelectorAll("section")].filter((s) => s.querySelector("figure"));

function filter() {
  const words = by("find").value.toLowerCase().replaceAll("/", "\\").split(/\s+/);
  const show = by("show").value;
  const wanted = {
    in: (d) => d.in === "1", out: (d) => d.in === "0",
    tag: (d) => d.tag === "1", rule: (d) => d.tag === "0",
    apart: (d) => d.apart === "1",
  }[show] ?? (() => true);
  let count = 0;
  for (const f of figures) {
    f.hidden = !(wanted(f.dataset) && words.every((w) => f.dataset.text.includes(w)));
    count += f.hidden ? 0 : 1;
  }
  for (const s of sections) s.hidden = !s.querySelector("figure:not([hidden])");
  by("count").textContent = count === 1 ? "1 model" : `${count} models`;
  by("none").hidden = count > 0;
}
by("find").addEventListener("input", filter);
by("show").addEventListener("input", filter);
const scale = () => document.documentElement.style.setProperty("--m", by("scale").value);
by("scale").addEventListener("input", scale);
// a reload keeps what was chosen
scale();
filter();

document.addEventListener("pointermove", (event) => {
  const svg = event.target.closest?.("figure svg");
  if (!svg) {
    by("place").textContent = "";
    return;
  }
  const at = new DOMPoint(event.clientX, event.clientY).matrixTransform(svg.getScreenCTM().inverse());
  by("place").textContent = `x ${(at.x / 100).toFixed(2)}, z ${(-at.y / 100).toFixed(2)}`;
});

document.addEventListener("click", async (event) => {
  const code = event.target.closest?.("code[title]");
  if (!code) return;
  getSelection().selectAllChildren(code);
  try {
    await navigator.clipboard.writeText(code.textContent);
    code.classList.add("copied");
    setTimeout(() => code.classList.remove("copied"), 900);
  } catch {
    // no clipboard here: the path stays selected, Ctrl+C copies it
  }
});
