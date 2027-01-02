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

  function attachResizeHandle(handle, axisX, axisY, state, send) {
    if (!handle) return;
    handle.addEventListener("pointerdown", (e) => {
      e.preventDefault();
      e.stopPropagation();
      const startX = e.clientX;
      const startY = e.clientY;
      const startW = state.width;
      const startH = state.height;
      handle.setPointerCapture(e.pointerId);
      const onMove = (ev) => {
        const now = performance.now();
        if (now - state.lastResizeAt < 32) return;
        state.lastResizeAt = now;
        const scale = Math.max(0.1, state.cam ? state.cam.zoom : state.zoom);
        const w = axisX ? Math.round(clampNum(startW + (ev.clientX - startX) / scale, 240, 3840)) : startW;
        const h = axisY ? Math.round(clampNum(startH + (ev.clientY - startY) / scale, 200, 2160)) : startH;
        state.panelFitPinned = false;
        send({ cmd: "setCustomSize", width: w, height: h });
      };
      const onUp = (ev) => {
        handle.removeEventListener("pointermove", onMove);
        handle.removeEventListener("pointerup", onUp);
        const scale = Math.max(0.1, state.cam ? state.cam.zoom : state.zoom);
        const w = axisX ? Math.round(clampNum(startW + (ev.clientX - startX) / scale, 240, 3840)) : startW;
        const h = axisY ? Math.round(clampNum(startH + (ev.clientY - startY) / scale, 200, 2160)) : startH;
        state.panelFitPinned = false;
        send({ cmd: "setCustomSize", width: w, height: h });
      };
      handle.addEventListener("pointermove", onMove);
      handle.addEventListener("pointerup", onUp);
    });
  }

  const RENDER_SCALE_DEBOUNCE_MS = 140;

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
    if (state.onRenderScaleNeeded) state.onRenderScaleNeeded(Boolean(immediateScale));
  }

  function fitCameraToStage(els, state, camLib) {
    if (!camLib) return;
    const sw = els.stage ? els.stage.clientWidth : state.width;
    const sh = els.stage ? els.stage.clientHeight : state.height;
    const { aw, ah } = getArtboardDims(els, state);
    const maxZoom = state.workbench && state.workbench.isStandalone && state.workbench.mode === "fit" ? 2.0 : 1.0;
    state.cam = camLib.computeFitCamera(sw, sh, aw, ah, undefined, maxZoom);
    applyCameraTransform(els, state, true);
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
      handles: [byId("resize-right"), byId("resize-bottom"), byId("resize-corner")],
    };
    const state = {
      preset: "panel-fit",
      panelFitPinned: false,
      deviceFrame: "none",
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
      lastSelected: null,
      lastResizeAt: 0,
      workbench: null,
      widgetCatalog: [],
      widgetGroupFilter: "All",
    };
    function send(payload) {
      post("studioCmd", { payload });
    }
    state.onRenderScaleNeeded = (immediate) => scheduleRenderScaleSync(state, send, camLib, immediate);
    bindToolbarControls(els, state, send, onRequestPanelFit, camLib, post);
    attachResizeHandle(els.handles[0], true, false, state, send);
    attachResizeHandle(els.handles[1], false, true, state, send);
    attachResizeHandle(els.handles[2], true, true, state, send);
    fitCameraToStage(els, state, camLib);
    return {
      send,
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
      isWorkbenchFixed: () => Boolean(state.workbench && state.workbench.isStandalone && state.workbench.mode !== "full-page"),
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
        if (state.cam.fitMode) fitCameraToStage(els, state, camLib);
        else if (changed) scheduleRenderScaleSync(state, send, camLib, false);
      },
      onStageResized: () => {
        if (state.cam.fitMode) fitCameraToStage(els, state, camLib);
      },
      setDeviceFrame: (slug) => {
        state.deviceFrame = slug || "none";
        const show = state.deviceFrame === "none" ? "block" : "none";
        els.handles.forEach((h) => {
          if (h) h.style.display = show;
        });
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
          const w = Math.max(240, Math.min(1920, Math.floor((els.stage ? els.stage.clientWidth : 900) - 24)));
          const h = Math.max(200, Math.min(1200, Math.floor((els.stage ? els.stage.clientHeight : 600) - 24)));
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
    state.width = nextW;
    state.height = nextH;
    const rawScale = Number(art.renderScale);
    if (Number.isFinite(rawScale) && rawScale >= 1.0) {
      state.renderScale = rawScale;
    }
    state.isSynthetic = Boolean(msg.isSynthetic);
    state.pickMode = Boolean(msg.pickMode);
    state.lastSelected = msg.selected || null;
    state.workbench = msg.workbench || null;
    syncWorkbenchBar(els, state);
    syncCanvasLogicalSize(els, state);
    updatePixelInspectClass(els, state);
    if (els.presetSelect) syncPresetOptions(els.presetSelect, art, state);
    if (els.uiThemeSelect && typeof msg.theme === "string") {
      els.uiThemeSelect.value = msg.theme;
      const autoOpt = els.uiThemeSelect.querySelector('option[value="auto"]');
      if (autoOpt) {
        const labels = {
          "material3-expressive": "Material 3",
          tailwind: "Tailwind",
          "liquid-glass": "Liquid Glass",
        };
        const resolvedLabel =
          typeof msg.resolvedTheme === "string" && labels[msg.resolvedTheme]
            ? labels[msg.resolvedTheme]
            : "None";
        autoOpt.textContent = "Auto (" + resolvedLabel + ")";
      }
    }
    if (dimsChanged && state.cam.fitMode) {
      fitCameraToStage(els, state, camLib);
    } else if (dimsChanged) {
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
