// Small inline brand marks for the four supported browsers (no external assets).

const CHROME = `<svg viewBox="0 0 48 48" aria-hidden="true">
  <circle cx="24" cy="24" r="22" fill="#fff"/>
  <path d="M24 2a22 22 0 0 1 19 11H24a11 11 0 0 0-9.5 5.5L7.5 7.5A22 22 0 0 1 24 2z" fill="#ea4335"/>
  <path d="M5 13.5 14.5 30A11 11 0 0 0 24 35c1.6 0 3.2-.3 4.6-1L18.8 46A22 22 0 0 1 5 13.5z" fill="#34a853"/>
  <path d="M43 13a22 22 0 0 1-24.2 32.9L26.5 34a11 11 0 0 0 10-14.5z" fill="#fbbc05"/>
  <circle cx="24" cy="24" r="10.5" fill="#4285f4"/>
  <circle cx="24" cy="24" r="8" fill="#fff"/>
  <circle cx="24" cy="24" r="6.4" fill="#4285f4"/>
</svg>`;

const BRAVE = `<svg viewBox="0 0 48 48" aria-hidden="true">
  <path d="M24 3 40 8.5l2.5 8.2-4 12.6L24 45 9.5 29.3l-4-12.6L8 8.5z" fill="#fb542b"/>
  <path d="M24 8.5 35 12l1.6 5.4-2.7 8.4L24 37.2 14.1 25.8l-2.7-8.4L13 12z" fill="#fff"/>
  <path d="m17.6 16.8 3.2-1.4 3.2 2.4 3.2-2.4 3.2 1.4-.9 3.4-2.3 6.1-3.2 3.2-3.2-3.2-2.3-6.1z" fill="#fb542b"/>
  <path d="M20.4 24.4h7.2l-1.2 2.2h-4.8z" fill="#fff"/>
</svg>`;

const EDGE = `<svg viewBox="0 0 48 48" aria-hidden="true">
  <defs>
    <linearGradient id="novaEdgeA" x1="6" y1="10" x2="42" y2="42" gradientUnits="userSpaceOnUse">
      <stop offset="0" stop-color="#0c59a4"/><stop offset="0.5" stop-color="#0f8fd8"/><stop offset="1" stop-color="#31c48d"/>
    </linearGradient>
    <linearGradient id="novaEdgeB" x1="10" y1="42" x2="40" y2="18" gradientUnits="userSpaceOnUse">
      <stop offset="0" stop-color="#0a4f8f"/><stop offset="1" stop-color="#26b6a0"/>
    </linearGradient>
  </defs>
  <circle cx="24" cy="24" r="21" fill="url(#novaEdgeB)"/>
  <path d="M7 21.5C10.5 11.8 19.8 5 30.2 5c7.8 0 13.6 3.8 13.6 9.4 0 4.8-3.8 8-9.4 8H22.6c-3.7 0-6.4 2.4-6.4 5.9 0 3.4 2.5 6 6.2 6.8-7.2.4-12.6-2.6-15.4-8.2a21 21 0 0 1 0-5.4z" fill="url(#novaEdgeA)"/>
  <path d="M38.8 36.4C35 41.4 29.6 44 23.4 44 15 44 8.2 38.6 6.4 31c3 4.4 8.2 7 14.6 7 7.4 0 13.2-2.5 17.8-1.6z" fill="#31c48d"/>
  <path d="M26.2 22.9h8.2c4.2 0 7.5-2.4 8.9-6.2A21 21 0 0 1 45 24c0 3.4-.8 6.6-2.3 9.3-.8-5.9-5.6-10.4-12.6-10.4z" fill="#0f8fd8"/>
</svg>`;

const FIREFOX = `<svg viewBox="0 0 48 48" aria-hidden="true">
  <defs>
    <linearGradient id="novaFfxA" x1="8" y1="6" x2="42" y2="42" gradientUnits="userSpaceOnUse">
      <stop offset="0" stop-color="#ffd15c"/><stop offset="0.45" stop-color="#ff7a2f"/><stop offset="1" stop-color="#e0316c"/>
    </linearGradient>
    <linearGradient id="novaFfxB" x1="8" y1="44" x2="34" y2="18" gradientUnits="userSpaceOnUse">
      <stop offset="0" stop-color="#7b3fe4"/><stop offset="1" stop-color="#3b6fe0"/>
    </linearGradient>
  </defs>
  <circle cx="24" cy="24" r="21" fill="url(#novaFfxA)"/>
  <path d="M4.6 27.4C7.6 36.8 16.2 43 25.6 43c7.6 0 14.2-3.2 17.8-8.8-5.2 5.4-14.6 7.6-23.6 3-6.6-3.4-10.6-6.6-15.2-9.8z" fill="url(#novaFfxB)"/>
  <path d="M41.4 21.2c-2-6-7.4-10.8-13.8-12.4 4.4 2.6 6.8 5.6 3.8 8.2-3 2.6-9.6 2-14.2 6.2-3.6 3.3-4.2 8.6.2 12.2-8.4-2-10.2-10.4-5.4-16.6-5 1.8-7.2 6.6-6.6 11.8C6.6 16.6 14.4 5.6 26.2 5c7.4-.4 12.8 4.4 14.4 9.6-3.8-2.2-7.8-2.6-10.6-1.4 6 1.4 10 4.2 11.4 8z" fill="#ffe9b0" opacity="0.9"/>
  <circle cx="24" cy="24" r="11.5" fill="#2a1a4a" opacity="0.18"/>
  <circle cx="24" cy="24" r="10" fill="#fff" opacity="0.22"/>
</svg>`;

const ICONS: Record<string, string> = {
  chrome: CHROME,
  brave: BRAVE,
  edge: EDGE,
  firefox: FIREFOX,
};

export function browserLogo(kind: string): string {
  return `<span class="browser-logo browser-logo-${kind}">${ICONS[kind] ?? ICONS.chrome}</span>`;
}
