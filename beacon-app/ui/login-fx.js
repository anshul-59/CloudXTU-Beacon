/* Login background: a grid of dots that drift away from the pointer.
   Plain canvas, no libraries. Runs only while the login screen is visible. */
   (function () {
    "use strict";
    const reduce = matchMedia("(prefers-reduced-motion: reduce)").matches;
    let mx = -9999, my = -9999, running = false;
    const layers = [];
  
    function layer(id, rgb, baseAlpha) {
      const c = document.getElementById(id);
      if (!c) return;
      const ctx = c.getContext("2d"), host = c.parentElement;
      const S = 26, BR = 1, RANGE = 110, PUSH = 9, MAXR = 3, MAXA = 0.4, GLOW = 13, EASE = 0.08;
      let w = 0, h = 0, dots = [];
  
      function build() {
        w = c.width = host.offsetWidth; h = c.height = host.offsetHeight;
        dots = [];
        const cols = Math.ceil(w / S) + 1, rows = Math.ceil(h / S) + 1;
        const ox = (w - (cols - 1) * S) / 2, oy = (h - (rows - 1) * S) / 2;
        for (let r = 0; r < rows; r++) for (let q = 0; q < cols; q++) {
          dots.push({ hx: ox + q * S, hy: oy + r * S, x: ox + q * S, y: oy + r * S, r: BR, a: baseAlpha });
        }
      }
      function draw() {
        ctx.clearRect(0, 0, w, h);
        const box = host.getBoundingClientRect(), px = mx - box.left, py = my - box.top;
        for (const d of dots) {
          const dx = px - d.hx, dy = py - d.hy, dist = Math.hypot(dx, dy);
          let tx = d.hx, ty = d.hy, tr = BR, ta = baseAlpha;
          if (!reduce && dist < RANGE) {
            const t = 1 - dist / RANGE, e = t * t;
            if (dist > 1) { tx = d.hx - (dx / dist) * PUSH * e; ty = d.hy - (dy / dist) * PUSH * e; }
            tr = BR + (MAXR - BR) * e; ta = baseAlpha + (MAXA - baseAlpha) * e;
          }
          d.x += (tx - d.x) * EASE; d.y += (ty - d.y) * EASE;
          d.r += (tr - d.r) * EASE; d.a += (ta - d.a) * EASE;
          if (d.a > baseAlpha + 0.02) {
            const gr = GLOW * (d.a / MAXA), g = ctx.createRadialGradient(d.x, d.y, 0, d.x, d.y, gr);
            g.addColorStop(0, `rgba(${rgb},${(d.a * 0.5).toFixed(3)})`);
            g.addColorStop(1, `rgba(${rgb},0)`);
            ctx.fillStyle = g; ctx.beginPath(); ctx.arc(d.x, d.y, gr, 0, 6.2832); ctx.fill();
          }
          ctx.fillStyle = `rgba(${rgb},${d.a.toFixed(3)})`;
          ctx.beginPath(); ctx.arc(d.x, d.y, d.r, 0, 6.2832); ctx.fill();
        }
      }
      layers.push({ build, draw });
    }
  
    function frame() {
      if (!running) return;
      for (const l of layers) l.draw();
      requestAnimationFrame(frame);
    }
    function resize() { for (const l of layers) l.build(); if (running && reduce) for (const l of layers) l.draw(); }
  
    addEventListener("pointermove", (e) => { mx = e.clientX; my = e.clientY; });
    document.addEventListener("pointerleave", () => { mx = my = -9999; });
    addEventListener("resize", resize);
  
    layer("dotsL", "255,138,61", 0.09);
    layer("dotsR", "128,134,150", 0.14);
  
    window.loginFx = {
      start() {
        if (running) return;
        running = true; resize();
        if (!reduce) requestAnimationFrame(frame);
      },
      stop() { running = false; },
    };
  })();