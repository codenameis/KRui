(function () {
  "use strict";

  const vscode = acquireVsCodeApi();
  const encoder = new TextEncoder();

  const toolbarPill = document.getElementById("renderer-pill");
  const targetFilePill = document.getElementById("target-file-pill");
  const themeSelect = document.getElementById("theme-select");
  const frameSelect = document.getElementById("frame-select");
  const ovRelayout = document.getElementById("ov-relayout");
  const ovFps = document.getElementById("ov-fps");
  const ovHit = document.getElementById("ov-hit");
  const btnModeDesign = document.getElementById("btn-mode-design");
  const btnModeRun = document.getElementById("btn-mode-run");
  const btnAuto = document.getElementById("btn-auto");
  const btnPin = document.getElementById("btn-pin");
  const btnRestart = document.getElementById("btn-restart");
  const errorBanner = document.getElementById("banner-error");
  const stage = document.getElementById("stage");
  const canvas = document.getElementById("krui-canvas");
  const loadingOverlay = document.getElementById("loading-overlay");
  const loadingText = document.getElementById("loading-text");
  const imeBridge = document.getElementById("ime-bridge");
  const statSize = document.getElementById("stat-size");
  const statPerf = document.getElementById("stat-perf");
  const statNodes = document.getElementById("stat-nodes");
  const statReloads = document.getElementById("stat-reloads");
  const imeBadge = document.getElementById("ime-badge");

  const ctx = canvas.getContext("2d", { alpha: true });
  const camLib = window.__KRUI_CAMERA__;

  const state = {
    mode: "design",
    autoOpen: true,
    pinned: false,
    spaceHeld: false,
    colorSchemePref: (window.__KRUI_INIT__ && window.__KRUI_INIT__.theme) || "system",
    deviceFrame: (window.__KRUI_INIT__ && window.__KRUI_INIT__.deviceFrame) || "none",
    imeFocused: false,
    isPassword: false,
    isComposing: false,
    overlays: { relayout: false, fps: false, hit: false },
    lastSentSize: { w: 0, h: 0 },
    resizeTimer: null,
    lastMoveAt: 0,
    lastError: null,
    imageData: null,
    userInteractedCanvas: false,
  };

  themeSelect.value = state.colorSchemePref;
  frameSelect.value = state.deviceFrame || "none";

  function post(type, extra) {
    vscode.postMessage(Object.assign({ type }, extra || {}));
  }

  function toUint8Array(frameData) {
    if (frameData instanceof Uint8Array) return frameData;
    if (frameData instanceof ArrayBuffer) return new Uint8Array(frameData);
    if (ArrayBuffer.isView(frameData)) {
      return new Uint8Array(frameData.buffer, frameData.byteOffset, frameData.byteLength);
    }
    if (frameData && frameData.type === "Buffer" && Array.isArray(frameData.data)) {
      return Uint8Array.from(frameData.data);
    }
    if (typeof frameData === "string") {
      const bin = atob(frameData);
      const bytes = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) {
        bytes[i] = bin.charCodeAt(i);
      }
      return bytes;
    }
    return null;
  }

  function paintKrfrFrame(frameData) {
    if (!ctx) return;
    const bytes = toUint8Array(frameData);
    if (!bytes || bytes.length < 12) return;
    if (bytes[0] !== 0x4b || bytes[1] !== 0x52 || bytes[2] !== 0x46 || bytes[3] !== 0x52) {
      return;
    }
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const width = view.getUint16(8, true);
    const height = view.getUint16(10, true);
    if (!width || !height) return;

    const resized = canvas.width !== width || canvas.height !== height || !state.imageData;
    if (resized) {
      canvas.width = width;
      canvas.height = height;
      state.imageData = ctx.createImageData(width, height);
    }
    const out = state.imageData.data;
    const outLen = out.length;
    let dst = 0;
    for (let off = 12; off + 4 < bytes.length && dst < outLen; off += 5) {
      const count = bytes[off] + 1;
      const r = bytes[off + 1];
      const g = bytes[off + 2];
      const b = bytes[off + 3];
      const a = bytes[off + 4];
      const end = Math.min(outLen, dst + count * 4);
      while (dst < end) {
        out[dst] = r;
        out[dst + 1] = g;
        out[dst + 2] = b;
        out[dst + 3] = a;
        dst += 4;
      }
    }
    ctx.putImageData(state.imageData, 0, 0);
    if (resized && !canvas.style.width) {
      canvas.style.width = `${width}px`;
      canvas.style.height = `${height}px`;
    }
    loadingOverlay.classList.remove("visible");
  }

  function canvasCoordsFromEvent(e) {
    const rect = canvas.getBoundingClientRect();
    const dims = studio && studio.getLogicalDims ? studio.getLogicalDims() : { aw: canvas.width, ah: canvas.height };
    if (!rect.width || !rect.height || !dims.aw || !dims.ah) {
      return { x: 0, y: 0 };
    }
    return {
      x: ((e.clientX - rect.left) * dims.aw) / rect.width,
      y: ((e.clientY - rect.top) * dims.ah) / rect.height,
    };
  }

  function positionAndSyncIme(msg) {
    state.imeFocused = Boolean(msg.imeFocused) && !msg.isPassword;
    state.isPassword = Boolean(msg.isPassword);

    if (state.isPassword) {
      imeBadge.textContent = "Password (Direct KeyDown)";
    } else if (state.imeFocused) {
      imeBadge.textContent = "IME Active (CJK / Text)";
    } else {
      imeBadge.textContent = "IME Idle";
    }

    if (state.imeFocused) {
      const hasFocus = typeof document.hasFocus === "function" ? document.hasFocus() : true;
      const rect = canvas.getBoundingClientRect();
      const dims = studio && studio.getLogicalDims ? studio.getLogicalDims() : { aw: canvas.width, ah: canvas.height };
      const sx = dims.aw > 0 ? rect.width / dims.aw : 1;
      const sy = dims.ah > 0 ? rect.height / dims.ah : 1;
      const caret = Array.isArray(msg.caretRect) ? msg.caretRect : [0, 0, 2, 18];
      imeBridge.style.left = `${Math.round(rect.left + caret[0] * sx)}px`;
      imeBridge.style.top = `${Math.round(rect.top + caret[1] * sy)}px`;
      imeBridge.style.height = `${Math.max(12, Math.round((caret[3] || 18) * sy))}px`;
      if (hasFocus && state.userInteractedCanvas && document.activeElement !== imeBridge) {
        imeBridge.focus({ preventScroll: true });
      }
    } else {
      const hasFocus = typeof document.hasFocus === "function" ? document.hasFocus() : true;
      if (document.activeElement === imeBridge) {
        imeBridge.blur();
        state.isComposing = false;
        imeBridge.value = "";
      }
      imeBridge.style.left = "-9999px";
      imeBridge.style.top = "-9999px";
      if (
        hasFocus &&
        state.userInteractedCanvas &&
        document.activeElement !== stage &&
        !isToolbarControl(document.activeElement)
      ) {
        stage.focus({ preventScroll: true });
      }
    }
  }

  function isToolbarControl(el) {
    if (!el || el === imeBridge) return false;
    return (
      el.tagName === "SELECT" ||
      el.tagName === "BUTTON" ||
      el.tagName === "INPUT" ||
      Boolean(el.closest && el.closest("#studio-drawer"))
    );
  }

  function updateToolbarFromState(msg) {
    if (
      state.colorSchemePref !== "system" &&
      (msg.theme === "light" || msg.theme === "dark") &&
      themeSelect.value !== msg.theme
    ) {
      themeSelect.value = msg.theme;
    }
    const frameSlug = msg.deviceFrame || "none";
    if (state.deviceFrame !== frameSlug) {
      state.deviceFrame = frameSlug;
      frameSelect.value = frameSlug;
    }
    if (msg.overlays) {
      state.overlays = Object.assign({}, msg.overlays);
      ovRelayout.classList.toggle("active", Boolean(state.overlays.relayout));
      ovFps.classList.toggle("active", Boolean(state.overlays.fps));
      ovHit.classList.toggle("active", Boolean(state.overlays.hit));
    }
  }

  function refreshStatSize(w, h) {
    const dims = studio && studio.getLogicalDims ? studio.getLogicalDims() : { aw: canvas.width, ah: canvas.height };
    const lw = w > 0 ? w : dims.aw;
    const lh = h > 0 ? h : dims.ah;
    const scale = studio && studio.getRenderScale ? studio.getRenderScale() : 1;
    const scaleTag = scale > 1.01 ? ` @${Number(scale.toFixed(2))}x` : "";
    statSize.textContent = `${lw}x${lh}${scaleTag}`;
  }

  function handleStateSync(msg) {
    const ms = (Number(msg.frameUs || 0) / 1000).toFixed(2);
    toolbarPill.textContent = `${msg.backend || "Renderer"} Live`;
    if (studio && msg.width > 0 && msg.height > 0) {
      studio.onArtboardSizeChanged(msg.width, msg.height);
    }
    refreshStatSize(msg.width, msg.height);
    statPerf.textContent = `${ms} ms`;
    statNodes.textContent = `Nodes: ${msg.nodeCount} (relayout: ${msg.relayoutPasses})`;
    statReloads.textContent = `Reloads: ${msg.reloadCount}`;

    const cursorMap = { text: "text", pointer: "pointer", default: "default" };
    canvas.style.cursor =
      state.mode === "design" ? "crosshair" : cursorMap[msg.cursor] || "default";

    updateToolbarFromState(msg);
    positionAndSyncIme(msg);
    loadingOverlay.classList.remove("visible");
  }

  function showCompileError(msg) {
    state.lastError = {
      file: msg.file || "",
      line: Number(msg.line || 1),
      column: Number(msg.column || 1),
    };
    errorBanner.textContent = `${state.lastError.file}:${state.lastError.line}:${state.lastError.column} — ${msg.message}`;
    errorBanner.classList.add("visible");
  }

  function clearCompileError() {
    state.lastError = null;
    errorBanner.classList.remove("visible");
    errorBanner.textContent = "";
  }

  function utf8ByteLengthUpTo(str, utf16Index) {
    return encoder.encode(str.slice(0, Math.max(0, utf16Index || 0))).length;
  }

  imeBridge.addEventListener("compositionstart", () => {
    state.isComposing = true;
  });

  imeBridge.addEventListener("compositionupdate", (e) => {
    const text = typeof e.data === "string" ? e.data : imeBridge.value || "";
    const startUtf16 = imeBridge.selectionStart != null ? imeBridge.selectionStart : text.length;
    const endUtf16 = imeBridge.selectionEnd != null ? imeBridge.selectionEnd : text.length;
    post("imePreedit", {
      text,
      cursorStart: utf8ByteLengthUpTo(text, Math.min(startUtf16, text.length)),
      cursorEnd: utf8ByteLengthUpTo(text, Math.min(endUtf16, text.length)),
    });
  });

  imeBridge.addEventListener("compositionend", (e) => {
    state.isComposing = false;
    const text = e.data != null ? e.data : imeBridge.value;
    imeBridge.value = "";
    if (text && text.length > 0) {
      post("imeCommit", { text });
    } else {
      post("imePreedit", { text: "", cursorStart: 0, cursorEnd: 0 });
    }
  });

  imeBridge.addEventListener("input", () => {
    if (state.isComposing) return;
    const text = imeBridge.value;
    imeBridge.value = "";
    if (text && text.length > 0) {
      post("imeCommit", { text });
    }
  });

  function handlePaste(e) {
    e.preventDefault();
    if (!state.imeFocused && !state.isPassword) return;
    const text = (e.clipboardData && e.clipboardData.getData("text/plain")) || "";
    if (text.length > 0) {
      post("imeCommit", { text });
    }
  }

  imeBridge.addEventListener("paste", handlePaste);
  stage.addEventListener("paste", handlePaste);

  function handleKeyDown(e) {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.target !== imeBridge && e.target !== stage && e.target !== document.body) {
      return;
    }
    if (state.mode === "design" && e.code === "Space" && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault();
      if (!state.spaceHeld) {
        state.spaceHeld = true;
        stage.classList.add("pan-ready");
      }
      return;
    }
    const viaBridge = document.activeElement === imeBridge;
    const hasMod = e.ctrlKey || e.metaKey || e.altKey;
    if (viaBridge && !hasMod && e.key.length === 1) {
      return;
    }
    e.preventDefault();
    post("keyDown", {
      key: e.key,
      shift: e.shiftKey,
      ctrl: e.ctrlKey || e.metaKey,
      alt: e.altKey,
      repeat: e.repeat,
    });
  }

  imeBridge.addEventListener("keydown", handleKeyDown);
  stage.addEventListener("keydown", handleKeyDown);
  window.addEventListener(
    "keydown",
    (e) => {
      if (e.key === "F12" && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        e.stopPropagation();
        if (studio) studio.jumpToSelectedDefinition();
      }
    },
    true
  );
  window.addEventListener("keyup", (e) => {
    if (e.code === "Space" && state.spaceHeld) {
      state.spaceHeld = false;
      stage.classList.remove("pan-ready");
    }
  });
  window.addEventListener("blur", () => {
    state.userInteractedCanvas = false;
    state.spaceHeld = false;
    stage.classList.remove("pan-ready");
  });

  const panState = {
    active: false,
    pendingDesignPick: false,
    pointerId: null,
    startX: 0,
    startY: 0,
    lastX: 0,
    lastY: 0,
    startPt: { x: 0, y: 0 },
  };

  function resetPanState(e) {
    panState.active = false;
    panState.pendingDesignPick = false;
    panState.pointerId = null;
    stage.classList.remove("panning");
    if (e) {
      try {
        if (stage.hasPointerCapture(e.pointerId)) stage.releasePointerCapture(e.pointerId);
      } catch (_) {}
    }
  }

  function triggerPickAtPoint(pt) {
    if (studio) {
      studio.markCanvasPickPending();
      studio.send({ cmd: "pickAt", x: pt.x, y: pt.y });
    } else {
      post("inspectClick", pt);
    }
  }

  stage.addEventListener("pointerdown", (e) => {
    if (e.target && e.target.closest && e.target.closest("#banner-error, #loading-overlay, .artboard-handle")) {
      return;
    }
    const isMiddlePan = e.button === 1;
    const isDesignPan =
      state.mode === "design" && e.button === 0 && !e.altKey && (state.spaceHeld || e.target !== canvas);
    if (isMiddlePan || isDesignPan) {
      e.preventDefault();
      if (document.activeElement !== stage) stage.focus({ preventScroll: true });
      panState.active = true;
      panState.pendingDesignPick = false;
      panState.pointerId = e.pointerId;
      panState.startX = e.clientX;
      panState.startY = e.clientY;
      panState.lastX = e.clientX;
      panState.lastY = e.clientY;
      stage.classList.add("panning");
      try {
        stage.setPointerCapture(e.pointerId);
      } catch (_) {}
      return;
    }
    if (e.target !== canvas) return;
    state.userInteractedCanvas = true;
    const pt = canvasCoordsFromEvent(e);
    if ((state.mode === "design" || e.altKey) && e.button === 0) {
      e.preventDefault();
      if (document.activeElement !== stage) stage.focus({ preventScroll: true });
      if (e.altKey) {
        triggerPickAtPoint(pt);
        return;
      }
      panState.pendingDesignPick = true;
      panState.pointerId = e.pointerId;
      panState.startX = e.clientX;
      panState.startY = e.clientY;
      panState.lastX = e.clientX;
      panState.lastY = e.clientY;
      panState.startPt = pt;
      try {
        stage.setPointerCapture(e.pointerId);
      } catch (_) {}
      return;
    }
    try {
      canvas.setPointerCapture(e.pointerId);
    } catch (_) {}
    if (!state.imeFocused || state.isPassword) {
      stage.focus({ preventScroll: true });
    }
    post("pointerDown", {
      x: pt.x,
      y: pt.y,
      button: e.button,
      shift: e.shiftKey,
      ctrl: e.ctrlKey || e.metaKey,
      alt: e.altKey,
      timeMs: Math.round(e.timeStamp || Date.now()),
    });
  });

  stage.addEventListener("dblclick", (e) => {
    if (e.target === stage) {
      if (studio) studio.fitToStage();
      return;
    }
    if (e.target !== canvas || (state.mode !== "design" && !e.altKey)) return;
    e.preventDefault();
    post("inspectClick", canvasCoordsFromEvent(e));
  });

  stage.addEventListener("pointermove", (e) => {
    if (panState.active) {
      const dx = e.clientX - panState.lastX;
      const dy = e.clientY - panState.lastY;
      panState.lastX = e.clientX;
      panState.lastY = e.clientY;
      if (studio) studio.panBy(dx, dy);
      return;
    }
    if (panState.pendingDesignPick) {
      const threshold = camLib ? camLib.PAN_DRAG_THRESHOLD_PX : 4;
      if (Math.hypot(e.clientX - panState.startX, e.clientY - panState.startY) >= threshold) {
        panState.pendingDesignPick = false;
        panState.active = true;
        stage.classList.add("panning");
        const dx = e.clientX - panState.lastX;
        const dy = e.clientY - panState.lastY;
        panState.lastX = e.clientX;
        panState.lastY = e.clientY;
        if (studio) studio.panBy(dx, dy);
      }
      return;
    }
    if (e.target !== canvas && state.mode === "design") return;
    const now = performance.now();
    if (now - state.lastMoveAt < 8 && (e.buttons || 0) === 0) return;
    state.lastMoveAt = now;
    const pt = canvasCoordsFromEvent(e);
    if (state.mode === "design") {
      if (studio) studio.send({ cmd: "hoverAt", x: pt.x, y: pt.y });
      return;
    }
    post("pointerMove", pt);
  });

  function onStagePointerEnd(e) {
    if (panState.active || panState.pendingDesignPick) {
      const shouldPick = panState.pendingDesignPick && e.type === "pointerup";
      const pickPt = panState.startPt;
      resetPanState(e);
      if (shouldPick) triggerPickAtPoint(pickPt);
      return;
    }
    try {
      if (canvas.hasPointerCapture(e.pointerId)) {
        canvas.releasePointerCapture(e.pointerId);
      }
    } catch (_) {}
    if (state.mode !== "design" && e.target === canvas) {
      post("pointerUp", canvasCoordsFromEvent(e));
    }
  }

  stage.addEventListener("pointerup", onStagePointerEnd);
  stage.addEventListener("pointercancel", onStagePointerEnd);

  canvas.addEventListener("pointerleave", () => {
    if (!panState.active && !panState.pendingDesignPick) {
      post("pointerLeave");
    }
  });

  stage.addEventListener(
    "wheel",
    (e) => {
      if (state.mode === "design" || e.ctrlKey || e.metaKey) {
        e.preventDefault();
        if (!studio || !camLib) return;
        if (e.shiftKey && !e.ctrlKey && !e.metaKey) {
          const panStep = e.deltaY !== 0 ? -e.deltaY : -e.deltaX;
          studio.panBy(panStep, 0);
        } else {
          studio.zoomAtClientPoint(e.clientX, e.clientY, camLib.wheelDeltaToZoomFactor(e.deltaY, e.deltaMode));
        }
        return;
      }
      if (e.target === canvas) {
        e.preventDefault();
        const pt = canvasCoordsFromEvent(e);
        post("wheel", { x: pt.x, y: pt.y, deltaY: e.deltaY });
      }
    },
    { passive: false }
  );

  themeSelect.addEventListener("change", () => {
    state.colorSchemePref = themeSelect.value;
    post("setColorScheme", { slug: themeSelect.value });
  });

  frameSelect.addEventListener("change", () => {
    const slug = frameSelect.value;
    state.deviceFrame = slug;
    if (studio) studio.setDeviceFrame(slug);
    post("setDeviceFrame", { slug });
    if (slug === "none") {
      scheduleResize();
    }
  });

  function bindOverlayButton(btn, slug) {
    btn.addEventListener("click", () => {
      const enabled = !state.overlays[slug];
      state.overlays[slug] = enabled;
      btn.classList.toggle("active", enabled);
      post("setOverlay", { slug, enabled });
    });
  }

  bindOverlayButton(ovRelayout, "relayout");
  bindOverlayButton(ovFps, "fps");
  bindOverlayButton(ovHit, "hit");

  function setInteractionMode(nextMode) {
    state.mode = nextMode === "run" ? "run" : "design";
    const isDesign = state.mode === "design";
    if (btnModeDesign) btnModeDesign.classList.toggle("active", isDesign);
    if (btnModeRun) btnModeRun.classList.toggle("active", !isDesign);
    stage.classList.toggle("inspecting", isDesign);
    canvas.style.cursor = isDesign ? "crosshair" : "default";
    if (studio) studio.send({ cmd: "setPickMode", enabled: isDesign });
  }

  if (btnModeDesign) btnModeDesign.addEventListener("click", () => setInteractionMode("design"));
  if (btnModeRun) btnModeRun.addEventListener("click", () => setInteractionMode("run"));

  if (btnAuto) {
    btnAuto.addEventListener("click", () => {
      state.autoOpen = !state.autoOpen;
      btnAuto.classList.toggle("active", state.autoOpen);
      post("setAutoOpen", { enabled: state.autoOpen });
    });
  }

  if (btnPin) {
    btnPin.addEventListener("click", () => {
      state.pinned = !state.pinned;
      btnPin.classList.toggle("active", state.pinned);
      post("setPinned", { pinned: state.pinned });
    });
  }

  btnRestart.addEventListener("click", () => {
    post("restart");
  });

  errorBanner.addEventListener("click", () => {
    if (state.lastError && state.lastError.file) {
      post("jumpToSource", state.lastError);
    }
  });

  const studio = window.__KRUI_STUDIO__ ? window.__KRUI_STUDIO__.create(post, scheduleResize) : null;
  if (studio) studio.setDeviceFrame(state.deviceFrame);
  setInteractionMode("design");

  function scheduleResize() {
    if (state.deviceFrame !== "none") return;
    if (studio && (studio.isCustomPreset() || studio.isWorkbenchFixed())) return;
    clearTimeout(state.resizeTimer);
    state.resizeTimer = setTimeout(() => {
      if (state.deviceFrame !== "none") return;
      if (studio && (studio.isCustomPreset() || studio.isWorkbenchFixed())) return;
      const w = Math.max(240, Math.min(1920, Math.floor(stage.clientWidth - 24)));
      const h = Math.max(200, Math.min(1200, Math.floor(stage.clientHeight - 24)));
      if (w === state.lastSentSize.w && h === state.lastSentSize.h) return;
      state.lastSentSize = { w, h };
      post("resize", { width: w, height: h });
    }, 120);
  }

  const observer = new ResizeObserver(() => {
    if (studio) studio.onStageResized();
    scheduleResize();
  });
  observer.observe(stage);

  window.addEventListener("message", (event) => {
    const msg = event.data;
    if (!msg || typeof msg !== "object") return;
    if (msg.type === "krfr") {
      paintKrfrFrame(msg.data);
      return;
    }
    if (msg.type === "targetChanged") {
      if (targetFilePill) {
        targetFilePill.textContent = msg.fileName || "--";
        targetFilePill.title = msg.path || "";
      }
      if (typeof msg.autoOpen === "boolean") {
        state.autoOpen = msg.autoOpen;
        if (btnAuto) btnAuto.classList.toggle("active", state.autoOpen);
      }
      state.pinned = Boolean(msg.pinned);
      if (btnPin) btnPin.classList.toggle("active", state.pinned);
      return;
    }
    if (msg.type === "widgetCatalog") {
      if (studio && typeof studio.setWidgetCatalog === "function") {
        studio.setWidgetCatalog(msg.items);
      }
      return;
    }
    switch (msg.kind) {
      case "building":
        toolbarPill.textContent = `Building ${msg.target || ""}...`;
        loadingText.textContent = msg.message || "Compiling KRui preview...";
        loadingOverlay.classList.add("visible");
        break;
      case "stateSync":
        handleStateSync(msg);
        break;
      case "studioSync":
        if (studio) {
          studio.sync(msg);
          if (msg.artboard) {
            refreshStatSize(Number(msg.artboard.width || 0), Number(msg.artboard.height || 0));
          }
        }
        break;
      case "compileOk":
        clearCompileError();
        break;
      case "compileError":
        showCompileError(msg);
        loadingOverlay.classList.remove("visible");
        break;
    }
  });

  post("webviewReady");
  if (studio) {
    studio.send({ cmd: "setPickMode", enabled: state.mode === "design" });
    studio.syncRenderScaleNow();
  }
  scheduleResize();
})();
