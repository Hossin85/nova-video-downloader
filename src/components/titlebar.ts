// Custom window title bar: logo, name, settings button, min/max/close.
import { getCurrentWindow } from "@tauri-apps/api/window";
import { icon } from "./icons";
import { t } from "../i18n";
import logoUrl from "../assets/logo.png";

export function createTitlebar(onSettings: () => void): HTMLElement {
  const bar = document.createElement("header");
  bar.className = "titlebar";
  bar.innerHTML = `
    <div class="tb-brand" data-tauri-drag-region>
      <img class="tb-logo" src="${logoUrl}" alt="NOVA" draggable="false"/>
      <span class="tb-name" data-tauri-drag-region>NOVA</span>
    </div>
    <div class="tb-spacer" data-tauri-drag-region></div>
    <div class="tb-actions">
      <button class="tb-btn" id="tb-settings" title="${t("nav.settings")}">${icon("settings")}</button>
      <button class="tb-btn" id="tb-min" title="—">${icon("minimize")}</button>
      <button class="tb-btn" id="tb-max">${icon("maximize")}</button>
      <button class="tb-btn tb-close" id="tb-close">${icon("close")}</button>
    </div>`;

  const win = getCurrentWindow();
  (bar.querySelector("#tb-settings") as HTMLButtonElement).addEventListener("click", onSettings);
  (bar.querySelector("#tb-min") as HTMLButtonElement).addEventListener("click", () => void win.minimize());
  (bar.querySelector("#tb-max") as HTMLButtonElement).addEventListener("click", () => void win.toggleMaximize());
  (bar.querySelector("#tb-close") as HTMLButtonElement).addEventListener("click", () => void win.close());

  bar.addEventListener("dblclick", (e) => {
    const target = e.target as HTMLElement;
    if (target.closest(".tb-btn")) return;
    void win.toggleMaximize();
  });

  return bar;
}
