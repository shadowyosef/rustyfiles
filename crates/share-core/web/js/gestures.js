// gestures.js - touch and pointer gestures shared by the browser and viewer.
window.SN = window.SN || {};

SN.gestures = (function () {
  function longPress(element, callback, ms) {
    const delay = ms || 520;
    let timer = null;
    let startX = 0;
    let startY = 0;
    const clear = () => {
      if (timer) clearTimeout(timer);
      timer = null;
    };
    element.addEventListener('pointerdown', (event) => {
      if (event.pointerType === 'mouse' && event.button !== 0) return;
      startX = event.clientX;
      startY = event.clientY;
      clear();
      timer = setTimeout(() => {
        timer = null;
        if (navigator.vibrate) navigator.vibrate(8);
        callback(event);
      }, delay);
    });
    element.addEventListener('pointermove', (event) => {
      if (!timer) return;
      if (Math.hypot(event.clientX - startX, event.clientY - startY) > 12) clear();
    });
    ['pointerup', 'pointercancel', 'pointerleave'].forEach((name) =>
      element.addEventListener(name, clear)
    );
  }

  function swipe(element, options) {
    const opts = options || {};
    const threshold = opts.threshold || 60;
    let start = null;
    element.addEventListener('pointerdown', (event) => {
      if (opts.ignore && opts.ignore(event)) return;
      start = { x: event.clientX, y: event.clientY, t: Date.now(), id: event.pointerId };
    });
    element.addEventListener('pointerup', (event) => {
      if (!start || event.pointerId !== start.id) return;
      const dx = event.clientX - start.x;
      const dy = event.clientY - start.y;
      const elapsed = Date.now() - start.t;
      start = null;
      if (elapsed > 900) return;
      if (Math.abs(dx) > Math.abs(dy)) {
        if (Math.abs(dx) < threshold) return;
        if (dx > 0 && opts.onRight) opts.onRight();
        if (dx < 0 && opts.onLeft) opts.onLeft();
      } else {
        if (Math.abs(dy) < threshold) return;
        if (dy > 0 && opts.onDown) opts.onDown();
        if (dy < 0 && opts.onUp) opts.onUp();
      }
    });
  }

  function doubleTap(element, callback) {
    let last = 0;
    let x = 0;
    let y = 0;
    element.addEventListener('pointerup', (event) => {
      const now = Date.now();
      if (now - last < 320 && Math.hypot(event.clientX - x, event.clientY - y) < 36) {
        last = 0;
        callback(event);
      } else {
        last = now;
        x = event.clientX;
        y = event.clientY;
      }
    });
  }

  // Pan / pinch / wheel zoom on a target element, keeping the focal point
  // under the fingers. Returns controls so the viewer can reset on close.
  function zoomable(element, options) {
    const opts = options || {};
    const target = opts.target || element;
    const min = opts.min || 1;
    const max = opts.max || 8;
    let scale = 1;
    let tx = 0;
    let ty = 0;
    let pan = null;
    let pinch = null;
    const pointers = new Map();

    function clampScale(value) {
      return Math.min(max, Math.max(min, value));
    }

    function bounds() {
      const rect = element.getBoundingClientRect();
      return {
        x: Math.max(0, (rect.width * scale - rect.width) / 2),
        y: Math.max(0, (rect.height * scale - rect.height) / 2),
      };
    }

    function apply() {
      const limit = bounds();
      tx = Math.max(-limit.x, Math.min(limit.x, tx));
      ty = Math.max(-limit.y, Math.min(limit.y, ty));
      if (scale <= 1.001) {
        tx = 0;
        ty = 0;
      }
      target.style.transform = 'translate(' + tx + 'px,' + ty + 'px) scale(' + scale + ')';
      element.classList.toggle('zoomed', scale > 1.01);
      if (opts.onChange) opts.onChange(scale);
    }

    function zoomAt(next, cx, cy) {
      next = clampScale(next);
      const k = next / scale;
      tx = cx - (cx - tx) * k;
      ty = cy - (cy - ty) * k;
      scale = next;
      apply();
    }

    function reset() {
      scale = 1;
      tx = 0;
      ty = 0;
      apply();
    }

    element.addEventListener('pointerdown', (event) => {
      if (event.pointerType === 'mouse' && event.button !== 0) return;
      element.setPointerCapture(event.pointerId);
      pointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
      if (pointers.size === 1) {
        pan = { x: event.clientX, y: event.clientY, tx, ty };
      } else if (pointers.size === 2) {
        const [a, b] = Array.from(pointers.values());
        pinch = {
          dist: Math.hypot(a.x - b.x, a.y - b.y) || 1,
          scale,
          cx: (a.x + b.x) / 2,
          cy: (a.y + b.y) / 2,
          tx,
          ty,
        };
        pan = null;
      }
    });

    element.addEventListener('pointermove', (event) => {
      if (!pointers.has(event.pointerId)) return;
      pointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
      if (pointers.size === 1 && pan) {
        if (scale <= 1.001) return;
        tx = pan.tx + (event.clientX - pan.x);
        ty = pan.ty + (event.clientY - pan.y);
        apply();
      } else if (pointers.size === 2 && pinch) {
        const [a, b] = Array.from(pointers.values());
        const dist = Math.hypot(a.x - b.x, a.y - b.y) || 1;
        const next = clampScale((pinch.scale * dist) / pinch.dist);
        const k = next / pinch.scale;
        tx = pinch.cx - (pinch.cx - pinch.tx) * k;
        ty = pinch.cy - (pinch.cy - pinch.ty) * k;
        scale = next;
        apply();
      }
    });

    const release = (event) => {
      pointers.delete(event.pointerId);
      if (pointers.size === 0) {
        pan = null;
        pinch = null;
      } else if (pointers.size === 1) {
        const remaining = Array.from(pointers.values())[0];
        pan = { x: remaining.x, y: remaining.y, tx, ty };
        pinch = null;
      }
    };
    element.addEventListener('pointerup', release);
    element.addEventListener('pointercancel', release);

    element.addEventListener(
      'wheel',
      (event) => {
        event.preventDefault();
        const factor = event.deltaY < 0 ? 1.16 : 1 / 1.16;
        zoomAt(scale * factor, event.clientX, event.clientY);
      },
      { passive: false }
    );

    doubleTap(element, (event) => {
      if (scale > 1.01) reset();
      else zoomAt(2.5, event.clientX, event.clientY);
    });

    return {
      reset,
      zoomIn: () => zoomAt(scale * 1.4, element.clientWidth / 2, element.clientHeight / 2),
      zoomOut: () => zoomAt(scale / 1.4, element.clientWidth / 2, element.clientHeight / 2),
      get scale() { return scale; },
    };
  }

  return { longPress, swipe, doubleTap, zoomable };
})();
