// Backend event subscriptions.
import { listen } from "@tauri-apps/api/event";
import type { UnlistenFn } from "@tauri-apps/api/event";
import type { CaptureRequest, DlEvent } from "./types";
import { store } from "./store";

export type ClipboardHandler = (url: string) => void;
export type SettingsHandler = () => void;

export interface CaptureHandlers {
  onCapture: (req: CaptureRequest) => void;
  onCaptureResolved: (requestId: string, action: string) => void;
}

let dlUnlisten: UnlistenFn | null = null;
let clipboardUnlisten: UnlistenFn | null = null;
let captureUnlisten: UnlistenFn | null = null;
let captureResolvedUnlisten: UnlistenFn | null = null;

export async function connectEvents(
  onClipboard: ClipboardHandler,
  _onSettings: SettingsHandler,
  capture?: CaptureHandlers,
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

  if (captureUnlisten) captureUnlisten();
  if (captureResolvedUnlisten) captureResolvedUnlisten();
  captureUnlisten = null;
  captureResolvedUnlisten = null;
  if (capture) {
    captureUnlisten = await listen<CaptureRequest>("nova://browser-capture", (event) => {
      capture.onCapture(event.payload);
    });
    captureResolvedUnlisten = await listen<{ requestId: string; action: string }>(
      "nova://browser-capture-resolved",
      (event) => {
        capture.onCaptureResolved(event.payload.requestId, event.payload.action);
      },
    );
  }
}
