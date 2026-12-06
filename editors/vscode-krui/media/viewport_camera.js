(function (root, factory) {
  const api = factory();
  if (typeof module === "object" && module.exports) {
    module.exports = api;
  } else if (root) {
    root.__KRUI_CAMERA__ = api;
  }
})(typeof globalThis !== "undefined" ? globalThis : window, function () {
  "use strict";

  const MIN_ZOOM = 0.1;
  const MAX_ZOOM = 8.0;
  const ZOOM_WHEEL_SENSITIVITY = 0.0022;
  const ZOOM_STEP_FACTOR = 1.25;
  const FIT_PADDING_PX = 24;
  const PAN_DRAG_THRESHOLD_PX = 4;
  const MAX_WHEEL_DELTA_CLAMP = 240;
  const LINE_DELTA_PX = 16;
  const PAGE_DELTA_PX = 120;

  function clampZoom(z) {
    if (!Number.isFinite(z) || z <= 0) return 1.0;
    return Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, z));
  }

  function finiteOr(v, fallback) {
    return Number.isFinite(v) ? v : fallback;
  }

  function zoomAtPoint(cam, pivotX, pivotY, factor) {
    const prevZoom = clampZoom(cam && cam.zoom);
    const px = finiteOr(pivotX, 0);
    const py = finiteOr(pivotY, 0);
    const prevPanX = finiteOr(cam && cam.panX, 0);
    const prevPanY = finiteOr(cam && cam.panY, 0);
    const safeFactor = Number.isFinite(factor) && factor > 0 ? factor : 1.0;
    const nextZoom = clampZoom(prevZoom * safeFactor);
    const ratio = nextZoom / prevZoom;
    return {
      zoom: nextZoom,
      panX: px - (px - prevPanX) * ratio,
      panY: py - (py - prevPanY) * ratio,
      fitMode: false,
    };
  }

  function computeCenteredCamera(stageW, stageH, artW, artH, zoom) {
    const z = clampZoom(zoom);
    const sw = Math.max(0, finiteOr(stageW, 0));
    const sh = Math.max(0, finiteOr(stageH, 0));
    const aw = Math.max(1, finiteOr(artW, 1));
    const ah = Math.max(1, finiteOr(artH, 1));
    return {
      zoom: z,
      panX: Math.round((sw - aw * z) * 0.5),
      panY: Math.round((sh - ah * z) * 0.5),
      fitMode: false,
    };
  }

  function computeFitCamera(stageW, stageH, artW, artH, pad) {
    const padding = finiteOr(pad, FIT_PADDING_PX);
    const sw = Math.max(0, finiteOr(stageW, 0));
    const sh = Math.max(0, finiteOr(stageH, 0));
    const aw = Math.max(1, finiteOr(artW, 1));
    const ah = Math.max(1, finiteOr(artH, 1));
    const availW = Math.max(32, sw - padding * 2);
    const availH = Math.max(32, sh - padding * 2);
    const z = clampZoom(Math.min(1.0, availW / aw, availH / ah));
    const cam = computeCenteredCamera(sw, sh, aw, ah, z);
    cam.fitMode = true;
    return cam;
  }

  function panBy(cam, dx, dy) {
    return {
      zoom: clampZoom(cam && cam.zoom),
      panX: finiteOr(cam && cam.panX, 0) + finiteOr(dx, 0),
      panY: finiteOr(cam && cam.panY, 0) + finiteOr(dy, 0),
      fitMode: false,
    };
  }

  function wheelDeltaToZoomFactor(deltaY, deltaMode) {
    let raw = finiteOr(deltaY, 0);
    if (deltaMode === 1) raw *= LINE_DELTA_PX;
    else if (deltaMode === 2) raw *= PAGE_DELTA_PX;
    const clamped = Math.max(-MAX_WHEEL_DELTA_CLAMP, Math.min(MAX_WHEEL_DELTA_CLAMP, raw));
    return Math.exp(-clamped * ZOOM_WHEEL_SENSITIVITY);
  }

  return {
    MIN_ZOOM,
    MAX_ZOOM,
    ZOOM_WHEEL_SENSITIVITY,
    ZOOM_STEP_FACTOR,
    FIT_PADDING_PX,
    PAN_DRAG_THRESHOLD_PX,
    clampZoom,
    zoomAtPoint,
    computeCenteredCamera,
    computeFitCamera,
    panBy,
    wheelDeltaToZoomFactor,
  };
});
