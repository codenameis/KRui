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

  function renderSelectedSummary(summaryEl, boxEl, sel, post) {
    clearEl(summaryEl);
    clearEl(boxEl);
    if (!sel) {
      summaryEl.textContent = "Click or inspect a widget on the canvas.";
      boxEl.textContent = "No selection";
      return;
    }
    const loc = sel.line > 0 ? "L" + String(sel.line) + ":" + String(sel.column || 1) : "";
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
      const jumpBtn = makeEl("button", "tool-btn", "Go to Source");
      jumpBtn.type = "button";
      jumpBtn.addEventListener("click", () => post("jumpToSource", buildSpanPayload(sel)));
      actions.appendChild(jumpBtn);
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
      item.appendChild(makeEl("span", "tree-loc", row.line > 0 ? ":" + String(row.line) : ""));
      item.addEventListener("click", () => {
        send({ cmd: "selectNode", pathKey: row.pathKey });
        if (row.line > 0) {
          post("syncSource", Object.assign({ preserveFocus: true }, buildSpanPayload(row)));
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
        const scale = Math.max(0.25, state.zoom);
        const w = axisX ? Math.round(clampNum(startW + (ev.clientX - startX) / scale, 240, 3840)) : startW;
        const h = axisY ? Math.round(clampNum(startH + (ev.clientY - startY) / scale, 200, 2160)) : startH;
        state.panelFitPinned = false;
        send({ cmd: "setCustomSize", width: w, height: h });
      };
      const onUp = (ev) => {
        handle.removeEventListener("pointermove", onMove);
        handle.removeEventListener("pointerup", onUp);
        const scale = Math.max(0.25, state.zoom);
        const w = axisX ? Math.round(clampNum(startW + (ev.clientX - startX) / scale, 240, 3840)) : startW;
        const h = axisY ? Math.round(clampNum(startH + (ev.clientY - startY) / scale, 200, 2160)) : startH;
        state.panelFitPinned = false;
        send({ cmd: "setCustomSize", width: w, height: h });
      };
      handle.addEventListener("pointermove", onMove);
      handle.addEventListener("pointerup", onUp);
    });
  }

  function createStudioController(post, onRequestPanelFit) {
    const els = {
      stage: byId("stage"),
      artboardFrame: byId("artboard-frame"),
      presetSelect: byId("preset-select"),
      isolateSelect: byId("isolate-select"),
      btnZoomOut: byId("btn-zoom-out"),
      btnZoomReset: byId("btn-zoom-reset"),
      btnZoomIn: byId("btn-zoom-in"),
      btnStudio: byId("btn-studio"),
      drawer: byId("studio-drawer"),
      tabInspector: byId("tab-inspector"),
      tabState: byId("tab-state"),
      paneInspector: byId("pane-inspector"),
      paneState: byId("pane-state"),
      meta: byId("studio-meta"),
      summary: byId("studio-selected-summary"),
      boxModel: byId("studio-box-model"),
      tree: byId("studio-visual-tree"),
      fields: byId("studio-fields-list"),
      actions: byId("studio-actions-list"),
      handles: [byId("resize-right"), byId("resize-bottom"), byId("resize-corner")],
    };
    const state = {
      preset: "panel-fit",
      panelFitPinned: false,
      deviceFrame: "none",
      width: 900,
      height: 600,
      zoom: 1.0,
      isSynthetic: false,
      pickMode: false,
      pendingCanvasPickSync: false,
      lastResizeAt: 0,
    };
    function send(payload) {
      post("studioCmd", { payload });
    }
    bindToolbarControls(els, state, send, onRequestPanelFit);
    attachResizeHandle(els.handles[0], true, false, state, send);
    attachResizeHandle(els.handles[1], false, true, state, send);
    attachResizeHandle(els.handles[2], true, true, state, send);
    return {
      send,
      markCanvasPickPending: () => {
        state.pendingCanvasPickSync = true;
      },
      isCustomPreset: () => state.preset !== "panel-fit" && !state.panelFitPinned,
      setDeviceFrame: (slug) => {
        state.deviceFrame = slug || "none";
        const show = state.deviceFrame === "none" ? "block" : "none";
        els.handles.forEach((h) => {
          if (h) h.style.display = show;
        });
      },
      sync: (msg) => applyStudioSync(els, state, msg, post, send),
    };
  }

  function bindToolbarControls(els, state, send, onRequestPanelFit) {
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
    if (els.isolateSelect) {
      els.isolateSelect.addEventListener("change", () => {
        send({ cmd: "isolate", name: els.isolateSelect.value || "" });
      });
    }
    if (els.btnZoomOut) {
      els.btnZoomOut.addEventListener("click", () => {
        send({ cmd: "setZoom", zoom: clampNum(state.zoom - 0.15, 0.25, 4.0) });
      });
    }
    if (els.btnZoomIn) {
      els.btnZoomIn.addEventListener("click", () => {
        send({ cmd: "setZoom", zoom: clampNum(state.zoom + 0.15, 0.25, 4.0) });
      });
    }
    if (els.btnZoomReset) {
      els.btnZoomReset.addEventListener("click", () => send({ cmd: "resetView" }));
    }
    if (els.btnStudio && els.drawer) {
      els.btnStudio.addEventListener("click", () => {
        const collapsed = els.drawer.classList.toggle("collapsed");
        els.btnStudio.classList.toggle("active", !collapsed);
      });
    }
    if (els.tabInspector && els.tabState) {
      els.tabInspector.addEventListener("click", () => switchTab(els, true));
      els.tabState.addEventListener("click", () => switchTab(els, false));
    }
  }

  function switchTab(els, showInspector) {
    els.tabInspector.classList.toggle("active", showInspector);
    els.tabState.classList.toggle("active", !showInspector);
    els.paneInspector.classList.toggle("active", showInspector);
    els.paneState.classList.toggle("active", !showInspector);
  }

  function applyStudioSync(els, state, msg, post, send) {
    const art = msg.artboard || {};
    state.width = Number(art.width || state.width);
    state.height = Number(art.height || state.height);
    state.zoom = clampNum(Number(art.zoom || 1.0), 0.25, 4.0);
    state.isSynthetic = Boolean(msg.isSynthetic);
    state.pickMode = Boolean(msg.pickMode);
    if (els.presetSelect) syncPresetOptions(els.presetSelect, art, state);
    if (els.isolateSelect) syncIsolateOptions(els.isolateSelect, msg.components, art.isolated);
    if (els.btnZoomReset) els.btnZoomReset.textContent = String(Math.round(state.zoom * 100)) + "%";
    if (els.artboardFrame) {
      els.artboardFrame.style.transform = Math.abs(state.zoom - 1.0) > 0.01 ? "scale(" + state.zoom.toFixed(3) + ")" : "";
    }
    if (els.meta) {
      const mode = state.isSynthetic ? "Studio" : "Live";
      els.meta.textContent = mode + " R:" + String(msg.reloadCount || 0) + " P:" + String(msg.stylePatchCount || 0);
    }
    if (els.summary && els.boxModel) renderSelectedSummary(els.summary, els.boxModel, msg.selected, post);
    if (state.pendingCanvasPickSync) {
      state.pendingCanvasPickSync = false;
      if (msg.selected && msg.selected.line > 0) {
        post("syncSource", Object.assign({ preserveFocus: true }, buildSpanPayload(msg.selected)));
      }
    }
    if (els.tree) renderVisualTree(els.tree, msg.visualTree, post, send);
    if (els.fields) renderFieldsList(els.fields, msg.fields, send);
    if (els.actions) renderActionsList(els.actions, msg.actions, send);
  }

  window.__KRUI_STUDIO__ = { create: createStudioController };
})();
