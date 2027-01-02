"use strict";

function checkDedicatedPreviewGroup(tabGroups, previewColumn) {
  if (typeof previewColumn !== "number" || previewColumn < 1) {
    return "shared_or_invalid";
  }
  if (!tabGroups || !Array.isArray(tabGroups.all)) {
    return "shared_or_invalid";
  }
  const group = tabGroups.all.find((g) => g && g.viewColumn === previewColumn);
  if (!group || !Array.isArray(group.tabs) || group.tabs.length !== 1) {
    return "shared_or_invalid";
  }
  if (tabGroups.activeTabGroup && tabGroups.activeTabGroup.viewColumn !== previewColumn) {
    return "stale_active_group";
  }
  return "ready";
}

function resolveRevealColumn(previewColumn, activeEditorColumn, isVisible, explicit, viewColumnBeside) {
  const hasPreviewCol = typeof previewColumn === "number" && previewColumn >= 1;
  const sameColumn =
    hasPreviewCol && typeof activeEditorColumn === "number" && previewColumn === activeEditorColumn;
  if (explicit) {
    if (sameColumn) return viewColumnBeside;
    if (hasPreviewCol) return previewColumn;
    return viewColumnBeside;
  }
  if (hasPreviewCol && !sameColumn && isVisible === false) {
    return previewColumn;
  }
  return null;
}

function resolveTargetCodeViewColumn(
  visibleEditors,
  targetFs,
  normalizePathFn,
  previewColumn,
  lastCodeColumn,
  viewColumnEnum
) {
  const hasPreviewCol = typeof previewColumn === "number" && previewColumn >= 1;
  const editors = Array.isArray(visibleEditors) ? visibleEditors : [];
  const normTarget = normalizePathFn(targetFs);

  const existing = editors.find(
    (ed) =>
      ed &&
      ed.document &&
      normalizePathFn(ed.document.fileName) === normTarget &&
      typeof ed.viewColumn === "number" &&
      ed.viewColumn >= 1 &&
      (!hasPreviewCol || ed.viewColumn !== previewColumn)
  );
  if (existing) return existing.viewColumn;

  if (typeof lastCodeColumn === "number" && lastCodeColumn >= 1 && (!hasPreviewCol || lastCodeColumn !== previewColumn)) {
    return lastCodeColumn;
  }

  const anyOther = editors.find(
    (ed) =>
      ed &&
      typeof ed.viewColumn === "number" &&
      ed.viewColumn >= 1 &&
      (!hasPreviewCol || ed.viewColumn !== previewColumn)
  );
  if (anyOther) return anyOther.viewColumn;

  if (hasPreviewCol && previewColumn === viewColumnEnum.One) {
    return typeof viewColumnEnum.Two === "number" ? viewColumnEnum.Two : viewColumnEnum.Beside;
  }
  return viewColumnEnum.One;
}

module.exports = {
  checkDedicatedPreviewGroup,
  resolveRevealColumn,
  resolveTargetCodeViewColumn,
};
