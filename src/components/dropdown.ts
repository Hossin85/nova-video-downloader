// Custom styled dropdown (RTL-aware, keyboard friendly).

export interface DropdownItem {
  value: string;
  label: string;
  hint?: string;
  disabled?: boolean;
}

export interface DropdownOptions {
  items: DropdownItem[];
  value?: string;
  onChange?: (value: string) => void;
  className?: string;
}

export class Dropdown {
  el: HTMLElement;
  private items: DropdownItem[];
  private value: string;
  private labelEl!: HTMLElement;
  private onChange?: (v: string) => void;

  constructor(opts: DropdownOptions) {
    this.items = opts.items;
    this.value = opts.value ?? opts.items[0]?.value ?? "";
    this.onChange = opts.onChange;
    this.el = document.createElement("div");
    this.el.className = `dropdown ${opts.className ?? ""}`;
    this.render();
  }

  setValue(v: string) {
    this.value = v;
    this.render();
  }

  getValue(): string {
    return this.value;
  }

  setItems(items: DropdownItem[]) {
    this.items = items;
    if (!items.some((i) => i.value === this.value)) {
      this.value = items[0]?.value ?? "";
    }
    this.render();
  }

  private render() {
    const current = this.items.find((i) => i.value === this.value);
    this.el.innerHTML = `
      <button type="button" class="dropdown-btn">
        <span class="dropdown-label"></span>
        <span class="dropdown-hint"></span>
        <span class="dropdown-arrow"></span>
      </button>
      <div class="dropdown-menu"></div>`;
    this.labelEl = this.el.querySelector(".dropdown-label") as HTMLElement;
    this.labelEl.textContent = current?.label ?? "";
    const hintEl = this.el.querySelector(".dropdown-hint") as HTMLElement;
    hintEl.textContent = current?.hint ?? "";
    hintEl.style.display = current?.hint ? "" : "none";
    (this.el.querySelector(".dropdown-arrow") as HTMLElement).innerHTML =
      '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="m6 9 6 6 6-6"/></svg>';

    const menu = this.el.querySelector(".dropdown-menu") as HTMLElement;
    for (const item of this.items) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "dropdown-item" + (item.value === this.value ? " selected" : "");
      btn.disabled = item.disabled === true;
      const lbl = document.createElement("span");
      lbl.textContent = item.label;
      btn.appendChild(lbl);
      if (item.hint) {
        const h = document.createElement("span");
        h.className = "dropdown-item-hint";
        h.textContent = item.hint;
        btn.appendChild(h);
      }
      btn.addEventListener("click", () => {
        this.value = item.value;
        this.el.classList.remove("open");
        this.render();
        this.onChange?.(this.value);
      });
      menu.appendChild(btn);
    }

    const btn = this.el.querySelector(".dropdown-btn") as HTMLButtonElement;
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      closeAllDropdowns(this.el);
      this.el.classList.toggle("open");
    });
    btn.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        this.el.classList.toggle("open");
      }
      if (e.key === "Escape") this.el.classList.remove("open");
    });
  }
}

export function closeAllDropdowns(except?: HTMLElement): void {
  document.querySelectorAll(".dropdown.open").forEach((d) => {
    if (d !== except) d.classList.remove("open");
  });
}

document.addEventListener("click", () => closeAllDropdowns());
