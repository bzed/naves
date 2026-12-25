// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later
"use strict";
const by = (id) => document.getElementById(id);
const figures = [...document.querySelectorAll("figure")];
const paths = [...document.querySelectorAll("#excluded li")];
// the sections with models or excluded paths, and their lines in the list of categories
const sections = [...document.querySelectorAll("section:not(#warnings)")].map((section) => {
  const link = document.querySelector(`nav a[href="#${section.id}"]`);
  return { section, link, href: link.getAttribute("href"), number: link.parentElement.querySelector("b") };
});

function filter() {
  const words = by("find").value.toLowerCase().replaceAll("/", "\\").split(/\s+/);
  const show = by("show").value;
  const wanted = {
    in: (d) => d.in === "1", out: (d) => d.in === "0",
    tag: (d) => d.tag === "1", rule: (d) => d.tag === "0",
    apart: (d) => d.apart === "1", floor: (d) => d.floor === "1",
  }[show] ?? (() => true);
  const found = (text) => words.every((w) => text.includes(w));
  for (const f of figures) f.hidden = !(wanted(f.dataset) && found(f.dataset.text));
  // of an excluded model only the path and its tag are known
  for (const p of paths) p.hidden = !(["", "tag"].includes(show) && found(p.textContent));
  for (const { section, link, href, number } of sections) {
    const some = section.querySelectorAll("figure:not([hidden]), .paths li:not([hidden])").length;
    section.hidden = some === 0;
    number.textContent = some;
    // without a target it is no link
    if (some) link.setAttribute("href", href);
    else link.removeAttribute("href");
  }
  const count = figures.filter((f) => !f.hidden).length;
  const out = paths.filter((p) => !p.hidden).length;
  by("count").textContent = (count === 1 ? "1 model" : `${count} models`) + (out ? `, ${out} excluded` : "");
  by("none").hidden = count + out > 0;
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
