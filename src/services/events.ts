// Backend event subscriptions.
import { listen } from "@tauri-apps/api/event";
import type { UnlistenFn } from "@tauri-apps/api/event";
import type { DlEvent } from "./types";
import { store } from "./store";

export type ClipboardHandler = (url: string) => void;
export type SettingsHandler = () => void;

let dlUnlisten: UnlistenFn | null = null;
let clipboardUnlisten: UnlistenFn | null = null;

export async function connectEvents(
  onClipboard: ClipboardHandler,
  _onSettings: SettingsHandler,
): Promise<void> {
  if (dlUnlisten) dlUnlisten();
  dlUnlisten = await listen<DlEvent>("nova://dl", (event) => {
    const ev = event.payload;
    if (ev.type === "conflict") {
      store.handleConflict(ev.id, ev.newPath, ev.existingPath);
    } else if (ev.type === "state") {
      // a conflict state may also arrive through the state channel
      if (ev.status === "conflict") store.handleConflict(ev.id, "", "");
    }
    store.handle(ev);
  });

  if (clipboardUnlisten) clipboardUnlisten();
  clipboardUnlisten = await listen<{ url: string }>("nova://clipboard", (event) => {
    onClipboard(event.payload.url);
  });
}
