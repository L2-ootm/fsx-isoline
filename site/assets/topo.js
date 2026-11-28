// FSX terrain: contour lines over a seeded fBm heightfield (marching squares), drawn on a canvas.
// Resting lines are faint gray; near the pointer they bulge slightly and glow in the context color.
// The field is decoration only: it carries no data, sits behind content and is masked under text by the caller.
// Usage: FsxTopo(canvas, {seed, cell, levels, freq, rest, glow, interactive})
(function (g) {
  "use strict";
  function rng(seed) {
    let s = seed >>> 0;
    return () => ((s = (s * 1664525 + 1013904223) >>> 0) / 4294967296);
  }
  function noise2(seed) {
    const r = rng(seed), P = new Uint8Array(512), p = [...Array(256).keys()];
    for (let i = 255; i > 0; i--) { const j = Math.floor(r() * (i + 1)); [p[i], p[j]] = [p[j], p[i]]; }
    for (let i = 0; i < 512; i++) P[i] = p[i & 255];
    const V = Array.from({ length: 256 }, r);
    const fade = (t) => t * t * (3 - 2 * t);
    return (x, y) => {
      const xi = Math.floor(x), yi = Math.floor(y), xf = x - xi, yf = y - yi;
      const a = V[P[(xi & 255) + P[yi & 255]]], b = V[P[((xi + 1) & 255) + P[yi & 255]]];
      const c = V[P[(xi & 255) + P[(yi + 1) & 255]]], d = V[P[((xi + 1) & 255) + P[(yi + 1) & 255]]];
      const u = fade(xf), v = fade(yf);
      return a + (b - a) * u + (c - a) * v + (a - b - c + d) * u * v;
    };
  }
  function FsxTopo(canvas, o) {
    o = Object.assign({ seed: 7, cell: 8, freq: 0.0055, levels: 11, rest: "rgba(150,165,180,.16)",
      glow: "0,229,255", radius: 220, bulge: 0.08, interactive: true }, o || {});
    const n = noise2(o.seed), ctx = canvas.getContext("2d");
    let W = 0, H = 0, cols = 0, rows = 0, base = null, px = -1e4, py = -1e4, raf = 0;
    const fbm = (x, y) => { let s = 0, a = 0.55, f = 1; for (let k = 0; k < 4; k++) { s += a * n(x * f, y * f); f *= 2.03; a *= 0.5; } return s; };
    function size() {
      const dpr = Math.min(2, g.devicePixelRatio || 1), r = canvas.getBoundingClientRect();
      W = Math.max(1, r.width); H = Math.max(1, r.height);
      canvas.width = Math.round(W * dpr); canvas.height = Math.round(H * dpr);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      cols = Math.ceil(W / o.cell) + 1; rows = Math.ceil(H / o.cell) + 1;
      base = new Float32Array(cols * rows);
      for (let j = 0; j < rows; j++) for (let i = 0; i < cols; i++) base[j * cols + i] = fbm(i * o.cell * o.freq, j * o.cell * o.freq);
      draw();
    }
    function field() {
      if (px < -1e3) return base;
      const f = new Float32Array(base), r2 = o.radius * o.radius;
      for (let j = 0; j < rows; j++) for (let i = 0; i < cols; i++) {
        const dx = i * o.cell - px, dy = j * o.cell - py, d2 = dx * dx + dy * dy;
        if (d2 < r2) f[j * cols + i] += o.bulge * (1 - d2 / r2) ** 2;
      }
      return f;
    }
    function draw() {
      const f = field();
      ctx.clearRect(0, 0, W, H);
      let lo = Infinity, hi = -Infinity;
      for (const v of base) { if (v < lo) lo = v; if (v > hi) hi = v; }
      const c = o.cell;
      for (let k = 1; k <= o.levels; k++) {
        const t = lo + (hi - lo) * (k / (o.levels + 1));
        const segs = [];
        for (let j = 0; j < rows - 1; j++) for (let i = 0; i < cols - 1; i++) {
          const a = f[j * cols + i], b = f[j * cols + i + 1], d = f[(j + 1) * cols + i], e = f[(j + 1) * cols + i + 1];
          const m = (a > t) | ((b > t) << 1) | ((e > t) << 2) | ((d > t) << 3);
          if (m === 0 || m === 15) continue;
          const x = i * c, y = j * c;
          const T = [x + c * (t - a) / (b - a), y], R = [x + c, y + c * (t - b) / (e - b)];
          const B = [x + c * (t - d) / (e - d), y + c], L = [x, y + c * (t - a) / (d - a)];
          const tab = { 1: [L, T], 2: [T, R], 3: [L, R], 4: [R, B], 5: [L, T, R, B], 6: [T, B], 7: [L, B], 8: [B, L], 9: [B, T], 10: [T, R, B, L], 11: [B, R], 12: [R, L], 13: [R, T], 14: [T, L] }[m];
          for (let s = 0; s < tab.length; s += 2) segs.push(tab[s], tab[s + 1]);
        }
        ctx.lineWidth = 1;
        ctx.strokeStyle = o.rest;
        ctx.beginPath();
        for (let s = 0; s < segs.length; s += 2) { ctx.moveTo(segs[s][0], segs[s][1]); ctx.lineTo(segs[s + 1][0], segs[s + 1][1]); }
        ctx.stroke();
        if (px > -1e3) {
          const grad = ctx.createRadialGradient(px, py, 0, px, py, o.radius);
          grad.addColorStop(0, `rgba(${o.glow},.55)`); grad.addColorStop(1, `rgba(${o.glow},0)`);
          ctx.strokeStyle = grad; ctx.lineWidth = 1.2; ctx.stroke();
        }
      }
    }
    function at(x, y) { px = x; py = y; if (!raf) raf = requestAnimationFrame(() => { raf = 0; draw(); }); }
    if (o.interactive && !(g.matchMedia && g.matchMedia("(prefers-reduced-motion: reduce)").matches)) {
      g.addEventListener("pointermove", (ev) => { const r = canvas.getBoundingClientRect(); at(ev.clientX - r.left, ev.clientY - r.top); }, { passive: true });
      g.addEventListener("pointerleave", () => at(-1e4, -1e4));
    }
    g.addEventListener("resize", size);
    size();
    return { redraw: draw, glowAt: at };
  }
  g.FsxTopo = FsxTopo;
})(window);
