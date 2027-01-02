(function () {
  "use strict";

  function byId(id) {
    return document.getElementById(id);
  }

  function clearEl(el) {
    while (el && el.firstChild) {
      el.removeChild(el.firstChild);
    }
  }

  function makeEl(tag, className, text) {
    const el = document.createElement(tag);
    if (className) el.className = className;
    if (text != null) el.textContent = String(text);
    return el;
  }

  function clampNum(v, lo, hi) {
    return Math.max(lo, Math.min(hi, v));
  }

  function syncPresetOptions(presetSelect, art, state) {
    if (state.panelFitPinned) {
      presetSelect.value = "panel-fit";
      return;
    }
    const slug = art.preset || "desktop-1280x800";
    state.preset = slug;
    let opt = presetSelect.querySelector('option[value="' + slug + '"]');
    if (!opt) {
      opt = document.createElement("option");
      opt.value = slug;
      opt.dataset.custom = "1";
      presetSelect.appendChild(opt);
    }
    if (slug.startsWith("custom-")) {
      opt.textContent = "Custom " + String(art.width || state.width) + "x" + String(art.height || state.height);
    }
    presetSelect.value = slug;
  }

  function syncIsolateOptions(isolateSelect, components, isolated) {
    const current = isolated || "";
    const list = Array.isArray(components) ? components : [];
    clearEl(isolateSelect);
    const fullOpt = makeEl("option", "", "Full Document");
    fullOpt.value = "";
    isolateSelect.appendChild(fullOpt);
    if (list.length > 1) {
      const allOpt = makeEl("option", "", "All Components (Sheet)");
      allOpt.value = "__all__";
      isolateSelect.appendChild(allOpt);
    }
    list.forEach((name) => {
      const opt = makeEl("option", "", "<" + name + ">");
      opt.value = name;
      isolateSelect.appendChild(opt);
    });
    isolateSelect.value = current;
  }

  function buildSpanPayload(item) {
    return {
      file: item.sourceFile || "",
      line: item.line,
      column: item.column || 1,
      endLine: item.endLine || 0,
      endColumn: item.endColumn || 0,
    };
  }

  function buildCallSitePayload(item) {
    if (item && Number(item.callSiteLine || 0) > 0) {
      return {
        file: item.callSiteFile || item.sourceFile || "",
        line: item.callSiteLine,
        column: item.callSiteColumn || 1,
        endLine: item.callSiteEndLine || 0,
        endColumn: item.callSiteEndColumn || 0,
      };
    }
    return buildSpanPayload(item);
  }

  function hasExternalDefinition(item) {
    return Boolean(
      item &&
        Number(item.callSiteLine || 0) > 0 &&
        Number(item.line || 0) > 0 &&
        (item.sourceFile !== item.callSiteFile || item.line !== item.callSiteLine)
    );
  }

  function renderSelectedSummary(summaryEl, boxEl, sel, post) {
    clearEl(summaryEl);
    clearEl(boxEl);
    if (!sel) {
      summaryEl.textContent = "Click or inspect a widget on the canvas.";
      boxEl.textContent = "No selection";
      return;
    }
    const hasCall = hasExternalDefinition(sel);
    const displayLine = hasCall ? sel.callSiteLine : sel.line;
    const displayCol = hasCall ? (sel.callSiteColumn || 1) : (sel.column || 1);
    const loc = displayLine > 0 ? "L" + String(displayLine) + ":" + String(displayCol) : "";
    const scope = sel.component ? " <" + sel.component + ">" : "";
    const idTxt = sel.id ? "#" + sel.id : "";
    summaryEl.appendChild(makeEl("div", "", "<" + sel.tag + idTxt + "> " + scope + " " + loc));
    if (Array.isArray(sel.classes) && sel.classes.length > 0) {
      summaryEl.appendChild(makeEl("div", "", "class: " + sel.classes.join(" ")));
    }
    if (Array.isArray(sel.bindings) && sel.bindings.length > 0) {
      summaryEl.appendChild(makeEl("div", "", "bind: " + sel.bindings.join(", ")));
    }
    if (sel.line > 0 && post) {
      const actions = makeEl("div", "selected-actions", null);
      if (hasCall) {
        const callBtn = makeEl("button", "tool-btn", "Go to Call Site");
        callBtn.type = "button";
        callBtn.addEventListener("click", () => post("jumpToSource", buildCallSitePayload(sel)));
        actions.appendChild(callBtn);
        const defBtn = makeEl("button", "tool-btn", "Go to Definition (F12)");
        defBtn.type = "button";
        defBtn.addEventListener("click", () => post("jumpToSource", buildSpanPayload(sel)));
        actions.appendChild(defBtn);
      } else {
        const jumpBtn = makeEl("button", "tool-btn", "Go to Source");
        jumpBtn.type = "button";
        jumpBtn.addEventListener("click", () => post("jumpToSource", buildSpanPayload(sel)));
        actions.appendChild(jumpBtn);
      }
      summaryEl.appendChild(actions);
    }
    const bm = sel.boxModel || {};
    const c = bm.content || [0, 0, 0, 0];
    const p = bm.paddingEdges || [0, 0, 0, 0];
    const m = bm.marginEdges || [0, 0, 0, 0];
    const st = sel.style || {};
    boxEl.appendChild(
      makeEl("div", "", "size: " + Math.round(c[2]) + "x" + Math.round(c[3]) + " (" + (st.display || "block") + ")")
    );
    boxEl.appendChild(makeEl("div", "", "pad: " + p.map(Math.round).join(" / ")));
    boxEl.appendChild(makeEl("div", "", "margin: " + m.map(Math.round).join(" / ")));
    boxEl.appendChild(makeEl("div", "", "opacity: " + String(st.opacity != null ? st.opacity : 1) + " font: " + String(st.fontSize || 16) + "px"));
  }

  function renderVisualTree(listEl, rows, post, send) {
    clearEl(listEl);
    (Array.isArray(rows) ? rows : []).forEach((row) => {
      const cls = "tree-row" + (row.selected ? " selected" : "");
      const item = makeEl("div", cls, null);
      item.style.paddingLeft = String(6 + Math.min(8, Number(row.depth || 0)) * 10) + "px";
      const labelTxt = "<" + row.tag + ">" + (row.id ? "#" + row.id : "") + (row.component ? " [" + row.component + "]" : "");
      item.appendChild(makeEl("span", "", labelTxt));
      const treeLine = row.callSiteLine > 0 ? row.callSiteLine : row.line;
      item.appendChild(makeEl("span", "tree-loc", treeLine > 0 ? ":" + String(treeLine) : ""));
      if (hasExternalDefinition(row)) {
        item.title = "Click: highlight call site · Double-click / F12: open component definition";
      }
      item.addEventListener("click", () => {
        send({ cmd: "selectNode", pathKey: row.pathKey });
        if (treeLine > 0) {
          post("syncSource", Object.assign({ preserveFocus: true }, buildCallSitePayload(row)));
        }
      });
      item.addEventListener("dblclick", () => {
        if (row.line > 0) {
          post("jumpToSource", buildSpanPayload(row));
        }
      });
      listEl.appendChild(item);
    });
  }

  function createFieldControl(f, send) {
    if (f.kind === "bool") {
      const wrap = makeEl("label", "", " Toggle ");
      const cb = document.createElement("input");
      cb.type = "checkbox";
      cb.checked = String(f.value).toLowerCase() === "true";
      cb.disabled = !f.writable;
      cb.addEventListener("change", () => {
        send({ cmd: "mutateField", path: f.name, kind: "bool", value: String(cb.checked) });
      });
      wrap.prepend(cb);
      return wrap;
    }
    if (f.kind === "list") {
      const bar = makeEl("div", "toolbar-group", null);
      const len = f.listLen != null ? f.listLen : 0;
      bar.appendChild(makeEl("span", "pill", "len: " + String(len)));
      if (f.writable) {
        const addBtn = makeEl("button", "tool-btn", "+");
        const popBtn = makeEl("button", "tool-btn", "-");
        addBtn.addEventListener("click", () => send({ cmd: "pushListItem", path: f.name }));
        popBtn.addEventListener("click", () => send({ cmd: "popListItem", path: f.name }));
        bar.appendChild(addBtn);
        bar.appendChild(popBtn);
      }
      return bar;
    }
    if (Array.isArray(f.options) && f.options.length > 0 && f.options.length <= 6) {
      const pills = makeEl("div", "option-pills", null);
      f.options.forEach((opt) => {
        const b = makeEl("button", "tool-btn" + (String(f.value) === opt ? " active" : ""), opt);
        b.type = "button";
        b.addEventListener("click", () => {
          send({ cmd: "mutateField", path: f.name, kind: "string", value: opt });
        });
        pills.appendChild(b);
      });
      return pills;
    }
    if (Array.isArray(f.options) && f.options.length > 6) {
      const sel = document.createElement("select");
      const curVal = f.value != null ? String(f.value) : "";
      if (!f.options.includes(curVal)) {
        const extra = makeEl("option", "", curVal === "" ? "(none)" : curVal);
        extra.value = curVal;
        sel.appendChild(extra);
      }
      f.options.forEach((opt) => {
        const o = makeEl("option", "", opt);
        o.value = opt;
        sel.appendChild(o);
      });
      sel.value = curVal;
      sel.addEventListener("change", () => {
        send({ cmd: "mutateField", path: f.name, kind: "string", value: sel.value });
      });
      return sel;
    }
    const input = makeEl("input", "field-input", null);
    input.type = "text";
    input.value = f.value != null ? String(f.value) : "";
    input.disabled = !f.writable;
    const commit = () => send({ cmd: "mutateField", path: f.name, kind: f.kind, value: input.value });
    input.addEventListener("change", commit);
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") commit();
    });
    return input;
  }

  function renderFieldsList(listEl, fields, send) {
    clearEl(listEl);
    const items = Array.isArray(fields) ? fields : [];
    if (items.length === 0) {
      listEl.appendChild(makeEl("div", "studio-card", "No reactive fields registered."));
      return;
    }
    items.forEach((f) => {
      const row = makeEl("div", "field-row", null);
      const head = makeEl("div", "field-head", null);
      head.appendChild(makeEl("strong", "", f.name));
      head.appendChild(makeEl("span", "tree-loc", f.kind + " / " + f.role));
      row.appendChild(head);
      row.appendChild(createFieldControl(f, send));
      listEl.appendChild(row);
    });
  }

  function renderActionsList(listEl, actions, send) {
    clearEl(listEl);
    const items = Array.isArray(actions) ? actions : [];
    if (items.length === 0) {
      listEl.appendChild(makeEl("div", "studio-card", "No zero-arg actions discovered."));
      return;
    }
    items.forEach((act) => {
      const btn = makeEl("button", "tool-btn", act + "()");
      btn.type = "button";
      btn.addEventListener("click", () => send({ cmd: "invokeAction", path: act }));
      listEl.appendChild(btn);
    });
  }

  const RENDER_SCALE_DEBOUNCE_MS = 180;
  const VISUAL_COMMIT_FALLBACK_MS = 120;
  const HEX_COLOR_RE = /^#[0-9a-f]{6}$/;

  function isPanelFit(state) {
    return (state.preset === "panel-fit" || Boolean(state.panelFitPinned)) && state.deviceFrame === "none";
  }

  function syncCanvasBgControls(els, state) {
    const raw = String(state.canvasBg || "checker").trim().toLowerCase() || "checker";
    const isHex = HEX_COLOR_RE.test(raw);
    if (els.canvasBgSelect) {
      els.canvasBgSelect.value = isHex ? "custom" : raw;
    }
    if (els.canvasBgColor && isHex) {
      els.canvasBgColor.value = raw;
    }
    if (els.canvas && els.canvas.classList) {
      els.canvas.classList.toggle("bg-checker", raw === "checker");
      els.canvas.classList.toggle("scheme-dark", Boolean(state.schemeDark));
      els.canvas.classList.toggle("bg-theme-m3", state.resolvedTheme === "material3-expressive");
      els.canvas.classList.toggle("bg-theme-tw", state.resolvedTheme === "tailwind");
      els.canvas.classList.toggle("bg-theme-lg", state.resolvedTheme === "liquid-glass");
    }
  }

  function syncInspectorBadge(els, state) {
    const badge = els.inspectorBadge;
    if (!badge) return;
    const sel = state.lastSelected;
    const border = sel && sel.boxModel && Array.isArray(sel.boxModel.border) ? sel.boxModel.border : null;
    if (state.interactionMode !== "design" || !state.guidesOn || !border) {
      badge.hidden = true;
      return;
    }
    const cam = state.cam || { zoom: 1.0, panX: 0, panY: 0 };
    const rootComp = state.workbench && state.workbench.componentTag ? state.workbench.componentTag : null;
    const compSuffix = sel.component && sel.component !== rootComp ? " · [" + sel.component + "]" : "";
    const label = "<" + (sel.tag || "el") + ">" + compSuffix + " " + Math.round(border[2]) + "×" + Math.round(border[3]);
    badge.textContent = label;
    const tx = cam.panX + border[0] * cam.zoom;
    const ty = cam.panY + border[1] * cam.zoom;
    const th = border[3] * cam.zoom;
    const stageW = (els.stage && Number(els.stage.clientWidth) > 0) ? Number(els.stage.clientWidth) : state.width;
    const stageH = (els.stage && Number(els.stage.clientHeight) > 0) ? Number(els.stage.clientHeight) : state.height;
    const estW = Math.min(Math.max(64, label.length * 6.8 + 16), Math.max(64, stageW - 8));
    const badgeH = 22;
    const bx = Math.round(clampNum(tx, 4, Math.max(4, stageW - estW - 4)));
    let by = ty - badgeH - 3;
    if (by < 4) {
      by = ty + th + 4;
    }
    if (by + badgeH > stageH - 4) {
      by = Math.max(4, stageH - badgeH - 4);
    }
    badge.style.transform = "translate3d(" + bx + "px, " + Math.round(by) + "px, 0)";
    badge.hidden = false;
  }

  function getArtboardDims(els, state) {
    const aw = Math.max(1, Number(state.width || 900));
    const ah = Math.max(1, Number(state.height || 600));
    return { aw, ah };
  }

  function syncCanvasLogicalSize(els, state) {
    if (!els.canvas) return;
    const { aw, ah } = getArtboardDims(els, state);
    const wPx = String(Math.round(aw)) + "px";
    const hPx = String(Math.round(ah)) + "px";
    if (els.canvas.style.width !== wPx) els.canvas.style.width = wPx;
    if (els.canvas.style.height !== hPx) els.canvas.style.height = hPx;
  }

  function updatePixelInspectClass(els, state) {
    if (!els.canvas) return;
    const dpr = typeof window !== "undefined" && Number(window.devicePixelRatio) > 0 ? Number(window.devicePixelRatio) : 1.0;
    const effectiveZoom = (state.cam ? state.cam.zoom : state.zoom) * dpr;
    const overSampled = effectiveZoom > Math.max(1.0, Number(state.renderScale || 1.0)) + 0.05;
    els.canvas.classList.toggle("pixel-inspect", overSampled);
  }

  function scheduleRenderScaleSync(state, send, camLib, immediate) {
    if (!state.hasSyncedOnce) return;
    if (!camLib || typeof camLib.computeDesiredRenderScale !== "function") return;
    const dpr = typeof window !== "undefined" && Number(window.devicePixelRatio) > 0 ? Number(window.devicePixelRatio) : 1.0;
    const desired = camLib.computeDesiredRenderScale(
      state.cam ? state.cam.zoom : state.zoom,
      dpr,
      state.width,
      state.height
    );
    if (state.renderScaleTimer) {
      clearTimeout(state.renderScaleTimer);
      state.renderScaleTimer = null;
    }
    if (Math.abs(desired - state.sentRenderScale) < 0.01) return;
    const flush = () => {
      state.renderScaleTimer = null;
      if (Math.abs(desired - state.sentRenderScale) < 0.01) return;
      state.sentRenderScale = desired;
      send({ cmd: "setRenderScale", scale: desired });
    };
    if (immediate) flush();
    else state.renderScaleTimer = setTimeout(flush, RENDER_SCALE_DEBOUNCE_MS);
  }

  function applyCameraTransform(els, state, immediateScale) {
    const cam = state.cam;
    state.zoom = cam.zoom;
    if (els.artboardFrame) {
      els.artboardFrame.style.transform =
        "translate3d(" + cam.panX.toFixed(2) + "px, " + cam.panY.toFixed(2) + "px, 0) scale(" + cam.zoom.toFixed(4) + ")";
    }
    if (els.btnZoomReset) {
      els.btnZoomReset.textContent = String(Math.round(cam.zoom * 100)) + "%";
    }
    if (els.btnZoomFit) {
      els.btnZoomFit.classList.toggle("active", Boolean(cam.fitMode));
    }
    updatePixelInspectClass(els, state);
    syncInspectorBadge(els, state);
    if (state.onRenderScaleNeeded) state.onRenderScaleNeeded(Boolean(immediateScale));
  }

  function maxFitZoomFor(_workbench) {
    return 1.0;
  }

  function fitCameraToStage(els, state, camLib) {
    if (!camLib) return;
    const panelFit = isPanelFit(state);
    if (els.stage && els.stage.classList) {
      els.stage.classList.toggle("panel-fit-mode", panelFit);
    }
    const sw = els.stage ? els.stage.clientWidth : state.width;
    const sh = els.stage ? els.stage.clientHeight : state.height;
    const { aw, ah } = getArtboardDims(els, state);
    state.cam = camLib.computeFitCamera(sw, sh, aw, ah, panelFit ? 0 : undefined, maxFitZoomFor(state.workbench));
    applyCameraTransform(els, state, true);
  }

  function commitVisualState(els, state, camLib) {
    if (state.pendingCommitTimer) {
      clearTimeout(state.pendingCommitTimer);
      state.pendingCommitTimer = null;
    }
    const pending = state.pendingVisualCommit;
    if (!pending) return;
    state.pendingVisualCommit = null;
    state.width = pending.width;
    state.height = pending.height;
    if (Number.isFinite(pending.renderScale) && pending.renderScale >= 1.0) {
      state.renderScale = pending.renderScale;
    }
    syncCanvasLogicalSize(els, state);
    updatePixelInspectClass(els, state);
    if (pending.fitNeeded && state.cam.fitMode) {
      fitCameraToStage(els, state, camLib);
    } else {
      syncInspectorBadge(els, state);
    }
  }

  function resetCameraActualSize(els, state, camLib) {
    if (!camLib) return;
    const sw = els.stage ? els.stage.clientWidth : state.width;
    const sh = els.stage ? els.stage.clientHeight : state.height;
    const { aw, ah } = getArtboardDims(els, state);
    state.cam = camLib.computeCenteredCamera(sw, sh, aw, ah, 1.0);
    applyCameraTransform(els, state, true);
  }

  function zoomCameraAtClientPoint(els, state, camLib, clientX, clientY, factor) {
    if (!camLib || !els.stage) return;
    const rect = els.stage.getBoundingClientRect();
    state.cam = camLib.zoomAtPoint(state.cam, clientX - rect.left, clientY - rect.top, factor);
    applyCameraTransform(els, state, false);
  }

  function createStudioController(post, onRequestPanelFit) {
    const camLib = window.__KRUI_CAMERA__;
    const els = {
      stage: byId("stage"),
      artboardFrame: byId("artboard-frame"),
      canvas: byId("krui-canvas"),
      presetSelect: byId("preset-select"),
      uiThemeSelect: byId("ui-theme-select"),
      canvasBgSelect: byId("canvas-bg-select"),
      canvasBgColor: byId("canvas-bg-color"),
      inspectorBadge: byId("inspector-badge"),
      btnZoomOut: byId("btn-zoom-out"),
      btnZoomReset: byId("btn-zoom-reset"),
      btnZoomIn: byId("btn-zoom-in"),
      btnZoomFit: byId("btn-zoom-fit"),
      btnStudio: byId("btn-studio"),
      drawer: byId("studio-drawer"),
      tabInspector: byId("tab-inspector"),
      tabState: byId("tab-state"),
      tabWidgets: byId("tab-widgets"),
      paneInspector: byId("pane-inspector"),
      paneState: byId("pane-state"),
      paneWidgets: byId("pane-widgets"),
      meta: byId("studio-meta"),
      summary: byId("studio-selected-summary"),
      boxModel: byId("studio-box-model"),
      tree: byId("studio-visual-tree"),
      fields: byId("studio-fields-list"),
      actions: byId("studio-actions-list"),
      wbBar: byId("component-workbench-bar"),
      wbTagLabel: byId("wb-tag-label"),
      wbSizeLabel: byId("wb-size-label"),
      wbSplitBtn: byId("wb-split-btn"),
      wbHostSelect: byId("wb-host-select"),
      wbUsageCode: byId("wb-usage-code"),
      btnCopyUsage: byId("btn-copy-usage"),
      btnInsertUsage: byId("btn-insert-usage"),
      btnResetState: byId("btn-reset-state"),
      widgetSearch: byId("widget-search"),
      widgetGroups: byId("widget-groups"),
      widgetList: byId("widget-catalog-list"),
    };
    const initCfg = typeof window !== "undefined" && window.__KRUI_INIT__ ? window.__KRUI_INIT__ : {};
    const state = {
      preset: "panel-fit",
      panelFitPinned: true,
      deviceFrame: "none",
      canvasBg: String(initCfg.canvasBg || "checker").trim().toLowerCase() || "checker",
      resolvedTheme: null,
      schemeDark: false,
      interactionMode: "design",
      guidesOn: true,
      width: 900,
      height: 600,
      zoom: 1.0,
      renderScale: 1.0,
      sentRenderScale: 1.0,
      renderScaleTimer: null,
      onRenderScaleNeeded: null,
      cam: { zoom: 1.0, panX: 0, panY: 0, fitMode: true },
      isSynthetic: false,
      pickMode: false,
      pendingCanvasPickSync: false,
      hasSyncedOnce: false,
      hasPaintedFirstFrame: false,
      pendingVisualCommit: null,
      pendingCommitTimer: null,
      bgInputTimer: null,
      lastSelected: null,
      workbench: null,
      widgetCatalog: [],
      widgetGroupFilter: "All",
      drawerUserToggled: false,
    };
    function send(payload) {
      post("studioCmd", { payload });
    }
    function syncResponsiveDrawer() {
      if (state.drawerUserToggled || !els.drawer) return;
      const vw = typeof window !== "undefined" ? Number(window.innerWidth) : 0;
      if (!Number.isFinite(vw) || vw <= 0) return;
      const shouldCollapse = vw < 780;
      els.drawer.classList.toggle("collapsed", shouldCollapse);
      if (els.btnStudio) els.btnStudio.classList.toggle("active", !shouldCollapse);
    }
    state.onRenderScaleNeeded = (immediate) => scheduleRenderScaleSync(state, send, camLib, immediate);
    bindToolbarControls(els, state, send, onRequestPanelFit, camLib, post);
    syncResponsiveDrawer();
    syncCanvasBgControls(els, state);
    syncCanvasLogicalSize(els, state);
    fitCameraToStage(els, state, camLib);
    return {
      send,
      hasSyncedOnce: () => state.hasSyncedOnce,
      flushVisualCommitForFrame: (physW, physH) => {
        if (!state.pendingVisualCommit) return;
        const p = state.pendingVisualCommit;
        if (!state.hasPaintedFirstFrame || (Math.abs(physW - p.expectedPhysW) <= 2 && Math.abs(physH - p.expectedPhysH) <= 2)) {
          commitVisualState(els, state, camLib);
        }
      },
      matchesPendingScale: (physW, physH) => {
        const expW = Math.round(state.width * state.renderScale);
        const expH = Math.round(state.height * state.renderScale);
        return Math.abs(physW - expW) <= 2 && Math.abs(physH - expH) <= 2;
      },
      onFirstFramePainted: () => {
        state.hasPaintedFirstFrame = true;
      },
      setInteractionOverlay: (mode, guidesOn) => {
        state.interactionMode = mode === "run" ? "run" : "design";
        state.guidesOn = Boolean(guidesOn);
        syncInspectorBadge(els, state);
      },
      markCanvasPickPending: () => {
        state.pendingCanvasPickSync = true;
      },
      jumpToSelectedDefinition: () => {
        if (state.lastSelected && state.lastSelected.line > 0) {
          post("jumpToSource", buildSpanPayload(state.lastSelected));
          return true;
        }
        return false;
      },
      isCustomPreset: () => state.preset !== "panel-fit" && !state.panelFitPinned,
      isPanelFit: () => isPanelFit(state),
      setWidgetCatalog: (items) => {
        state.widgetCatalog = Array.isArray(items) ? items : [];
        renderWidgetCatalog(els, state, post);
      },
      getZoom: () => state.cam.zoom,
      getLogicalDims: () => getArtboardDims(els, state),
      getRenderScale: () => state.renderScale,
      syncRenderScaleNow: () => scheduleRenderScaleSync(state, send, camLib, true),
      fitToStage: () => fitCameraToStage(els, state, camLib),
      resetToActualSize: () => resetCameraActualSize(els, state, camLib),
      zoomAtClientPoint: (cx, cy, factor) => zoomCameraAtClientPoint(els, state, camLib, cx, cy, factor),
      panBy: (dx, dy) => {
        if (!camLib) return;
        state.cam = camLib.panBy(state.cam, dx, dy);
        applyCameraTransform(els, state);
      },
      onArtboardSizeChanged: (w, h) => {
        const changed = (w > 0 && w !== state.width) || (h > 0 && h !== state.height);
        if (w > 0) state.width = w;
        if (h > 0) state.height = h;
        syncCanvasLogicalSize(els, state);
        if (changed && state.cam.fitMode) fitCameraToStage(els, state, camLib);
        else if (changed) scheduleRenderScaleSync(state, send, camLib, false);
      },
      onStageResized: () => {
        syncResponsiveDrawer();
        if (state.cam.fitMode) fitCameraToStage(els, state, camLib);
      },
      setDeviceFrame: (slug) => {
        state.deviceFrame = slug || "none";
        if (els.stage && els.stage.classList) {
          els.stage.classList.toggle("panel-fit-mode", isPanelFit(state));
        }
      },
      sync: (msg) => applyStudioSync(els, state, msg, post, send, camLib),
    };
  }

  function bindToolbarControls(els, state, send, onRequestPanelFit, camLib, post) {
    if (els.presetSelect) {
      els.presetSelect.addEventListener("change", () => {
        const slug = els.presetSelect.value;
        if (slug === "panel-fit") {
          state.panelFitPinned = true;
          state.preset = "panel-fit";
          if (onRequestPanelFit) onRequestPanelFit();
          const w = Math.max(240, Math.min(1920, Math.floor(els.stage ? els.stage.clientWidth : 900)));
          const h = Math.max(200, Math.min(1200, Math.floor(els.stage ? els.stage.clientHeight : 600)));
          send({ cmd: "setCustomSize", width: w, height: h });
        } else {
          state.panelFitPinned = false;
          state.preset = slug;
          send({ cmd: "setPreset", slug });
        }
      });
    }
    if (els.uiThemeSelect) {
      els.uiThemeSelect.addEventListener("change", () => {
        send({ cmd: "setTheme", slug: els.uiThemeSelect.value || "auto" });
      });
    }
    if (els.canvasBgSelect) {
      els.canvasBgSelect.addEventListener("change", () => {
        const val = els.canvasBgSelect.value || "checker";
        const bg = val === "custom" ? ((els.canvasBgColor && els.canvasBgColor.value) || "#242936") : val;
        state.canvasBg = String(bg).toLowerCase();
        syncCanvasBgControls(els, state);
        send({ cmd: "setCanvasBg", bg: state.canvasBg });
      });
    }
    if (els.canvasBgColor) {
      const sendCustomBg = (immediate) => {
        const bg = String(els.canvasBgColor.value || "#242936").toLowerCase();
        state.canvasBg = bg;
        syncCanvasBgControls(els, state);
        if (state.bgInputTimer) {
          clearTimeout(state.bgInputTimer);
          state.bgInputTimer = null;
        }
        if (immediate) {
          send({ cmd: "setCanvasBg", bg });
        } else {
          state.bgInputTimer = setTimeout(() => {
            state.bgInputTimer = null;
            send({ cmd: "setCanvasBg", bg });
          }, 40);
        }
      };
      els.canvasBgColor.addEventListener("input", () => sendCustomBg(false));
      els.canvasBgColor.addEventListener("change", () => sendCustomBg(true));
    }
    const step = camLib ? camLib.ZOOM_STEP_FACTOR : 1.25;
    if (els.btnZoomOut) {
      els.btnZoomOut.addEventListener("click", () => {
        if (!camLib || !els.stage) return;
        const r = els.stage.getBoundingClientRect();
        zoomCameraAtClientPoint(els, state, camLib, r.left + r.width * 0.5, r.top + r.height * 0.5, 1 / step);
      });
    }
    if (els.btnZoomIn) {
      els.btnZoomIn.addEventListener("click", () => {
        if (!camLib || !els.stage) return;
        const r = els.stage.getBoundingClientRect();
        zoomCameraAtClientPoint(els, state, camLib, r.left + r.width * 0.5, r.top + r.height * 0.5, step);
      });
    }
    if (els.btnZoomReset) {
      els.btnZoomReset.addEventListener("click", () => resetCameraActualSize(els, state, camLib));
    }
    if (els.btnZoomFit) {
      els.btnZoomFit.addEventListener("click", () => fitCameraToStage(els, state, camLib));
    }
    if (els.btnStudio && els.drawer) {
      els.btnStudio.addEventListener("click", () => {
        state.drawerUserToggled = true;
        const collapsed = els.drawer.classList.toggle("collapsed");
        els.btnStudio.classList.toggle("active", !collapsed);
      });
    }
    if (els.tabInspector && els.tabState) {
      els.tabInspector.addEventListener("click", () => switchTab(els, "inspector"));
      els.tabState.addEventListener("click", () => switchTab(els, "state"));
    }
    if (els.tabWidgets) {
      els.tabWidgets.addEventListener("click", () => {
        switchTab(els, "widgets");
        if (state.widgetCatalog.length === 0) post("requestWidgetCatalog", {});
      });
    }
    if (els.btnCopyUsage) {
      els.btnCopyUsage.addEventListener("click", () => {
        if (state.workbench && state.workbench.usageSnippet) {
          post("copyUsage", { text: state.workbench.usageSnippet });
        }
      });
    }
    if (els.btnInsertUsage) {
      els.btnInsertUsage.addEventListener("click", () => {
        if (state.workbench && state.workbench.usageSnippet) {
          post("insertSnippet", { text: state.workbench.usageSnippet });
        }
      });
    }
    if (els.btnResetState) {
      els.btnResetState.addEventListener("click", () => send({ cmd: "resetState" }));
    }
    if (els.wbSplitBtn) {
      els.wbSplitBtn.addEventListener("click", () => {
        const next = !(state.workbench && state.workbench.themeSplit);
        send({ cmd: "setMatrixThemeSplit", enabled: next });
      });
    }
    if (els.wbHostSelect) {
      els.wbHostSelect.addEventListener("change", () => {
        const file = els.wbHostSelect.value || null;
        send({ cmd: "setHostPreview", file });
      });
    }
    document.querySelectorAll(".wb-mode-btn").forEach((btn) => {
      btn.addEventListener("click", () => send({ cmd: "setWorkbenchMode", mode: btn.dataset.mode || "fit" }));
    });
    document.querySelectorAll(".wb-width-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        const raw = btn.dataset.width;
        send({ cmd: "setContainerWidth", width: raw ? Number(raw) : null });
      });
    });
    if (els.widgetSearch) {
      els.widgetSearch.addEventListener("input", () => renderWidgetCatalog(els, state, post));
    }
  }

  function switchTab(els, tab) {
    els.tabInspector.classList.toggle("active", tab === "inspector");
    els.tabState.classList.toggle("active", tab === "state");
    if (els.tabWidgets) els.tabWidgets.classList.toggle("active", tab === "widgets");
    els.paneInspector.classList.toggle("active", tab === "inspector");
    els.paneState.classList.toggle("active", tab === "state");
    if (els.paneWidgets) els.paneWidgets.classList.toggle("active", tab === "widgets");
  }

  function syncWorkbenchBar(els, state) {
    const wb = state.workbench;
    if (!els.wbBar) return;
    if (!wb || !wb.isStandalone) {
      els.wbBar.hidden = true;
      return;
    }
    els.wbBar.hidden = false;
    if (els.wbTagLabel) els.wbTagLabel.textContent = wb.componentTag ? "<" + wb.componentTag + ">" : "widget";
    if (els.wbSizeLabel) els.wbSizeLabel.textContent = String(state.width) + "x" + String(state.height) + " px";
    document.querySelectorAll(".wb-mode-btn").forEach((b) => {
      b.classList.toggle("active", b.dataset.mode === wb.mode);
    });
    document.querySelectorAll(".wb-width-btn").forEach((b) => {
      const target = b.dataset.width ? Number(b.dataset.width) : null;
      b.classList.toggle("active", target === (wb.containerWidth || null));
    });
    if (els.wbSplitBtn) {
      els.wbSplitBtn.classList.toggle("active", Boolean(wb.themeSplit));
    }
    if (els.wbHostSelect) {
      const hosts = Array.isArray(wb.hosts) ? wb.hosts : [];
      els.wbHostSelect.hidden = hosts.length === 0;
      clearEl(els.wbHostSelect);
      hosts.forEach((h) => {
        const opt = makeEl("option", "", h.label);
        opt.value = h.file;
        els.wbHostSelect.appendChild(opt);
      });
      if (wb.activeHost) els.wbHostSelect.value = wb.activeHost;
    }
    if (els.wbUsageCode) {
      els.wbUsageCode.textContent = wb.usageSnippet || "--";
    }
  }

  function renderWidgetCatalog(els, state, post) {
    if (!els.widgetList || !els.widgetGroups) return;
    const all = state.widgetCatalog || [];
    const groups = ["All"];
    all.forEach((w) => {
      if (w.group && !groups.includes(w.group)) groups.push(w.group);
    });
    clearEl(els.widgetGroups);
    groups.forEach((g) => {
      const b = makeEl("button", "tool-btn" + (state.widgetGroupFilter === g ? " active" : ""), g);
      b.type = "button";
      b.addEventListener("click", () => {
        state.widgetGroupFilter = g;
        renderWidgetCatalog(els, state, post);
      });
      els.widgetGroups.appendChild(b);
    });
    const q = els.widgetSearch ? String(els.widgetSearch.value || "").trim().toLowerCase() : "";
    const filtered = all.filter((w) => {
      if (state.widgetGroupFilter !== "All" && w.group !== state.widgetGroupFilter) return false;
      if (!q) return true;
      return String(w.tag || "").toLowerCase().includes(q) || String(w.structName || "").toLowerCase().includes(q);
    });
    clearEl(els.widgetList);
    if (filtered.length === 0) {
      els.widgetList.appendChild(makeEl("div", "studio-card", "No matching widgets."));
      return;
    }
    filtered.forEach((w) => {
      const card = makeEl("div", "widget-card", null);
      const head = makeEl("div", "widget-card-head", null);
      head.appendChild(makeEl("strong", "", "<" + w.tag + ">"));
      head.appendChild(makeEl("span", "tree-loc", w.group || ""));
      card.appendChild(head);
      const cheat = (w.props || []).map((p) => (p.staticStr ? p.name + '="..."' : p.name + "={...}")).join(" ");
      const emits = (w.emits || []).map((e) => "@" + e.name).join(" ");
      card.appendChild(makeEl("div", "widget-card-meta", (cheat + " " + emits).trim() || "(no props)"));
      const acts = makeEl("div", "widget-card-actions", null);
      if (w.htmlxPath) {
        const prevBtn = makeEl("button", "tool-btn", "Preview");
        prevBtn.type = "button";
        prevBtn.addEventListener("click", () => post("previewFile", { file: w.htmlxPath }));
        acts.appendChild(prevBtn);
      }
      const insBtn = makeEl("button", "tool-btn", "Insert");
      insBtn.type = "button";
      insBtn.addEventListener("click", () => post("insertSnippet", { text: w.scaffold || "<" + w.tag + " />" }));
      acts.appendChild(insBtn);
      card.appendChild(acts);
      els.widgetList.appendChild(card);
    });
  }

  function applyStudioSync(els, state, msg, post, send, camLib) {
    const art = msg.artboard || {};
    const nextW = Number(art.width || state.width);
    const nextH = Number(art.height || state.height);
    const dimsChanged = nextW !== state.width || nextH !== state.height;
    const rawScale = Number(art.renderScale);
    const nextScale = Number.isFinite(rawScale) && rawScale >= 1.0 ? rawScale : state.renderScale;
    const scaleChanged = Math.abs(nextScale - state.renderScale) > 0.01;
    const prevMaxZoom = maxFitZoomFor(state.workbench);
    state.isSynthetic = Boolean(msg.isSynthetic);
    state.pickMode = Boolean(msg.pickMode);
    state.lastSelected = msg.selected || null;
    state.workbench = msg.workbench || null;
    if (typeof msg.canvasBackground === "string" && msg.canvasBackground.length > 0) {
      state.canvasBg = msg.canvasBackground.toLowerCase();
    }
    state.resolvedTheme = typeof msg.resolvedTheme === "string" ? msg.resolvedTheme : null;
    if (typeof msg.effectiveColorScheme === "string") {
      state.schemeDark = msg.effectiveColorScheme === "dark";
    }
    syncCanvasBgControls(els, state);
    const fitCapChanged = maxFitZoomFor(state.workbench) !== prevMaxZoom;
    const wasFirstSync = !state.hasSyncedOnce;
    state.hasSyncedOnce = true;
    syncWorkbenchBar(els, state);
    if (els.presetSelect) syncPresetOptions(els.presetSelect, art, state);
    if (els.uiThemeSelect && typeof msg.theme === "string") {
      els.uiThemeSelect.value = msg.theme;
      const autoOpt = els.uiThemeSelect.querySelector('option[value="auto"]');
      if (autoOpt) {
        const labels = {
          "material3-expressive": "Material 3",
          tailwind: "Tailwind",
          "liquid-glass": "Glassmorphism",
        };
        const resolvedLabel =
          typeof msg.resolvedTheme === "string" && labels[msg.resolvedTheme]
            ? labels[msg.resolvedTheme]
            : "None";
        autoOpt.textContent = "Auto (" + resolvedLabel + ")";
      }
    }
    if (dimsChanged || scaleChanged || fitCapChanged || wasFirstSync) {
      state.pendingVisualCommit = {
        width: nextW,
        height: nextH,
        renderScale: nextScale,
        fitNeeded: Boolean((dimsChanged || fitCapChanged || wasFirstSync) && state.cam.fitMode),
        expectedPhysW: Math.round(nextW * nextScale),
        expectedPhysH: Math.round(nextH * nextScale),
      };
      if (state.pendingCommitTimer) clearTimeout(state.pendingCommitTimer);
      state.pendingCommitTimer = setTimeout(() => commitVisualState(els, state, camLib), VISUAL_COMMIT_FALLBACK_MS);
    } else {
      syncInspectorBadge(els, state);
    }
    if (wasFirstSync) {
      state.sentRenderScale = nextScale;
    } else if (dimsChanged && !state.cam.fitMode) {
      scheduleRenderScaleSync(state, send, camLib, false);
    }
    if (els.meta) {
      const mode = state.isSynthetic ? "Studio" : "Live";
      els.meta.textContent = mode + " R:" + String(msg.reloadCount || 0) + " P:" + String(msg.stylePatchCount || 0);
    }
    if (els.summary && els.boxModel) renderSelectedSummary(els.summary, els.boxModel, msg.selected, post);
    if (state.pendingCanvasPickSync) {
      state.pendingCanvasPickSync = false;
      if (msg.selected && (msg.selected.callSiteLine > 0 || msg.selected.line > 0)) {
        post("syncSource", Object.assign({ preserveFocus: true }, buildCallSitePayload(msg.selected)));
      }
    }
    if (els.tree) renderVisualTree(els.tree, msg.visualTree, post, send);
    if (els.fields) renderFieldsList(els.fields, msg.fields, send);
    if (els.actions) renderActionsList(els.actions, msg.actions, send);
  }

  window.__KRUI_STUDIO__ = { create: createStudioController };
})();
