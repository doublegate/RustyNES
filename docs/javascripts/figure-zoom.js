// SPDX-FileCopyrightText: 2026 DoubleGate
// SPDX-License-Identifier: GPL-3.0-or-later
//
// The handbook's figure viewer (T-DOCS-FIGURE-LIGHTBOX, v3.8.1): a figure,
// plot or graph clicked on a handbook page opens in a modal view that zooms
// (mouse wheel, pinch, the + and - keys or buttons) and pans (drag, arrow
// keys), and closes on Esc, the close button or a click on the backdrop.
//
// Why our own script (about 500 lines) and not a library (the comparison is in
// docs/build-and-tooling.md, "Figure viewer"):
// - Zensical 0.1.7 has a GLightbox integration (the `glightbox` Markdown
//   extension and a loader in its theme bundle), but GLightbox zooms only by
//   a click, only up to the image's natural size and never with the wheel;
//   the figures are SVGs drawn at the size they are shown, so there would be
//   nothing to zoom into. Its loader also fetches GLightbox from unpkg.com.
// - PhotoSwipe 5 meets the gestures but needs every image's pixel size in the
//   page beforehand, is an ES module, and would be about 60 KB of vendored
//   third-party code to keep current.
// - The platform's <dialog> already gives the modal parts that are hard to
//   get right: focus kept inside, the page made inert, Esc to close, and
//   focus returned to the figure afterwards.
//
// Which images: those inside the page's article whose URL lies under
// `images/` (docs/images/**, every figure and plot of the handbook), unless
// the image is inside a link (a linked image navigates), a button or a
// <summary> (a control must not hold another one), or carries the class
// `no-zoom`. The header logo, the favicons, the theme's emoji icons and any
// badge are outside that set by construction.
//
// Light and dark: every figure ships as a light and a dark file, and the
// theme shows one and hides the other (`#only-light` / `#only-dark`,
// scripts/site_theme_images.py). Only the shown one can be clicked or
// focused (display: none removes it from both), and the viewer opens the
// file of the image that was clicked, so the enlarged figure is always the
// one matching the current palette. The viewer's own colours are the
// theme's variables, so it follows the palette too.
//
// Instant navigation: Zensical (navigation.instant) swaps the page content
// without a reload and announces each page on its `document$` observable, as
// Material for MkDocs did. Each new page's figures are bound there; without
// it (instant navigation off, or the theme changed) the script binds once on
// load. A viewer still open when the page changes is closed.
//
// Nothing here is fetched: the viewer shows the image file the page already
// loaded, so the build's check that no asset comes from another host
// (scripts/build_docs_site.py) is unaffected.
(function () {
  "use strict";

  var ZOOM_STEP = 1.25; // one +/- key press or button press
  var MAX_OVER_FIT = 12; // the deepest zoom, as a multiple of "fit"
  var MAX_NATURAL = 4; // ... and at least 4x the file's own pixel size
  var PAN_STEP = 60; // px per arrow-key press
  var CLICK_SLOP = 5; // px a press may move and still count as a click

  var dialog = null;
  var view = null;
  var picture = null;
  var trigger = null;
  var opening = 0; // which open() a late image load belongs to

  // The viewer's state: s is screen px per image px; (tx, ty) is where the
  // image's top-left corner sits in the viewport.
  var nw = 1;
  var nh = 1;
  var fit = 1;
  var s = 1;
  var tx = 0;
  var ty = 0;

  var pointers = new Map();
  var gesture = null;
  var closeOnClick = false;

  function eligible(img) {
    if (img.closest("a, button, summary") || img.classList.contains("no-zoom")) {
      return false;
    }
    var src = img.getAttribute("src") || "";
    if (!src) {
      return false;
    }
    var path;
    try {
      var url = new URL(src, document.baseURI);
      if (url.origin !== window.location.origin) {
        return false; // the handbook's own figures only
      }
      path = url.pathname;
    } catch (e) {
      return false;
    }
    return /\/images\//.test(path);
  }

  function label(img) {
    var alt = (img.getAttribute("alt") || "").trim();
    return alt ? "Enlarge figure: " + alt : "Enlarge figure";
  }

  function bind() {
    if (dialog && !dialog.isConnected) {
      // The page swap took the dialog with it, open or not, and its close
      // event may never come: clear everything close would, then drop it.
      settle();
      trigger = null;
      dialog = null;
      view = null;
      picture = null;
    }
    if (dialog && dialog.open) {
      dialog.close();
    }
    var imgs = document.querySelectorAll(".md-content article img");
    for (var i = 0; i < imgs.length; i++) {
      var img = imgs[i];
      if (img.hasAttribute("data-rn-zoom") || !eligible(img)) {
        continue;
      }
      img.setAttribute("data-rn-zoom", "");
      img.setAttribute("tabindex", "0");
      img.setAttribute("role", "button");
      img.setAttribute("aria-haspopup", "dialog");
      img.setAttribute("aria-label", label(img));
      img.addEventListener("click", onTriggerClick);
      img.addEventListener("keydown", onTriggerKey);
    }
  }

  function onTriggerClick(event) {
    event.preventDefault();
    open(event.currentTarget);
  }

  function onTriggerKey(event) {
    if ((event.key === "Enter" || event.key === " ") && !event.repeat) {
      event.preventDefault();
      open(event.currentTarget);
    }
  }

  function button(cls, text, name, action) {
    var b = document.createElement("button");
    b.type = "button";
    b.className = "rn-zoom__button " + cls;
    b.textContent = text;
    b.setAttribute("aria-label", name);
    b.title = name;
    b.addEventListener("click", action);
    return b;
  }

  function build() {
    dialog = document.createElement("dialog");
    dialog.className = "rn-zoom";
    dialog.setAttribute("aria-label", "Figure viewer");

    var bar = document.createElement("div");
    bar.className = "rn-zoom__bar";
    var hint = document.createElement("p");
    hint.className = "rn-zoom__hint";
    hint.id = "rn-zoom-hint";
    hint.textContent =
      "Scroll or pinch to zoom, drag to pan, double-click to zoom in, Esc to close.";
    bar.appendChild(hint);
    bar.appendChild(button("rn-zoom__out", "\u2212", "Zoom out", function () {
      zoomBy(1 / ZOOM_STEP);
    }));
    bar.appendChild(button("rn-zoom__in", "+", "Zoom in", function () {
      zoomBy(ZOOM_STEP);
    }));
    bar.appendChild(button("rn-zoom__fit", "Fit", "Fit to the window", reset));
    var close = button("rn-zoom__close", "\u00d7", "Close", function () {
      dialog.close();
    });
    bar.appendChild(close);

    view = document.createElement("div");
    view.className = "rn-zoom__view";
    // Focusable, so the arrow and +/- keys work without a pointer.
    view.tabIndex = 0;
    view.setAttribute("role", "group");
    view.setAttribute("aria-label", "Zoomable figure");
    view.setAttribute("aria-describedby", "rn-zoom-hint");
    picture = document.createElement("img");
    picture.className = "rn-zoom__img";
    picture.draggable = false;
    view.appendChild(picture);

    dialog.appendChild(bar);
    dialog.appendChild(view);
    document.body.appendChild(dialog);

    view.addEventListener("wheel", onWheel, { passive: false });
    view.addEventListener("pointerdown", onDown);
    view.addEventListener("pointermove", onMove);
    view.addEventListener("pointerup", onUp);
    view.addEventListener("pointercancel", onUp);
    // Capture lost without a pointerup (focus moved, the window switched):
    // forget the pointer, or the next drag would be read as a pinch.
    view.addEventListener("lostpointercapture", onUp);
    view.addEventListener("dblclick", onDouble);
    view.addEventListener("click", function () {
      if (closeOnClick) {
        closeOnClick = false;
        dialog.close();
      }
    });
    dialog.addEventListener("keydown", onKey);
    dialog.addEventListener("close", onClose);
  }

  // Once for the page's life: build() runs again when instant navigation
  // has removed the dialog, and must not add a listener each time.
  // A view at fit is refitted; a zoomed one keeps its zoom and is only
  // kept on screen (a phone's address bar showing or hiding resizes the
  // window, and must not throw the reader's zoom away).
  window.addEventListener("resize", function () {
    if (!(dialog && dialog.isConnected && dialog.open)) {
      return;
    }
    var atFit = s <= fit * 1.001;
    var vw = view.clientWidth;
    var vh = view.clientHeight;
    var refit = Math.min(vw / nw, vh / nh);
    if (atFit || !(refit > 0) || s < refit) {
      reset();
    } else {
      fit = refit;
      draw();
    }
  });

  function open(img) {
    if (!dialog || !dialog.isConnected) {
      build();
    }
    trigger = img;
    var token = ++opening;
    picture.alt = img.getAttribute("alt") || "";
    // Hidden until it can be measured and placed, so it never flashes at
    // the wrong size. Whatever happens (loaded, failed, closed first), only
    // this open() may reveal it, and close clears both handlers.
    picture.style.visibility = "hidden";
    picture.onload = picture.onerror = function () {
      if (token !== opening || !dialog || !dialog.open) {
        return;
      }
      picture.onload = picture.onerror = null;
      picture.style.visibility = "";
      reset();
    };
    // currentSrc is the file actually shown (the light or the dark one). Its
    // #only-light / #only-dark fragment is dropped: the theme hides images by
    // it, and the open view must not vanish if the palette changes.
    var next = (img.currentSrc || img.src).split("#")[0];
    var same = picture.src === next;
    picture.src = next;
    if (!dialog.open) {
      dialog.showModal();
    }
    view.focus({ preventScroll: true });
    // A new URL always ends in a load or an error event, and until then
    // `complete` and the size may still describe the previous figure; only
    // the same file, already loaded, is shown at once.
    if (same && picture.complete) {
      picture.onload();
    }
  }

  // Everything a closed viewer must not carry into the next open: a late
  // image load (the token), pointers, a gesture, a pending backdrop close.
  function settle() {
    opening++;
    if (picture) {
      picture.onload = picture.onerror = null;
      picture.style.visibility = "";
    }
    pointers.clear();
    gesture = null;
    closeOnClick = false;
    if (view) {
      view.classList.remove("rn-zoom__view--dragging");
    }
  }

  function onClose() {
    settle();
    if (trigger && trigger.isConnected) {
      trigger.focus({ preventScroll: true });
    }
    trigger = null;
  }

  // The image's own size. An SVG without width and height can report 0;
  // then the size it had on the page stands in. (Every handbook figure
  // carries its size, so this is a guard, not the usual path.)
  function measure() {
    nw = picture.naturalWidth || (trigger && trigger.width) || 1;
    nh = picture.naturalHeight || (trigger && trigger.height) || 1;
  }

  function limits() {
    return { min: fit, max: Math.max(fit * MAX_OVER_FIT, MAX_NATURAL) };
  }

  function reset() {
    measure();
    var vw = view.clientWidth;
    var vh = view.clientHeight;
    fit = Math.min(vw / nw, vh / nh);
    // A viewport with no height (a very short window) would make fit 0 and
    // every later zoom 0 / 0; fall back to the file's own size.
    if (!(fit > 0) || !isFinite(fit)) {
      fit = 1;
    }
    s = fit;
    tx = (vw - nw * s) / 2;
    ty = (vh - nh * s) / 2;
    draw();
  }

  // Keep the image on screen: centred along an axis where it is smaller than
  // the viewport, and with no gap at an edge where it is larger.
  function clamp() {
    var vw = view.clientWidth;
    var vh = view.clientHeight;
    var w = nw * s;
    var h = nh * s;
    tx = w <= vw ? (vw - w) / 2 : Math.min(0, Math.max(vw - w, tx));
    ty = h <= vh ? (vh - h) / 2 : Math.min(0, Math.max(vh - h, ty));
  }

  function draw() {
    clamp();
    // The size is set as layout width and height, not as a scale transform,
    // so the browser redraws an SVG at the new size and it stays sharp.
    picture.style.width = nw * s + "px";
    picture.style.height = nh * s + "px";
    picture.style.transform = "translate(" + tx + "px, " + ty + "px)";
    view.classList.toggle("rn-zoom__view--zoomed", s > fit * 1.001);
  }

  // Zoom by `factor` about the viewport point (cx, cy), which stays put.
  function zoomAt(factor, cx, cy) {
    if (!(s > 0)) {
      return;
    }
    var lim = limits();
    var next = Math.min(lim.max, Math.max(lim.min, s * factor));
    var k = next / s;
    tx = cx - (cx - tx) * k;
    ty = cy - (cy - ty) * k;
    s = next;
    draw();
  }

  function zoomBy(factor) {
    zoomAt(factor, view.clientWidth / 2, view.clientHeight / 2);
  }

  function local(event) {
    var r = view.getBoundingClientRect();
    return { x: event.clientX - r.left, y: event.clientY - r.top };
  }

  function onWheel(event) {
    event.preventDefault();
    // deltaMode 1 is lines, 2 is pages; normalise to pixels.
    var dy = event.deltaY * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? 400 : 1);
    var p = local(event);
    zoomAt(Math.exp(-dy * 0.0015), p.x, p.y);
  }

  function onDouble(event) {
    var p = local(event);
    if (s > fit * 1.001) {
      reset();
    } else {
      zoomAt(2.5, p.x, p.y);
    }
  }

  function pair() {
    var it = pointers.values();
    var a = it.next().value;
    var b = it.next().value;
    return {
      x: (a.x + b.x) / 2,
      y: (a.y + b.y) / 2,
      d: Math.hypot(a.x - b.x, a.y - b.y) || 1,
    };
  }

  function onDown(event) {
    closeOnClick = false; // a press that never became a click must not linger
    if (event.button !== 0 && event.pointerType === "mouse") {
      return;
    }
    // Two pointers are a pinch; a third is ignored, so lifting it cannot
    // leave the pinch measuring against a pair that no longer exists.
    if (pointers.size >= 2) {
      return;
    }
    try {
      view.setPointerCapture(event.pointerId);
    } catch (e) {
      return; // the pointer is already gone
    }
    var p = local(event);
    pointers.set(event.pointerId, p);
    if (pointers.size === 1) {
      gesture = { kind: "pan", x: p.x, y: p.y, moved: 0, onImage: event.target === picture };
    } else if (pointers.size === 2) {
      var m = pair();
      gesture = { kind: "pinch", x: m.x, y: m.y, d: m.d, moved: CLICK_SLOP + 1 };
    }
    view.classList.add("rn-zoom__view--dragging");
  }

  function onMove(event) {
    if (!pointers.has(event.pointerId) || !gesture) {
      return;
    }
    var p = local(event);
    pointers.set(event.pointerId, p);
    if (gesture.kind === "pan" && pointers.size === 1) {
      tx += p.x - gesture.x;
      ty += p.y - gesture.y;
      gesture.moved += Math.abs(p.x - gesture.x) + Math.abs(p.y - gesture.y);
      gesture.x = p.x;
      gesture.y = p.y;
      draw();
    } else if (gesture.kind === "pinch" && pointers.size === 2) {
      var m = pair();
      tx += m.x - gesture.x;
      ty += m.y - gesture.y;
      zoomAt(m.d / gesture.d, m.x, m.y);
      gesture.x = m.x;
      gesture.y = m.y;
      gesture.d = m.d;
    }
  }

  function onUp(event) {
    if (!pointers.has(event.pointerId)) {
      return;
    }
    pointers.delete(event.pointerId);
    var g = gesture;
    if (pointers.size === 1 && g && g.kind === "pinch") {
      // One finger lifted: carry on panning with the other.
      var rest = pointers.values().next().value;
      gesture = { kind: "pan", x: rest.x, y: rest.y, moved: CLICK_SLOP + 1, onImage: true };
      return;
    }
    if (pointers.size === 0) {
      gesture = null;
      view.classList.remove("rn-zoom__view--dragging");
      // A click (no drag) on the backdrop, not on the figure, closes; but
      // on the click event that follows, not here: closing on pointerup
      // would let a touch screen's compatibility click land on the page
      // underneath (a link, another figure).
      closeOnClick = !!(g && g.kind === "pan" && g.moved <= CLICK_SLOP && !g.onImage &&
          event.type === "pointerup");
    }
  }

  function onKey(event) {
    // Leave the browser's own shortcuts alone (Ctrl/Cmd with +, - or 0 is
    // page zoom; Alt/Cmd with an arrow is back and forward).
    if (event.ctrlKey || event.metaKey || event.altKey) {
      return;
    }
    var handled = true;
    switch (event.key) {
      case "+":
      case "=":
        zoomBy(ZOOM_STEP);
        break;
      case "-":
      case "_":
        zoomBy(1 / ZOOM_STEP);
        break;
      case "0":
        reset();
        break;
      case "ArrowLeft":
        tx += PAN_STEP;
        draw();
        break;
      case "ArrowRight":
        tx -= PAN_STEP;
        draw();
        break;
      case "ArrowUp":
        ty += PAN_STEP;
        draw();
        break;
      case "ArrowDown":
        ty -= PAN_STEP;
        draw();
        break;
      default:
        handled = false; // Esc is the dialog's own (its cancel event).
    }
    if (handled) {
      event.preventDefault();
    }
  }

  if (window.document$ && typeof window.document$.subscribe === "function") {
    window.document$.subscribe(bind);
  } else if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", bind);
  } else {
    bind();
  }
})();
