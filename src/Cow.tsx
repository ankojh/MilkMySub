/**
 * The mark: a cow that enjoys its own milk through a straw. It is decoration, so it has no name of its own.
 * It takes a few sips when it appears, and goes on for as long as the pointer is on it.
 * The app icons in `src-tauri/icons` show the same drawing.
 */
export function Cow() {
  return <svg className="cow" viewBox="0 0 240 228" fill="none" aria-hidden="true"
    stroke="#15120f" strokeWidth="5" strokeLinecap="round" strokeLinejoin="round">
    {/* Shoulders, with a patch of the hide. */}
    <path d="M46 240c-4-34 8-66 30-76h52c26 8 42 34 44 76Z" fill="#fff" />
    <path d="M46 240c-4-34 8-66 30-76 14 8 18 18 14 32-3 12 6 24 2 44Z" fill="#15120f" stroke="none" />
    <g className="head">
      <g transform="translate(16 -2) scale(1.7)" strokeWidth="3.2">
        <path d="M30 34c-6-6-8-14-5-21 8 2 14 8 15 16M68 32c5-6 6-14 2-20-8 2-13 9-13 17" fill="#f3d9a4" />
        <path className="ear" d="M22 46C10 38 2 42 2 50c3 9 13 12 22 8Z" fill="#15120f" />
        <path d="M76 46c12-8 20-4 20 4-3 9-13 12-22 8Z" fill="#fff" />
        <path d="M22 50c0-16 11-24 27-24s27 8 27 24c0 11-3 18-4 28H26c-1-10-4-17-4-28Z" fill="#fff" />
        <path d="M22 50c0-13 7-21 18-23 5 9 4 20-1 27-4 6-9 9-15 9-1-4-2-8-2-13Z" fill="#15120f" stroke="none" />
        <path d="M18 86c0-13 13-19 31-19s31 6 31 19-13 20-31 20-31-7-31-20Z" fill="#ff9db5" />
        <path d="M37 80v2.5M61 80v2.5" strokeWidth="5" />
        <path d="M37 92c6 6 15 7 23 2" />
        {/* One eye open, one eye winking. */}
        <g className="eye" stroke="none"><circle cx="36" cy="50" r="6.5" fill="#fff" /><circle cx="37.5" cy="50.5" r="3.8" fill="#15120f" /></g>
        <path d="M56 53c3-5 9-5 12 0" />
      </g>
    </g>
    {/* The glass. Its milk goes down and comes back, like an allowance. */}
    <path d="M160 156h56l-6 62h-44Z" fill="#dcedf5" stroke="none" />
    <path d="M187 208 194 134q.7-7-6-5L117 155" strokeWidth="12" strokeLinecap="butt" />
    <path d="M187 208 194 134q.7-7-6-5L117 155" stroke="#fff" strokeWidth="6.5" strokeLinecap="butt" />
    <path d="M187 208 194 134q.7-7-6-5L117 155" stroke="#e5484d" strokeWidth="6.5" strokeLinecap="butt" strokeDasharray="7 8" />
    <path className="milk" d="M161.700 174h52.600l-4.300 44h-44Z" fill="#fff" stroke="none" />
    <path d="M160 156h56l-6 62h-44Z" />
    {/* The leg that holds it. */}
    <path d="M110 240c2-26 16-44 42-50l6 25c-10 2-15 10-16 25Z" fill="#fff" />
    <path d="M149 187l24-3c9-1 14 4 13 11s-7 12-14 14l-17 5c-5-8-7-17-6-27Z" fill="#15120f" />
  </svg>;
}
