/* Lumina shared snow engine: falling snow, snow cap on the search bar, a snowman that grows
   while the snow is left alone (start page), and sweeping the snow away with the mouse.
   Used by home.html (interactive) and ui.html (overlay while a menu/panel is open). */
(function () {
  var TAU = Math.PI * 2;
  function LuminaSnow(cv, opts) {
    opts = opts || {};
    var cx = cv.getContext('2d');
    var interactive = !!opts.interactive;
    var barSel = opts.bar || null;
    var clipTopFn = opts.clipTop || null;
    var clipLeftFn = opts.clipLeft || null;

    var on = false, raf = 0, flakes = [], pile = null, barR = null;
    var W = 0, H = 0, dpr = 1, lastT = 0;
    var sm = 0;             // snowman growth 0..1
    var lastErase = 0;      // seconds (performance.now()/1000) of the last time snow was swept
    var erasing = false;

    var ERASE_R = 46;       // sweep radius, px
    var SM_DELAY = 25;      // calm seconds before the snowman starts to build up
    var SM_BUILD = 60;      // seconds to grow from nothing to a full snowman
    var SM_H = 78;          // full snowman height, px

    var sec = function () { return performance.now() / 1000; };
    var topY = function () { return clipTopFn ? clipTopFn() : 0; };
    var leftX = function () { return clipLeftFn ? clipLeftFn() : 0; };

    function newFlake(any) {
      var r = 1 + Math.random() * 2.6;
      var t = topY(), l = leftX();
      return {
        x: l + Math.random() * Math.max(1, W - l),
        y: any ? t + Math.random() * Math.max(1, H - t) : t - 12 - Math.random() * 10,
        r: r,
        vy: .35 + r * .28 + Math.random() * .45,
        vx: (Math.random() - .5) * .35,
        ph: Math.random() * 6.28,
        sp: .008 + Math.random() * .022
      };
    }

    function resize() {
      dpr = Math.min(2, window.devicePixelRatio || 1);
      W = window.innerWidth; H = window.innerHeight;
      cv.width = Math.max(1, Math.round(W * dpr));
      cv.height = Math.max(1, Math.round(H * dpr));
      cx.setTransform(dpr, 0, 0, dpr, 0, 0);
      var count = Math.min(220, Math.round(W * H / 15000));
      if (flakes.length > count) flakes.length = count;
      while (flakes.length < count) flakes.push(newFlake(true));
      pile = null;
    }

    function ball(x, y, r, dark) {
      var g = cx.createRadialGradient(x - r * .36, y - r * .42, r * .12, x, y, r);
      if (dark) {
        g.addColorStop(0, 'rgba(255,255,255,1)');
        g.addColorStop(.55, 'rgba(242,248,255,.98)');
        g.addColorStop(1, 'rgba(190,214,246,.96)');
      } else {
        g.addColorStop(0, '#ffffff');
        g.addColorStop(.6, '#f1f6ff');
        g.addColorStop(1, '#c3d4f0');
      }
      cx.fillStyle = g;
      cx.beginPath(); cx.arc(x, y, r, 0, TAU); cx.fill();
      cx.strokeStyle = dark ? 'rgba(120,150,200,.34)' : 'rgba(90,115,165,.42)';
      cx.lineWidth = 1;
      cx.stroke();
    }

    function dot(x, y, r, col) {
      cx.fillStyle = col;
      cx.beginPath(); cx.arc(x, y, r, 0, TAU); cx.fill();
    }

    // Stages: 1 — bottom snowball, 2 — plus the middle one with coal buttons, 3 — full snowman.
    function drawSnowman(dark) {
      if (!barR) return;
      var stage = sm < .15 ? 0 : sm < .42 ? 1 : sm < .70 ? 2 : 3;
      if (!stage) return;
      var g = 0.38 + 0.62 * sm;
      var bx = barR.left + barR.width / 2;
      var baseY = barR.top - 1;
      var rb = 17 * g, rm = 12 * g, rh = 8.5 * g;
      var yb = baseY - rb;
      ball(bx, yb, rb, dark);
      if (stage >= 2) {
        var ym = yb - rb - rm * 0.82;
        // coal buttons on the bottom ball
        dot(bx, yb - rb * .28, rb * .10, '#222a38');
        dot(bx, yb + rb * .22, rb * .10, '#222a38');
        ball(bx, ym, rm, dark);
        dot(bx, ym - rm * .12, rm * .11, '#222a38');
        dot(bx, ym + rm * .38, rm * .11, '#222a38');
        if (stage >= 3) {
          var yh = ym - rm - rh * 0.82;
          // scarf between the middle ball and the head
          cx.fillStyle = '#e5484d';
          cx.beginPath();
          cx.ellipse(bx, ym - rm * .86, rm * .92, rm * .27, 0, 0, TAU);
          cx.fill();
          cx.beginPath();
          cx.moveTo(bx + rm * .52, ym - rm * .82);
          cx.lineTo(bx + rm * .98, ym - rm * .12);
          cx.lineTo(bx + rm * .64, ym - rm * .06);
          cx.lineTo(bx + rm * .30, ym - rm * .78);
          cx.closePath(); cx.fill();
          ball(bx, yh, rh, dark);
          // eyes
          dot(bx - rh * .34, yh - rh * .22, rh * .12, '#1b2230');
          dot(bx + rh * .34, yh - rh * .22, rh * .12, '#1b2230');
          // carrot nose
          cx.fillStyle = '#ff9a3d';
          cx.beginPath();
          cx.moveTo(bx + rh * .04, yh - rh * .02);
          cx.lineTo(bx + rh * 1.12, yh + rh * .18);
          cx.lineTo(bx + rh * .04, yh + rh * .34);
          cx.closePath(); cx.fill();
          // coal smile
          for (var k = -2; k <= 2; k++) {
            dot(bx + k * rh * .20, yh + rh * .58 - Math.abs(k) * -rh * .05, rh * .055, '#1b2230');
          }
          // top hat
          cx.fillStyle = '#1c2433';
          var brimY = yh - rh * .70;
          cx.beginPath();
          cx.roundRect ? cx.roundRect(bx - rh * 1.22, brimY - rh * .24, rh * 2.44, rh * .26, rh * .12) : cx.rect(bx - rh * 1.22, brimY - rh * .24, rh * 2.44, rh * .26);
          cx.fill();
          cx.beginPath();
          cx.roundRect ? cx.roundRect(bx - rh * .82, brimY - rh * 1.26, rh * 1.64, rh * 1.08, rh * .14) : cx.rect(bx - rh * .82, brimY - rh * 1.26, rh * 1.64, rh * 1.08);
          cx.fill();
          cx.fillStyle = '#e5484d';
          cx.fillRect(bx - rh * .82, brimY - rh * .48, rh * 1.64, rh * .20);
        }
      }
    }

    function tick(ts) {
      if (!on) return;
      var now = ts / 1000;
      var dt = lastT ? Math.min(.05, Math.max(.001, now - lastT)) : .016;
      lastT = now;
      var k = dt * 60;
      var dark = document.documentElement.dataset.theme !== 'light';
      var col = dark ? '255,255,255' : '96,116,160';
      cx.clearRect(0, 0, W, H);

      var bar = barSel ? document.querySelector(barSel) : null;
      if (bar) {
        barR = bar.getBoundingClientRect();
        var pw = Math.max(60, Math.round(barR.width));
        if (!pile || pile.length !== pw) pile = new Float32Array(pw);
      } else { barR = null; pile = null; }
      var len = pile ? pile.length : 0;
      var rr = barR ? (parseFloat(getComputedStyle(bar).borderTopLeftRadius) || 30) : 30;

      if (barSel && sm < 1) {
        var calm = now - lastErase;
        if (calm > SM_DELAY) sm = Math.min(1, sm + dt / SM_BUILD);
      }

      var top = topY(), left = leftX();
      if (top > 0 || left > 0) { cx.save(); cx.beginPath(); cx.rect(left, top, Math.max(1, W - left), Math.max(1, H - top)); cx.clip(); }
      cx.fillStyle = 'rgb(' + col + ')';
      for (var i = 0; i < flakes.length; i++) {
        var f = flakes[i];
        f.ph += f.sp * k; f.y += f.vy * k; f.x += (f.vx + Math.sin(f.ph) * .35) * k;
        if (f.x < left - 8) f.x = W + 8; else if (f.x > W + 8) f.x = left - 8;
        if (barR && pile) {
          var cxi = Math.floor(f.x - barR.left);
          if (cxi >= 0 && cxi < len) {
            var edge = Math.min(cxi, len - 1 - cxi);
            var lim = Math.min(1, Math.max(0, edge / (rr * .6)));
            var capTop = barR.top - Math.min(pile[cxi], 9) * lim;
            if (f.x > barR.left + rr * .45 && f.x < barR.right - rr * .45 && f.y + f.r >= capTop && f.y + f.r <= barR.top + 14) {
              if (pile[cxi] < 9) pile[cxi] += 0.5 + f.r * 0.16;
              f.y = top - 12 - Math.random() * 8; f.x = left + Math.random() * Math.max(1, W - left); continue;
            }
          }
        }
        if (f.y - f.r > H) { f.y = top - 12 - Math.random() * 8; f.x = left + Math.random() * Math.max(1, W - left); }
        cx.globalAlpha = .5 + Math.sin(f.ph) * .28;
        cx.beginPath(); cx.arc(f.x, f.y, f.r, 0, TAU); cx.fill();
      }
      cx.globalAlpha = 1;
      if (barR && pile) {
        cx.fillStyle = dark ? 'rgba(255,255,255,.94)' : 'rgba(120,140,185,.92)';
        for (var j = 0; j < len; j++) {
          var hgt = pile[j]; if (hgt <= .15) continue;
          var eg = Math.min(j, len - 1 - j);
          var lm = Math.min(1, Math.max(0, eg / (rr * .62)));
          var hh = hgt * lm; if (hh <= .15) continue;
          cx.fillRect(barR.left + j, barR.top - hh + 1, 1.25, hh + 1.6);
        }
        cx.fillStyle = dark ? 'rgba(205,228,255,.4)' : 'rgba(255,255,255,.75)';
        for (var q = 0; q < len; q += 2) {
          var eg2 = Math.min(q, len - 1 - q);
          var hh2 = pile[q] * Math.min(1, Math.max(0, eg2 / (rr * .62)));
          if (hh2 > 1.2) cx.fillRect(barR.left + q, barR.top - hh2 + 1, 1.5, 1.1);
        }
        drawSnowman(dark);
      }
      if (top > 0 || left > 0) cx.restore();
      raf = requestAnimationFrame(tick);
    }

    function eraseAt(x, y) {
      if (!on) return;
      lastErase = sec();
      var R = ERASE_R, R2 = R * R;
      for (var i = 0; i < flakes.length; i++) {
        var f = flakes[i];
        var dx = f.x - x, dy = f.y - y;
        if (dx * dx + dy * dy < R2) {
          var nf = newFlake(false);
          f.x = nf.x; f.y = nf.y; f.r = nf.r; f.vy = nf.vy; f.vx = nf.vx; f.ph = nf.ph; f.sp = nf.sp;
        }
      }
      if (barR && pile) {
        var i0 = Math.max(0, Math.floor(x - R - barR.left));
        var i1 = Math.min(pile.length - 1, Math.ceil(x + R - barR.left));
        for (var j = i0; j <= i1; j++) {
          var d = Math.abs(barR.left + j - x);
          if (d < R) {
            var k = 1 - d / R;
            pile[j] = Math.max(0, pile[j] * (1 - .9 * k) - .4 * k);
          }
        }
      }
      if (barR && sm > 0) {
        var g = 0.38 + 0.62 * sm;
        var sx = barR.left + barR.width / 2;
        var sy = barR.top - 1 - SM_H * 0.45 * g;
        var rr = R + SM_H * 0.36 * g;
        var ex = x - sx, ey = y - sy;
        if (ex * ex + ey * ey < rr * rr) {
          sm = Math.max(0, sm - .42);
          if (sm < .15) sm = 0;
        }
      }
    }

    if (interactive) {
      window.addEventListener('pointerdown', function (e) {
        if (e.button !== 0 || !on) return;
        erasing = true; eraseAt(e.clientX, e.clientY);
      }, true);
      window.addEventListener('pointermove', function (e) {
        if (!erasing) return;
        if (!(e.buttons & 1)) { erasing = false; return; }
        eraseAt(e.clientX, e.clientY);
      }, { capture: true, passive: true });
      var stop = function () { erasing = false; };
      window.addEventListener('pointerup', stop, true);
      window.addEventListener('pointercancel', stop, true);
      window.addEventListener('blur', stop);
    }
    window.addEventListener('resize', function () { if (on) resize(); });

    return {
      setOn: function (v) {
        v = !!v;
        if (v === on) return;
        on = v;
        cv.classList.toggle('on', on);
        cancelAnimationFrame(raf); raf = 0;
        if (on) {
          resize();
          lastT = 0;
          lastErase = sec();
          raf = requestAnimationFrame(tick);
        } else {
          flakes = []; pile = null; barR = null; sm = 0; erasing = false;
          cx.setTransform(1, 0, 0, 1, 0, 0);
          cx.clearRect(0, 0, cv.width, cv.height);
        }
      },
      isOn: function () { return on; },
      resize: function () { if (on) resize(); }
    };
  }
  window.LuminaSnow = LuminaSnow;
})();
