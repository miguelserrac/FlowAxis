// A chart on the screen as a standalone picture: its styles are written in the
// elements, always with the colours of the light theme, to use it in a document.

const PROPERTIES = [
  "fill",
  "fill-opacity",
  "stroke",
  "stroke-width",
  "stroke-opacity",
  "stroke-dasharray",
  "stroke-linecap",
  "stroke-linejoin",
  "opacity",
  "font-size",
  "font-weight",
  "text-anchor",
  "dominant-baseline",
];
const FONT = "Inter, 'Segoe UI', system-ui, sans-serif";
const PAD = 16;
const LINE = 16;

/** Mixed colours are computed as `color(srgb …)`, which few programs read. */
export function plainColor(value: string): string {
  return value.replace(/color\(srgb ([\d.e+-]+) ([\d.e+-]+) ([\d.e+-]+)(?: \/ ([\d.e+-]+))?\)/g, (_, r: string, g: string, b: string, a?: string) => {
    const byte = (v: string) => Math.round(Math.min(1, Math.max(0, Number(v))) * 255);
    const rgb = `${byte(r)}, ${byte(g)}, ${byte(b)}`;
    return a === undefined ? `rgb(${rgb})` : `rgba(${rgb}, ${a})`;
  });
}

function inline(from: Element, to: Element) {
  const style = getComputedStyle(from);
  for (const p of PROPERTIES) {
    const v = style.getPropertyValue(p);
    if (v) to.setAttribute(p, plainColor(v));
  }
  to.removeAttribute("style");
  to.removeAttribute("class");
  for (let i = 0; i < from.children.length; i++) inline(from.children[i], to.children[i]);
}

const NS = "http://www.w3.org/2000/svg";
function add(parent: Element, tag: string, attributes: Record<string, string | number>, text?: string) {
  const el = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attributes)) el.setAttribute(k, String(v));
  if (text) el.textContent = text;
  parent.append(el);
  return el;
}
/** Splits a text into lines of about `width` pixels. */
function wrap(text: string, width: number, size: number): string[] {
  const most = Math.max(12, Math.floor(width / (size * 0.52)));
  const lines: string[] = [];
  for (const word of text.split(/\s+/).filter(Boolean)) {
    const last = lines.at(-1);
    if (last !== undefined && last.length + word.length < most) lines[lines.length - 1] = `${last} ${word}`;
    else lines.push(word);
  }
  return lines;
}

/** Picture of a card with its title, legend and drawings; null without them. */
export function chartPicture(card: HTMLElement): string | null {
  const drawings = [...card.querySelectorAll<SVGSVGElement>("svg")].filter((s) => !s.matches(".icon") && !s.closest(".card-actions, .icon"));
  if (!drawings.length) return null;
  const root = document.documentElement;
  const theme = root.dataset.theme;
  // Nothing is painted in between: the screen never changes.
  root.classList.add("still");
  root.dataset.theme = "light";
  try {
    const boxes = drawings.map((s) => ({ w: s.clientWidth || Number(s.getAttribute("width")) || 1, h: s.clientHeight || Number(s.getAttribute("height")) || 1 }));
    const width = Math.max(320, ...boxes.map((b) => b.w)) + PAD * 2;
    const out = document.createElementNS(NS, "svg");
    out.setAttribute("xmlns", NS);
    out.setAttribute("font-family", FONT);
    const ink = (name: string) => plainColor(getComputedStyle(root).getPropertyValue(name).trim()) || "#333";
    const back = add(out, "rect", { x: 0, y: 0, fill: "#ffffff" });
    let y = PAD;
    const write = (text: string, size: number, fill: string, weight = 400) => {
      for (const line of wrap(text, width - PAD * 2, size)) {
        y += LINE;
        add(out, "text", { x: PAD, y: y - 4, "font-size": size, "font-weight": weight, fill }, line);
      }
    };
    write(card.querySelector("h3")?.textContent ?? "", 13, ink("--text"), 600);
    write(card.querySelector("header p")?.textContent ?? "", 11, ink("--text-3"));
    y += 6;
    let x = PAD;
    const keys = [...card.querySelectorAll<HTMLElement>(".legend > span")];
    for (const k of keys) {
      const label = k.textContent ?? "";
      const w = 16 + label.length * 6.2 + 14;
      if (x > PAD && x + w > width - PAD) {
        x = PAD;
        y += LINE;
      }
      const mark = k.querySelector("i");
      const line = mark?.matches(".line");
      add(out, "rect", { x, y: line ? y + 6 : y + 3, width: 11, height: line ? 3 : 9, rx: 1.5, fill: mark ? plainColor(getComputedStyle(mark).backgroundColor) : ink("--text-3") });
      add(out, "text", { x: x + 16, y: y + 11, "font-size": 11, fill: ink("--text-2") }, label);
      x += w;
    }
    if (keys.length) y += LINE + 6;
    drawings.forEach((s, i) => {
      const copy = s.cloneNode(true) as SVGSVGElement;
      inline(s, copy);
      copy.querySelectorAll('[fill="none"][stroke="none"], [visibility="hidden"]').forEach((e) => !e.children.length && e.remove());
      for (const [k, v] of Object.entries({ x: PAD, y, width: boxes[i].w, height: boxes[i].h })) copy.setAttribute(k, String(v));
      copy.removeAttribute("tabindex");
      out.append(copy);
      y += boxes[i].h + 8;
    });
    const height = Math.ceil(y + PAD - 8);
    for (const el of [out, back]) {
      el.setAttribute("width", String(Math.ceil(width)));
      el.setAttribute("height", String(height));
    }
    out.setAttribute("viewBox", `0 0 ${Math.ceil(width)} ${height}`);
    return new XMLSerializer().serializeToString(out);
  } finally {
    if (theme === undefined) delete root.dataset.theme;
    else root.dataset.theme = theme;
    // The colours settle before animations are allowed again.
    void getComputedStyle(root).color;
    for (const s of drawings) void getComputedStyle(s).fill;
    root.classList.remove("still");
  }
}
