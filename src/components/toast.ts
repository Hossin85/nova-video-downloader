// Toast notifications (in-app) + Windows system notifications.
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { icon } from "./icons";
import type { Settings } from "../services/types";

let container: HTMLElement | null = null;
let settings: Settings | null = null;

export function setNotificationSettings(s: Settings) {
  settings = s;
}

function ensureContainer(): HTMLElement {
  if (!container) {
    container = document.createElement("div");
    container.className = "toast-container";
    document.body.appendChild(container);
  }
  return container;
}

export function toast(kind: "success" | "error" | "info", message: string): void {
  const el = document.createElement("div");
  el.className = `toast toast-${kind}`;
  const iconName = kind === "success" ? "check" : kind === "error" ? "alert" : "info";
  el.innerHTML = `<span class="toast-icon">${icon(iconName)}</span><span class="toast-msg"></span>`;
  (el.querySelector(".toast-msg") as HTMLElement).textContent = message;
  ensureContainer().appendChild(el);
  requestAnimationFrame(() => el.classList.add("show"));
  setTimeout(() => {
    el.classList.remove("show");
    setTimeout(() => el.remove(), 300);
  }, 3600);
}

/** Windows system notification (respects the settings toggle). */
export async function systemNotify(title: string, body: string): Promise<void> {
  if (settings && !settings.notifications) return;
  try {
    let ok = await isPermissionGranted();
    if (!ok) ok = (await requestPermission()) === "granted";
    if (ok) sendNotification({ title, body });
  } catch {
    // notifications are best-effort
  }
}
