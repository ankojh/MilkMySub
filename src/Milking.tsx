/**
 * The mark: a cow that is milked by hand. It is decoration, so it has no name of its own.
 * It milks a few times when it appears, and for as long as the pointer is on it.
 * `close` shows only the hand at work.
 * The app icons in `src-tauri/icons` show the same drawing.
 */
export function Milking({ close = false }: { close?: boolean }) {
  return <svg className="milking" viewBox={close ? "88 92 152 140" : "0 0 240 228"} fill="none" aria-hidden="true"
    stroke="#15120f" strokeWidth="5" strokeLinecap="round" strokeLinejoin="round">
    <g className="tail">
      <path d="M194 62c18 4 20 22 14 40" />
      <path d="M208 98c-9 7-10 19-4 27 9-4 13-17 4-27Z" fill="#15120f" />
    </g>
    {/* The legs on the far side. */}
    <path d="M92 118v80h17v-76M158 118v80h17v-80" fill="#d9d3ca" />
    <path d="M92 188h17v11H92zM158 188h17v11h-17z" fill="#15120f" />
    {/* Udder, and the teat that the hand holds. */}
    <path d="M97 118c-2 26 12 36 36 36s36-10 36-36Z" fill="#ff9db5" />
    <path d="M107 147v12a5 5 0 0 0 10 0v-8" fill="#ff9db5" />
    <g className="teat"><path d="M139 146v32a5.5 5.5 0 0 0 11 0v-32" fill="#ff9db5" /></g>
    {/* Body, with the hide in uneven stripes. */}
    <path d="M70 50c20-10 92-12 112-4 18 8 22 30 20 50-2 24-14 32-38 32H88c-22 0-32-14-32-38 0-18 2-34 14-40Z" fill="#fff" />
    <path d="M100 43c10-2 23-2 31-2 6 12-6 20-2 32 4 13 14 20 6 32-6 9-20 8-24-3-5-13 4-20-1-32-4-10-15-14-10-27Z" fill="#15120f" stroke="none" />
    <path d="M157 41c9 0 18 1 25 5 7 3 12 9 15 16-9 1-16 5-15 15 1 9 10 13 8 24-1 8-13 10-18 2-6-10 1-18-4-29-5-10-15-18-11-33Z" fill="#15120f" stroke="none" />
    {/* The legs on the near side. */}
    <path d="M68 116v82h19v-78M179 118v80h19v-94" fill="#fff" />
    <path d="M68 187h19v12H68zM179 187h19v12h-19z" fill="#15120f" />
    <path d="M181.5 146c8-4 14 2 14 9s-8 8-14 4Z" fill="#15120f" stroke="none" />
    {/* Pail. */}
    <path d="M116 202h56l-6 23h-44Z" fill="#b9c4cc" />
    <ellipse cx="144" cy="202" rx="28" ry="5.5" fill="#fff" />
    <path className="squirt" d="M144.5 187v14" stroke="#fff" strokeWidth="5.5" />
    {/* Head. */}
    <g className="head">
      <path d="M30 34c-6-6-8-14-5-21 8 2 14 8 15 16M68 32c5-6 6-14 2-20-8 2-13 9-13 17" fill="#f3d9a4" />
      <path d="M22 46C10 38 2 42 2 50c3 9 13 12 22 8Z" fill="#15120f" />
      <path d="M76 46c12-8 20-4 20 4-3 9-13 12-22 8Z" fill="#fff" />
      <path d="M22 50c0-16 11-24 27-24s27 8 27 24c0 11-3 18-4 28H26c-1-10-4-17-4-28Z" fill="#fff" />
      <path d="M22 50c0-13 7-21 18-23 5 9 4 20-1 27-4 6-9 9-15 9-1-4-2-8-2-13Z" fill="#15120f" stroke="none" />
      <path d="M18 86c0-13 13-19 31-19s31 6 31 19-13 20-31 20-31-7-31-20Z" fill="#ff9db5" />
      <path d="M37 83v3M61 83v3" strokeWidth="6" />
      <path d="M41 95c5 4 11 4 16 0" strokeWidth="4" />
      <g className="eyes" stroke="none">
        <circle cx="36" cy="51" r="6" fill="#fff" /><circle cx="37" cy="52" r="3.6" fill="#15120f" />
        <circle cx="62" cy="52" r="5" fill="#15120f" /><circle cx="63.5" cy="50.5" r="1.6" fill="#fff" />
      </g>
    </g>
    {/* The hand, in front of everything. */}
    <g className="hand" transform="translate(0 -6)">
      <path d="M262 135c-34 3-50 5-66 8l2 32c20 0 40-1 64-4Z" fill="#ffcf4a" />
      <path d="M200 142c-14-1-26-2-38 0-8 2-10 8-10 16 0 10 4 16 14 17 12 1 22 0 34-2Z" fill="#d99a6c" />
      <path d="M192 140l3 36h9l-3-37Z" fill="#fff" />
      <g className="fingers" fill="#d99a6c" strokeWidth="4">
        <rect x="131" y="142" width="34" height="11" rx="5.5" />
        <rect x="129" y="151" width="36" height="11" rx="5.5" />
        <rect x="130" y="160" width="34" height="11" rx="5.5" />
        <rect x="133" y="169" width="29" height="10" rx="5" />
      </g>
      <path d="M176 146c-9-8-20-10-27-8-6 2-5 9 1 10 6 0 10 2 14 6" fill="#d99a6c" strokeWidth="4" />
    </g>
  </svg>;
}
