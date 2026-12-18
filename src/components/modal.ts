// Confirmation dialogs with optional checkbox.

export interface ConfirmOptions {
  title: string;
  body: string;
  confirmText?: string;
  cancelText?: string;
  danger?: boolean;
  checkbox?: string;
}

export interface ConfirmResult {
  ok: boolean;
  checked: boolean;
}

export function confirmDialog(opts: ConfirmOptions): Promise<ConfirmResult> {
  return new Promise((resolve) => {
    const overlay = document.createElement("div");
    overlay.className = "modal-overlay";
    overlay.innerHTML = `
      <div class="modal" role="dialog" aria-modal="true">
        <h3 class="modal-title"></h3>
        <p class="modal-body"></p>
        ${opts.checkbox ? `<label class="modal-check"><input type="checkbox" id="modal-check-input"/><span></span></label>` : ""}
        <div class="modal-actions">
          <button class="btn btn-ghost" data-act="cancel"></button>
          <button class="btn ${opts.danger ? "btn-danger" : "btn-primary"}" data-act="ok"></button>
        </div>
      </div>`;
    (overlay.querySelector(".modal-title") as HTMLElement).textContent = opts.title;
    (overlay.querySelector(".modal-body") as HTMLElement).textContent = opts.body;
    if (opts.checkbox) {
      const span = overlay.querySelector(".modal-check span") as HTMLElement;
      span.textContent = opts.checkbox;
    }
    const cancelBtn = overlay.querySelector('[data-act="cancel"]') as HTMLButtonElement;
    const okBtn = overlay.querySelector('[data-act="ok"]') as HTMLButtonElement;
    cancelBtn.textContent = opts.cancelText ?? "✕";
    okBtn.textContent = opts.confirmText ?? "OK";

    const close = (result: ConfirmResult) => {
      overlay.classList.remove("open");
      setTimeout(() => overlay.remove(), 180);
      resolve(result);
    };
    okBtn.addEventListener("click", () => {
      const cb = overlay.querySelector<HTMLInputElement>("#modal-check-input");
      close({ ok: true, checked: cb?.checked ?? false });
    });
    cancelBtn.addEventListener("click", () => close({ ok: false, checked: false }));
    overlay.addEventListener("click", (e) => {
      if (e.target === overlay) close({ ok: false, checked: false });
    });
    overlay.addEventListener("keydown", (e) => {
      if (e.key === "Escape") close({ ok: false, checked: false });
    });

    overlay.classList.add("open");
    document.body.appendChild(overlay);
    okBtn.focus();
  });
}
